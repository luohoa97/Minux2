//! Reads x86-64 ELF programs with a fixed address, and the shared libraries that a program
//! loads by itself.
//!
//! A program file is untrusted input. [`Elf::parse`] checks everything the
//! loader relies on, so a loader can use the result without more checks. The same goes for
//! [`Library::parse_start`], but only for where its segments are, not for what is in them.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

mod library;

use abi::FRAME_SIZE;
use core::ops::Range;
pub use library::{Library, Part};

/// Where a program may be loaded. The first pages stay unmapped to catch null
/// pointers, and everything above is left for the stack.
pub const LOAD_RANGE: Range<u64> = 0x1_0000..0x7fff_0000_0000;

const FILE_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
/// More than any sensible program has, and few enough to check quickly.
const MAX_PROGRAM_HEADERS: usize = 16;

const SEGMENT_LOAD: u32 = 1;
const SEGMENT_INTERPRETER: u32 = 3;
/// What kind of file it is.
const FIXED: u16 = 2;
const MOVABLE: u16 = 3;
const EXECUTE: u32 = 1;
const WRITE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElfError {
    /// Cut short, or a header points outside the file.
    Truncated,
    /// Not a 64-bit little-endian x86-64 ELF file with a fixed load address.
    Unsupported,
    /// Needs a dynamic linker.
    NotStatic,
    /// A segment has sizes that make no sense, or lies outside [`LOAD_RANGE`].
    BadSegment,
    /// Segments share a page, or aren't sorted by address.
    Overlap,
    WritableAndExecutable,
    /// The entry point isn't in an executable segment.
    BadEntry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    ReadWrite,
    Execute,
}

/// Part of a program to place in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub address: u64,
    /// At least as much as `length`. The rest is zero.
    pub size: u64,
    /// Where its data is in the file, and how much that is. The file is large enough.
    pub offset: u64,
    pub length: u64,
    pub access: Access,
}

impl Segment {
    /// The pages the segment touches, as a page-aligned address range.
    pub fn pages(&self) -> Range<u64> {
        let start = self.address - self.address % FRAME_SIZE;
        start..(self.address + self.size).next_multiple_of(FRAME_SIZE)
    }

    /// Which part of the file belongs in some pages, and how many bytes after the start of
    /// those. It can be empty.
    pub fn data_in(&self, pages: Range<u64>) -> (u64, Range<u64>) {
        let start = self.address.max(pages.start);
        let end = (self.address + self.length).min(pages.end);
        if start >= end {
            return (0, 0..0);
        }
        let place = |address| self.offset + (address - self.address);
        (start - pages.start, place(start)..place(end))
    }
}

/// A checked program. This only has its headers, and says where the rest is in the file.
#[derive(Clone, Copy, Debug)]
pub struct Elf<'a> {
    file_size: u64,
    headers: &'a [u8],
    entry: u64,
}

impl<'a> Elf<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, ElfError> {
        Self::parse_start(file, file.len() as u64)
    }

    /// The same with only the start of a file of that size. All headers must be in there.
    pub fn parse_start(file: &'a [u8], file_size: u64) -> Result<Self, ElfError> {
        let headers = program_headers(file, FIXED)?;
        let elf = Self {
            file_size,
            headers,
            entry: u64_at(file, 24),
        };

        let mut previous_end = 0;
        let mut entry_found = false;
        for header in headers.as_chunks::<PROGRAM_HEADER_SIZE>().0 {
            if u32_at(header, 0) == SEGMENT_INTERPRETER {
                return Err(ElfError::NotStatic);
            }
            let Some(segment) = segment(file_size, header, LOAD_RANGE)? else {
                continue;
            };
            let pages = segment.pages();
            if pages.start < previous_end {
                return Err(ElfError::Overlap);
            }
            previous_end = pages.end;
            entry_found |= segment.access == Access::Execute
                && (segment.address..segment.address + segment.size).contains(&elf.entry);
        }
        if entry_found {
            Ok(elf)
        } else {
            Err(ElfError::BadEntry)
        }
    }

    pub fn entry(&self) -> u64 {
        self.entry
    }

    /// The segments, sorted by address. No two touch the same page.
    pub fn segments(&self) -> impl Iterator<Item = Segment> {
        let file_size = self.file_size;
        self.headers
            .as_chunks::<PROGRAM_HEADER_SIZE>()
            .0
            .iter()
            // `parse` already rejected files where this fails.
            .filter_map(move |header| segment(file_size, header, LOAD_RANGE).ok().flatten())
    }
}

