//! Shared libraries, which can be anywhere in memory.

use crate::{
    Access, ElfError, MOVABLE, PROGRAM_HEADER_SIZE, Segment, program_headers, segment, u32_at,
    u64_at,
};
use core::ops::Range;

/// The largest library, in memory.
const MAX_SIZE: u64 = 1 << 32;

const DYNAMIC: u32 = 2;
const THREAD_LOCAL: u32 = 7;
/// Only written to while the library is loaded.
const RELOCATED: u32 = 0x6474_e552;

/// A checked library. All addresses in here count from where someone puts it.
#[derive(Clone, Copy, Debug)]
pub struct Library<'a> {
    file_size: u64,
    headers: &'a [u8],
    size: u64,
}

/// Something in a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub place: Range<u64>,
    /// How much of it comes from the file. The rest is zero.
    pub length: u64,
    pub alignment: u64,
}

impl<'a> Library<'a> {
    /// Needs only the start of a file of that size. All headers must be in there.
    pub fn parse_start(file: &'a [u8], file_size: u64) -> Result<Self, ElfError> {
        let headers = program_headers(file, MOVABLE)?;
        let mut library = Self {
            file_size,
            headers,
            size: 0,
        };
        for header in library.headers() {
            let Some(segment) = segment(file_size, header, 0..MAX_SIZE)? else {
                continue;
            };
            let pages = segment.pages();
            if pages.start < library.size {
                return Err(ElfError::Overlap);
            }
            library.size = pages.end;
        }
        // Without the first, there is nothing to find in it.
        library.dynamic().ok_or(ElfError::Unsupported)?;
        for (kind, part) in [
            (THREAD_LOCAL, library.thread_local()),
            (RELOCATED, library.relocated()),
        ] {
            if part.is_none() && library.headers().any(|header| u32_at(header, 0) == kind) {
                return Err(ElfError::BadSegment);
            }
        }
        Ok(library)
    }

    fn headers(&self) -> impl Iterator<Item = &'a [u8; PROGRAM_HEADER_SIZE]> + use<'a> {
        self.headers.as_chunks().0.iter()
    }

    /// How many bytes it takes, in whole pages.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The headers as they are in the file.
    pub fn raw_headers(&self) -> &'a [u8] {
        self.headers
    }

    /// The segments, sorted by address. No two touch the same page.
    pub fn segments(&self) -> impl Iterator<Item = Segment> {
        let file_size = self.file_size;
        // `parse_start` already rejected files where this fails.
        self.headers()
            .filter_map(move |header| segment(file_size, header, 0..MAX_SIZE).ok().flatten())
    }

    fn part(&self, kind: u32) -> Option<Part> {
        let header = self.headers().find(|header| u32_at(*header, 0) == kind)?;
        let start = u64_at(header, 16);
        let end = start.checked_add(u64_at(header, 40))?;
        let length = u64_at(header, 32);
        (length <= end - start).then(|| Part {
            place: start..end,
            length,
            alignment: u64_at(header, 48).max(1),
        })
    }

    /// Whether all of that is in one segment that has it.
    fn is_loaded(&self, place: &Range<u64>) -> bool {
        self.segments()
            .any(|s| s.address <= place.start && place.end <= s.address + s.size)
    }

    /// The list that says where everything else is.
    pub fn dynamic(&self) -> Option<Part> {
        self.part(DYNAMIC)
            .filter(|part| self.is_loaded(&part.place) && part.place.start.is_multiple_of(8))
    }

    /// The first values of its thread-local variables. What comes after those from the file
    /// may not be there, since it's only zeros.
    pub fn thread_local(&self) -> Option<Part> {
        self.part(THREAD_LOCAL).filter(|part| {
            let from_file = part.place.start..part.place.start + part.length;
            let size = part.place.end - part.place.start;
            self.is_loaded(&from_file)
                && size <= MAX_SIZE
                && part.alignment.is_power_of_two()
                && part.alignment <= abi::FRAME_SIZE
        })
    }

    /// What nobody writes to any more once the library is loaded.
    pub fn relocated(&self) -> Option<Part> {
        self.part(RELOCATED).filter(|part| {
            let is_around =
                |pages: Range<u64>| pages.start <= part.place.start && part.place.end <= pages.end;
            self.segments()
                .any(|s| s.access == Access::ReadWrite && is_around(s.pages()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// Code at 0, and a writable page after it with everything else.
    fn sample() -> Vec<u8> {
        let mut file = std::vec![0; 0x2000];
        file[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        file[16] = 3;
        file[18] = 0x3e;
        file[32] = 64;
        file[54] = 56;
        file[56] = 5;
        let headers = [
            (1, 5, 0, 0x1000, 0x1000),
            (1, 6, 0x1000, 0x1000, 0x1800),
            (DYNAMIC, 6, 0x1000, 0x100, 0x100),
            (THREAD_LOCAL, 4, 0x1100, 8, 0x1000),
            (RELOCATED, 4, 0x1000, 0x200, 0x1000),
        ];
        for (n, (kind, flags, address, length, size)) in headers.into_iter().enumerate() {
            let at = 64 + n * 56;
            file[at..at + 4].copy_from_slice(&u32::to_le_bytes(kind));
            file[at + 4] = flags;
            for (place, value) in [
                (8, address),
                (16, address),
                (32, length),
                (40, size),
                (48, 8),
            ] {
                file[at + place..at + place + 8].copy_from_slice(&u64::to_le_bytes(value));
            }
        }
        file
    }

    fn change(at: usize, value: u64) -> Result<u64, ElfError> {
        let mut file = sample();
        file[at..at + 8].copy_from_slice(&value.to_le_bytes());
        Library::parse_start(&file[..0x1000], 0x2000).map(|library| library.size())
    }

    #[test]
    fn reads_a_library() {
        let file = sample();
        let library = Library::parse_start(&file[..0x1000], 0x2000).unwrap();
        assert_eq!(library.size(), 0x3000);
        assert_eq!(library.segments().count(), 2);
        assert_eq!(library.dynamic().unwrap().place, 0x1000..0x1100);
        let variables = library.thread_local().unwrap();
        assert_eq!((variables.place, variables.length), (0x1100..0x2100, 8));
        assert_eq!(library.relocated().unwrap().place, 0x1000..0x2000);
    }

    #[test]
    fn rejects_bad_libraries() {
        const SECOND: usize = 64 + 56;
        const THIRD: usize = SECOND + 56;
        assert_eq!(change(SECOND + 16, 0x800), Err(ElfError::Overlap));
        assert_eq!(change(SECOND + 40, u64::MAX), Err(ElfError::BadSegment));
        assert_eq!(change(SECOND + 32, 0x1001), Err(ElfError::Truncated));
        assert_eq!(change(THIRD + 16, 0xff8), Err(ElfError::Unsupported));
        assert_eq!(change(THIRD + 16, u64::MAX), Err(ElfError::Unsupported));
        // A program isn't one.
        let mut file = sample();
        file[16] = 2;
        let result = Library::parse_start(&file, 0x2000);
        assert_eq!(result.unwrap_err(), ElfError::Unsupported);
    }
}