/// Checks the header of a file, and returns those of its segments.
fn program_headers(file: &[u8], file_kind: u16) -> Result<&[u8], ElfError> {
    let header = file.get(..FILE_HEADER_SIZE).ok_or(ElfError::Truncated)?;
    // Magic number, 64-bit, little-endian, version 1.
    let supported = header[..7] == *b"\x7fELF\x02\x01\x01"
        && u16_at(header, 16) == file_kind
        && u16_at(header, 18) == 0x3e // x86-64
        && u16_at(header, 54) as usize == PROGRAM_HEADER_SIZE;
    let count = u16_at(header, 56) as usize;
    if !supported || count > MAX_PROGRAM_HEADERS {
        return Err(ElfError::Unsupported);
    }
    let length = (count * PROGRAM_HEADER_SIZE) as u64;
    bytes(file, u64_at(header, 32), length)
}

/// Reads one program header. Returns nothing if it isn't loaded into memory.
fn segment(
    file_size: u64,
    header: &[u8; PROGRAM_HEADER_SIZE],
    range: Range<u64>,
) -> Result<Option<Segment>, ElfError> {
    let size = u64_at(header, 40);
    if u32_at(header, 0) != SEGMENT_LOAD || size == 0 {
        return Ok(None);
    }
    let address = u64_at(header, 16);
    let (offset, length) = (u64_at(header, 8), u64_at(header, 32));
    let end = address.checked_add(size).ok_or(ElfError::BadSegment)?;
    if length > size || address < range.start || end > range.end {
        return Err(ElfError::BadSegment);
    }
    let flags = u32_at(header, 4);
    let access = match (flags & WRITE != 0, flags & EXECUTE != 0) {
        (true, true) => return Err(ElfError::WritableAndExecutable),
        (true, false) => Access::ReadWrite,
        (false, true) => Access::Execute,
        (false, false) => Access::Read,
    };
    let data_end = offset.checked_add(length);
    if data_end.is_none_or(|end| end > file_size) {
        return Err(ElfError::Truncated);
    }
    Ok(Some(Segment {
        address,
        size,
        offset,
        length,
        access,
    }))
}

fn bytes(file: &[u8], offset: u64, length: u64) -> Result<&[u8], ElfError> {
    let end = offset.checked_add(length).ok_or(ElfError::Truncated)?;
    let start = usize::try_from(offset).map_err(|_| ElfError::Truncated)?;
    let end = usize::try_from(end).map_err(|_| ElfError::Truncated)?;
    file.get(start..end).ok_or(ElfError::Truncated)
}

// Callers pass a whole header, so these offsets are always inside it.
fn u16_at(header: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([header[at], header[at + 1]])
}

fn u32_at(header: &[u8], at: usize) -> u32 {
    u32::from(u16_at(header, at)) | u32::from(u16_at(header, at + 2)) << 16
}

fn u64_at(header: &[u8], at: usize) -> u64 {
    u64::from(u32_at(header, at)) | u64::from(u32_at(header, at + 4)) << 32
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 64 + 2 * 56 + 4;

    /// Code at 0x400000 and 4 bytes of data plus zeros at 0x401010.
    fn sample() -> [u8; SIZE] {
        let mut file = [0; SIZE];
        file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        file[16] = 2;
        file[18] = 0x3e;
        put(&mut file, 24, 0x40_0002);
        put(&mut file, 32, 64);
        file[54] = 56;
        file[56] = 2;
        header(&mut file, 0, 5, 0x40_0000, 4, 4);
        header(&mut file, 1, 6, 0x40_1010, 4, 0x2000);
        file[SIZE - 4..].copy_from_slice(b"code");
        file
    }

    fn put(file: &mut [u8], at: usize, value: u64) {
        file[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn header(file: &mut [u8], n: usize, flags: u8, address: u64, length: u64, size: u64) {
        let at = 64 + n * 56;
        file[at] = 1;
        file[at + 4] = flags;
        put(file, at + 8, SIZE as u64 - 4);
        put(file, at + 16, address);
        put(file, at + 32, length);
        put(file, at + 40, size);
    }

    fn error_after(change: impl FnOnce(&mut [u8; SIZE])) -> ElfError {
        let mut file = sample();
        change(&mut file);
        Elf::parse(&file).unwrap_err()
    }

    #[test]
    fn reads_a_valid_program() {
        let file = sample();
        let elf = Elf::parse(&file).unwrap();
        assert_eq!(elf.entry(), 0x40_0002);
        let mut segments = elf.segments();
        let code = segments.next().unwrap();
        let place = SIZE as u64 - 4..SIZE as u64;
        assert_eq!((code.offset, code.length), (place.start, 4));
        assert_eq!(code.access, Access::Execute);
        assert_eq!(code.pages(), 0x40_0000..0x40_1000);
        let data = segments.next().unwrap();
        assert_eq!((data.size, data.access), (0x2000, Access::ReadWrite));
        assert_eq!(data.pages(), 0x40_1000..0x40_4000);
        assert_eq!(data.data_in(data.pages()), (0x10, place.clone()));
        assert_eq!(data.data_in(0x40_2000..0x40_4000).1, 0..0);
        assert_eq!(
            data.data_in(0x40_1000..0x40_1012),
            (0x10, place.start..place.start + 2)
        );
        assert_eq!(segments.next(), None);
    }

    #[test]
    fn needs_only_the_headers() {
        let file = sample();
        let elf = Elf::parse_start(&file[..64 + 2 * 56], SIZE as u64).unwrap();
        assert!(elf.segments().eq(Elf::parse(&file).unwrap().segments()));
        for (length, size) in [(64 + 2 * 56 - 1, SIZE), (64 + 2 * 56, SIZE - 1)] {
            let result = Elf::parse_start(&file[..length], size as u64);
            assert_eq!(result.unwrap_err(), ElfError::Truncated);
        }
    }

    #[test]
    fn rejects_bad_programs() {
        use ElfError::*;
        assert_eq!(Elf::parse(&sample()[..63]).unwrap_err(), Truncated);
        assert_eq!(Elf::parse(&sample()[..SIZE - 1]).unwrap_err(), Truncated);
        assert_eq!(error_after(|f| f[0] = 0), Unsupported);
        assert_eq!(error_after(|f| f[16] = 3), Unsupported);
        assert_eq!(error_after(|f| f[56] = 17), Unsupported);
        assert_eq!(error_after(|f| put(f, 32, u64::MAX)), Truncated);
        assert_eq!(error_after(|f| f[64] = 3), NotStatic);
        assert_eq!(error_after(|f| f[68] = 7), WritableAndExecutable);
        assert_eq!(error_after(|f| put(f, 24, 0x40_1010)), BadEntry);
        assert_eq!(error_after(|f| header(f, 1, 6, 0x40_0800, 4, 4)), Overlap);
        for (address, length, size) in [
            (0, 4, 4),
            (0x40_1000, 5, 4),
            (LOAD_RANGE.end - 2, 4, 4),
            (0xffff_ffff_8000_0000, 4, 4),
            (0x40_1000, 4, u64::MAX),
        ] {
            assert_eq!(
                error_after(|f| header(f, 1, 6, address, length, size)),
                BadSegment
            );
        }
    }

    /// Damages the file at random and checks that parsing doesn't panic. The
    /// proof below covers a single program header exhaustively, but a whole
    /// file is too much for Kani.
    #[test]
    fn survives_damaged_files() {
        let mut random = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random as usize
        };
        for _ in 0..200_000 {
            let mut file = sample();
            for _ in 0..1 + next() % 4 {
                file[next() % SIZE] = next() as u8;
            }
            if let Ok(elf) = Elf::parse(&file[..next() % (SIZE + 1)]) {
                assert!(elf.segments().count() > 0);
            }
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Whatever a program header says, reading it never panics, and a segment
    /// that is accepted lies in the load range and takes its data from the file.
    #[kani::proof]
    fn accepted_segments_are_safe_to_load() {
        let file_size: u64 = kani::any();
        let header: [u8; PROGRAM_HEADER_SIZE] = kani::any();
        if let Ok(Some(segment)) = segment(file_size, &header, LOAD_RANGE) {
            kani::cover!(segment.length == 8);
            assert!(segment.address >= LOAD_RANGE.start);
            assert!(segment.address + segment.size <= LOAD_RANGE.end);
            assert!(segment.length <= segment.size);
            assert!(segment.offset + segment.length <= file_size);
            let pages = segment.pages();
            assert!(pages.start <= segment.address);
            assert!(pages.end >= segment.address + segment.size);
        }
    }
}
