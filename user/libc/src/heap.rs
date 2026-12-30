//! Memory: whole pages, and `malloc` on top. `mmap` has them in [`lazy`] if it can.
//!
//! It comes from the pool that all programs share, see [`rt::pool`], a piece at a time.
//! Large blocks have pieces of their own, which go back when the program frees them. Smaller
//! ones stay mapped, and get reused. A program that has no account in the pool only has
//! the memory that it was started with.

use crate::{
    Local,
    descriptors::{copy_to_pages, get},
    gpu,
    lazy::{self, Place},
    lock::hold,
    posix::{EACCES, EINVAL, ENOMEM, output, set_errno},
    shared, threads,
};
use abi::{Error, FRAME_SIZE, access, kind};
use core::{
    cell::Cell,
    ptr::{self, null_mut},
};
use rt::{
    line,
    loader::add_tables,
    object::{Source, delete, make, map, map_region, unmap},
    pool::{Account, FOREVER, USABLE},
    shell::POOL,
    start,
};

/// Nothing else in a program uses addresses from here to [`END`].
const START: u64 = 0x10_0000_0000;
/// Blocks with pieces of their own go here, and the others before.
const LARGE: u64 = 0x18_0000_0000;
pub const END: u64 = 0x20_0000_0000;

pub const PAGE: usize = FRAME_SIZE as usize;
/// From here on, a block gets pieces of its own. For smaller ones, that would waste too
/// much.
const LARGE_FROM: usize = 1 << 20;
/// How many of those there can be. More are like smaller ones.
const MOST_LARGE: usize = 256;

/// Where this library gets its memory.
struct Supply {
    /// What the program was started with, or the last piece from the pool.
    region: u64,
    pool: Option<Account>,
}

static SUPPLY: Local<Supply> = Local::new(Supply {
    region: abi::NO_CAPABILITY,
    pool: None,
});

/// Memory for everything that stays until the program ends.
#[derive(Clone, Copy)]
pub struct Memory;

impl Source for Memory {
    fn retype(self, kind: u64, frames: u64) -> Result<u64, Error> {
        SUPPLY.with(|supply| {
            if supply.region != abi::NO_CAPABILITY {
                match supply.region.retype(kind, frames) {
                    Err(Error::OutOfMemory) => {}
                    result => return result,
                }
            }
            let pool = supply.pool.filter(|_| frames <= USABLE);
            let new = pool.ok_or(Error::OutOfMemory)?.take(FOREVER)?;
            let old = core::mem::replace(&mut supply.region, new);
            if old != abi::NO_CAPABILITY {
                delete(old)?;
            }
            new.retype(kind, frames)
        })
    }
}

/// This program's account in the pool, if it has one.
pub fn pool() -> Option<Account> {
    SUPPLY.with(|supply| supply.pool)
}

/// How many pages this program could have at most, with those that it has.
pub fn most_pages() -> u64 {
    let usage = pool().and_then(|pool| pool.usage().ok());
    usage.map_or(0, |usage| usage.own + usage.available)
}

#[derive(Clone, Copy)]
struct Range {
    start: usize,
    length: usize,
}

struct Pages {
    space: u64,
    /// Everything between [`START`] and here is mapped.
    end: u64,
    /// Page ranges that are free again. Unused entries have no length.
    free: [Range; 64],
    /// Blocks with pieces of their own. Unused entries have no length.
    large: [Large; MOST_LARGE],
}

#[derive(Clone, Copy)]
struct Large {
    range: Range,
    /// Whether the program gave some of it back. Then the rest can't go to the pool.
    is_split: bool,
}

const NOTHING: Range = Range {
    start: 0,
    length: 0,
};

static PAGES: Local<Pages> = Local::new(Pages {
    space: 0,
    end: START,
    free: [NOTHING; 64],
    large: [Large {
        range: NOTHING,
        is_split: false,
    }; MOST_LARGE],
});

/// With an account in the pool, everything comes from there, and nothing here touches
/// `memory`.
pub fn init(space: u64, memory: u64) -> Result<(), Error> {
    PAGES.with(|pages| pages.space = space);
    let pool = start::capability(POOL).ok().map(Account);
    let region = match pool {
        Some(_) => abi::NO_CAPABILITY,
        None => memory,
    };
    SUPPLY.with(|supply| *supply = Supply { region, pool });
    pool.map_or(Ok(()), |pool| lazy::init(space, pool))
}

/// The program's own address space, and the memory for everything here.
pub fn source() -> (u64, Memory) {
    (PAGES.with(|pages| pages.space), Memory)
}

/// A large block's mark in the pool is the number of its first page.
const fn mark(start: usize) -> u64 {
    start as u64 / FRAME_SIZE
}
const _: () = assert!(END / FRAME_SIZE <= u32::MAX as u64);

impl Pages {
    /// Returns zeroed pages. `length` must be a multiple of the page size.
    fn allocate(&mut self, length: usize) -> Result<usize, Error> {
        let fitting = self.free.iter_mut().filter(|r| r.length >= length);
        // The smallest, so that large ones stay whole.
        if let Some(range) = fitting.min_by_key(|r| r.length) {
            let start = range.start;
            range.start += length;
            range.length -= length;
            // SAFETY: the range is mapped, and nothing uses it any more.
            unsafe { (start as *mut u8).write_bytes(0, length) };
            return Ok(start);
        }
        if length >= LARGE_FROM
            && let Some(pool) = pool()
            && let Some(number) = self.large.iter().position(|l| l.range.length == 0)
        {
            return self.allocate_large(pool, number, length);
        }
        // If the last pages are free, only add to those. A window that grows needs that.
        let mut start = self.end;
        let mut last = self.free.iter_mut();
        if let Some(last) = last.find(|r| r.length > 0 && (r.start + r.length) as u64 == start) {
            start = last.start as u64;
            // SAFETY: the range is mapped, and nothing uses it any more.
            unsafe { (last.start as *mut u8).write_bytes(0, last.length) };
            last.length = 0;
        }
        let end = start.checked_add(length as u64);
        let end = end.filter(|end| *end <= LARGE).ok_or(Error::OutOfMemory)?;
        while self.end < end {
            if let Err(error) = self.add_page() {
                // Keep what it did get for a smaller request.
                self.release(start as usize, (self.end - start) as usize);
                return Err(error);
            }
        }
        Ok(start as usize)
    }

    /// The same, with pieces of its own, which `number` keeps.
    fn allocate_large(
        &mut self,
        pool: Account,
        number: usize,
        length: usize,
    ) -> Result<usize, Error> {
        // First, so that this never takes the last memory from others and then fails.
        if pool.usage()?.available < length as u64 / FRAME_SIZE {
            return Err(Error::OutOfMemory);
        }
        // The first gap that is large enough.
        let mut start = LARGE as usize;
        let overlaps = |start: usize| {
            let mut ranges = self.large.iter().map(|large| large.range);
            ranges.find(|r| r.length > 0 && r.start < start + length && start < r.start + r.length)
        };
        let fits = |start: usize| (END as usize - start) >= length;
        while fits(start)
            && let Some(range) = overlaps(start)
        {
            start = range.start + range.length;
        }
        if !fits(start) {
            return Err(Error::OutOfMemory);
        }
        let mut done = 0;
        while done < length {
            let part = (length - done).min(USABLE as usize * PAGE);
            let result = pool.take(mark(start)).and_then(|region| {
                let mut pages = (start + done..start + done + part).step_by(PAGE);
                let result = pages.try_for_each(|page| self.map_from(region, page as u64));
                delete(region).and(result)
            });
            if let Err(error) = result {
                self.give_back(pool, start, length);
                return Err(error);
            }
            done += part;
        }
        self.large[number] = Large {
            range: Range { start, length },
            is_split: false,
        };
        Ok(start)
    }

    /// Unmaps a large block, as far as it's mapped, and lets the pool have its memory.
    fn give_back(&self, pool: Account, start: usize, length: usize) {
        for page in (start..start + length).step_by(PAGE) {
            // SAFETY: nothing uses it any more.
            if unsafe { unmap(self.space, page as u64) }.is_err() {
                break;
            }
        }
        // If the pool is gone, so is this program soon.
        let _ = pool.give_back(mark(start));
    }

    fn add_page(&mut self) -> Result<(), Error> {
        self.map_new(self.end)?;
        self.end += FRAME_SIZE;
        Ok(())
    }

    /// Nothing may use this address yet.
    fn map_new(&self, address: u64) -> Result<(), Error> {
        self.map_from(Memory, address)
    }

    /// The same with a frame from somewhere else. Page tables always stay.
    fn map_from(&self, source: impl Source, address: u64) -> Result<(), Error> {
        let frame = make(source, kind::FRAME)?;
        // SAFETY: the callers know that nothing uses this address.
        let map = || unsafe { map(self.space, frame, address, access::READ_WRITE) };
        let result = match map() {
            Err(Error::NoPageTable) => add_tables(Memory, self.space, address).and_then(|()| map()),
            result => result,
        };
        delete(frame)?;
        result
    }

    fn release(&mut self, mut start: usize, mut length: usize) {
        let end = start + length;
        for number in 0..MOST_LARGE {
            let Large { range, is_split } = self.large[number];
            if range.length == 0 || end <= range.start || range.start + range.length <= start {
                continue;
            }
            if (range.start, range.length) == (start, length)
                && !is_split
                && let Some(pool) = pool()
            {
                self.give_back(pool, start, length);
                self.large[number].range = NOTHING;
                return;
            }
            self.large[number].is_split = true;
        }
        // Join it with free neighbours.
        for range in &mut self.free {
            if range.length > 0 && range.start + range.length == start {
                start = range.start;
            } else if range.length == 0 || range.start != start + length {
                continue;
            }
            length += range.length;
            range.length = 0;
        }
        // With no room to remember it, the memory is lost until the program ends.
        if let Some(range) = self.free.iter_mut().find(|r| r.length == 0) {
            *range = Range { start, length };
        }
    }
}

/// Maps a new page somewhere outside of what this module looks after.
pub fn add_page_at(address: u64) -> Result<(), Error> {
    assert!(!(START..END).contains(&address));
    PAGES.with(|pages| pages.map_new(address))
}

/// Maps pages that all programs share somewhere outside of what this module looks after, only to
/// read or execute. `first` is where they start in the region.
pub fn add_shared_pages(
    mut address: u64,
    region: u64,
    mut first: u64,
    mut count: u64,
    access: u64,
) -> Result<(), Error> {
    /// What one page table is for.
    const TABLE: u64 = 1 << 21;
    assert!(!(START..END).contains(&address));
    PAGES.with(|pages| {
        while count > 0 {
            let part = count.min((TABLE - address % TABLE) / FRAME_SIZE);
            // SAFETY: the callers know that nothing uses these addresses.
            let map = || unsafe { map_region(pages.space, region, address, first, part, access) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(Memory, pages.space, address)?;
                    map()?;
                }
                result => result?,
            }
            address += part * FRAME_SIZE;
            first += part;
            count -= part;
        }
        Ok(())
    })
}

/// Zeroed pages, or null.
fn pages(length: usize) -> *mut u8 {
    let Some(length) = length.checked_next_multiple_of(PAGE).filter(|l| *l > 0) else {
        return null_mut();
    };
    match PAGES.with(|pages| pages.allocate(length)) {
        Ok(start) => start as *mut u8,
        Err(_) => {
            // Some programs carry on, and only draw nothing.
            let line = line!("out of memory: no {} KiB in one piece\n", length >> 10);
            output(line.as_str().as_bytes());
            null_mut()
        }
    }
}

pub fn zeroed_pages(length: usize) -> Option<*mut u8> {
    Some(pages(length)).filter(|start| !start.is_null())
}

/// The opposite of [`zeroed_pages`].
pub fn release_pages(start: *mut u8, length: usize) {
    let length = length.next_multiple_of(PAGE);
    PAGES.with(|pages| pages.release(start as usize, length));
}

const PROT_ALL: i32 = 7;
const PROT_WRITE: i32 = 2;
const PROT_EXECUTE: i32 = 4;
const MAP_SHARED: i32 = 1;
const MAP_FIXED: i32 = 0x10;
const MAP_ANONYMOUS: i32 = 0x20;
const MAP_NORESERVE: i32 = 0x4000;
const MAP_FIXED_NOREPLACE: i32 = 0x10_0000;
const MAP_FAILED: *mut u8 = usize::MAX as *mut u8;

/// What a program may do with memory, as one of [`access`]. Nothing can be writable and
/// executable at once.
fn access_for(protection: i32) -> Result<u64, i32> {
    match protection {
        _ if protection & !PROT_ALL != 0 => Err(EINVAL),
        0 => Ok(access::NONE),
        _ if protection & PROT_WRITE != 0 && protection & PROT_EXECUTE != 0 => Err(EACCES),
        _ if protection & PROT_WRITE != 0 => Ok(access::READ_WRITE),
        _ if protection & PROT_EXECUTE != 0 => Ok(access::EXECUTE),
        _ => Ok(access::READ),
    }
}

/// Memory that isn't from a file only takes room once the program uses it, see [`lazy`].
/// If the program has no account in the pool, it gets all of it now, always readable and
/// writable. That's also so for a file, whose memory is a copy, so nobody may expect to
/// change the file through it, or to see later changes. Only memory from `memfd_create` is
/// really shared.
#[unsafe(no_mangle)]
extern "C" fn mmap(
    hint: *mut u8,
    length: usize,
    protection: i32,
    flags: i32,
    file: i32,
    offset: i64,
) -> *mut u8 {
    let _lock = hold();
    let is_file = flags & MAP_ANONYMOUS == 0;
    if !is_file && lazy::is_on() {
        let place = match flags {
            _ if flags & MAP_FIXED_NOREPLACE != 0 => Place::Free,
            _ if flags & MAP_FIXED != 0 => Place::Fixed,
            _ => Place::Near,
        };
        let result = (|| {
            let length = length.checked_next_multiple_of(PAGE).ok_or(ENOMEM)?;
            if length == 0 {
                return Err(EINVAL);
            }
            let access = access_for(protection)?;
            let promise = access == access::READ_WRITE && flags & MAP_NORESERVE == 0;
            lazy::reserve(hint as usize, length, access, place, promise)
        })();
        return match result {
            Ok(start) => start as *mut u8,
            Err(error) => {
                set_errno(error);
                MAP_FAILED
            }
        };
    }
    let changes_file = is_file && flags & MAP_SHARED != 0 && protection & PROT_WRITE != 0;
    let unsupported =
        flags & (MAP_FIXED | MAP_FIXED_NOREPLACE) != 0 || protection & PROT_EXECUTE != 0;
    if is_file && flags & MAP_SHARED != 0 && !unsupported {
        match shared::map(file, offset, length) {
            Ok(Some(start)) => return start,
            // Another kind of file.
            Ok(None) => {}
            Err(why) => {
                set_errno(why as i32);
                return MAP_FAILED;
            }
        }
    }
    if unsupported || changes_file || length == 0 {
        set_errno(EINVAL);
        return MAP_FAILED;
    }
    // Whoever may change the file expects to see that in memory, and a copy never does.
    // Databases use normal reads instead then.
    if is_file && flags & MAP_SHARED != 0 && get(file).is_ok_and(|open| open.can_write) {
        const ENODEV: i32 = 19;
        set_errno(ENODEV);
        return MAP_FAILED;
    }
    let result = match is_file {
        true => copy_to_pages(file, offset, length),
        false => zeroed_pages(length).ok_or(ENOMEM),
    };
    result.unwrap_or_else(|error| {
        set_errno(error);
        MAP_FAILED
    })
}

/// # Safety
/// The range must come from [`mmap`], and nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn munmap(start: *mut u8, length: usize) -> i32 {
    let _lock = hold();
    let start = start as usize;
    let length = length.next_multiple_of(PAGE);
    if !start.is_multiple_of(PAGE) || length == 0 {
        return set_errno(EINVAL);
    }
    if lazy::is_here(start) {
        return lazy::release(start, length).map_or_else(set_errno, |()| 0);
    }
    if !shared::unmap(start) && !gpu::unmap(start) {
        PAGES.with(|pages| pages.release(start, length));
    }
    0
}

/// Memory never goes to a disk, so it's always locked.
#[unsafe(no_mangle)]
extern "C" fn mlock(_start: *const u8, _length: usize) -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn munlock(_start: *const u8, _length: usize) -> i32 {
    0
}

/// This changes something for memory in [`lazy`], and for the program's own code and data.
/// All other memory stays readable and writable, so guard pages don't work there.
#[unsafe(no_mangle)]
extern "C" fn mprotect(start: *mut u8, length: usize, protection: i32) -> i32 {
    let protection = match lazy::is_for_code(start as usize, length) {
        true if protection == PROT_ALL => PROT_ALL & !PROT_WRITE,
        _ => protection,
    };
    let result = access_for(protection).and_then(|access| {
        if lazy::is_here(start as usize) {
            return lazy::change(start as usize, length, access);
        }
        // The linker puts programs below everything else.
        if (start as u64).saturating_add(length as u64) <= START {
            return lazy::change_own(start as usize, length, access);
        }
        match access {
            access::EXECUTE => Err(EACCES),
            _ => Ok(()),
        }
    });
    result.map_or_else(set_errno, |()| 0)
}

/// `MADV_DONTNEED` must leave zeros behind, and `MADV_FREE` may do the same. Any other
/// advice can be ignored.
///
/// # Safety
/// As for [`munmap`], but the memory stays usable.
#[unsafe(no_mangle)]
unsafe extern "C" fn madvise(start: *mut u8, length: usize, advice: i32) -> i32 {
    const DONT_NEED: i32 = 4;
    const FREE: i32 = 8;
    // The others here only hope for something. What isn't here asks for more than that,
    // or is a number that nobody knows, and some programs try one to see what happens.
    // Those from 10 on are DONTFORK, DOFORK, MERGEABLE, UNMERGEABLE, HUGEPAGE, NOHUGEPAGE,
    // DONTDUMP and DODUMP, and the last ones COLD and PAGEOUT.
    if !matches!(advice, 0..=4 | FREE | 10..=17 | 20 | 21) {
        return set_errno(EINVAL);
    }
    if lazy::is_here(start as usize) {
        return match advice {
            DONT_NEED | FREE => lazy::empty(start as usize, length).map_or_else(set_errno, |()| 0),
            _ => 0,
        };
    }
    if advice == DONT_NEED {
        // SAFETY: the caller gives up what is in this memory.
        unsafe { start.write_bytes(0, length.next_multiple_of(PAGE)) };
    }
    0
}

/// Sits right before every block that `malloc` returns.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Header {
    /// The memory that this block is in, header included.
    start: *mut u8,
    length: usize,
}

const HEADER: usize = size_of::<Header>();
/// Smaller memory comes in powers of two from here on, and in one and a half times those.
/// Larger comes as pages.
const SMALLEST: usize = 32;
const CLASSES: usize = 23;
const LARGEST: usize = length_of(CLASSES - 1);
const _: () = assert!(LARGEST == 16 * PAGE);

/// Free memory of each size, as linked lists.
static SMALL: Local<[*mut u8; CLASSES]> = Local::new([null_mut(); CLASSES]);

const fn length_of(class: usize) -> usize {
    let whole = SMALLEST << (class / 2);
    whole + whole / 2 * (class % 2)
}

/// The smallest that has room for this. It must be at most [`LARGEST`].
fn class_of(length: usize) -> usize {
    let length = length.max(SMALLEST);
    // The largest power of two that isn't larger.
    let power = length.ilog2();
    let class = (power - SMALLEST.ilog2()) as usize * 2;
    let rest = length - (1 << power);
    class + usize::from(rest > 0) + usize::from(rest > 1 << (power - 1))
}

/// How much memory gets divided into blocks of this length at once: whole pages, and not
/// much is left over.
fn divided_at_once(length: usize) -> usize {
    match length {
        ..=1024 => PAGE,
        // One and a half times a power of two fits into three times that.
        _ if length.is_power_of_two() => length.max(PAGE),
        _ => (length * 2).max(3 * PAGE),
    }
}

/// How many free blocks of a length a thread keeps for itself at most.
fn most_kept(length: usize) -> u32 {
    const BYTES: usize = 64 << 10;
    (BYTES / length).clamp(2, 128) as u32
}

/// Free memory that one thread keeps for itself. So most calls need no lock, which all
/// threads of a program would wait for.
pub struct Cache {
    lists: [Cell<*mut u8>; CLASSES],
    counts: [Cell<u32>; CLASSES],
}

impl Cache {
    pub const fn new() -> Self {
        Self {
            lists: [const { Cell::new(null_mut()) }; CLASSES],
            counts: [const { Cell::new(0) }; CLASSES],
        }
    }

    fn take(&self, class: usize) -> Option<*mut u8> {
        let first = self.lists[class].get();
        if first.is_null() {
            return None;
        }
        // SAFETY: free memory starts with a pointer to the next.
        self.lists[class].set(unsafe { first.cast::<*mut u8>().read() });
        self.counts[class].set(self.counts[class].get() - 1);
        Some(first)
    }

    fn put(&self, start: *mut u8, class: usize) {
        // SAFETY: nothing uses the memory, and it's large enough.
        unsafe { start.cast::<*mut u8>().write(self.lists[class].get()) };
        self.lists[class].set(start);
        self.counts[class].set(self.counts[class].get() + 1);
    }

    /// Lets others have what is more than this.
    fn shrink(&self, class: usize, to: u32) {
        let _lock = hold();
        while self.counts[class].get() > to
            && let Some(start) = self.take(class)
        {
            free_small(start, class);
        }
    }

    /// Lets others have everything.
    pub fn empty(&self) {
        (0..CLASSES).for_each(|class| self.shrink(class, 0));
    }

    /// Gets some more memory. Returns false if there is none.
    #[cold]
    fn fill(&self, class: usize) -> bool {
        let length = length_of(class);
        let _lock = hold();
        for _ in 0..most_kept(length) / 2 {
            let first = SMALL.with(|lists| lists[class]);
            if first.is_null() {
                break;
            }
            // SAFETY: free memory starts with a pointer to the next.
            SMALL.with(|lists| lists[class] = unsafe { first.cast::<*mut u8>().read() });
            self.put(first, class);
        }
        if self.counts[class].get() > 0 {
            return true;
        }
        let all = divided_at_once(length);
        let start = pages(all);
        if start.is_null() {
            return false;
        }
        for offset in (0..=all - length).step_by(length) {
            self.put(start.wrapping_add(offset), class);
        }
        true
    }
}

pub fn allocate(size: usize, alignment: usize) -> *mut u8 {
    let alignment = alignment.max(HEADER);
    // Everything is aligned to 16 bytes anyway.
    let Some(needed) = size.checked_add(HEADER + alignment - 16) else {
        return null_mut();
    };
    let (start, length) = if needed <= LARGEST {
        let class = class_of(needed);
        (small(class), length_of(class))
    } else {
        let Some(length) = needed.checked_next_multiple_of(PAGE) else {
            return null_mut();
        };
        (pages(length), length)
    };
    if start.is_null() {
        return start;
    }
    let offset = (start as usize + HEADER).next_multiple_of(alignment) - start as usize;
    let block = start.wrapping_add(offset);
    // SAFETY: both are inside the new memory, since `needed` left room.
    unsafe {
        block
            .cast::<Header>()
            .sub(1)
            .write(Header { start, length })
    };
    block
}

fn small(class: usize) -> *mut u8 {
    let cache = &threads::current().cache;
    if let Some(start) = cache.take(class) {
        return start;
    }
    match cache.fill(class) {
        true => cache.take(class).unwrap_or(null_mut()),
        false => null_mut(),
    }
}

/// Lets any thread have the memory.
fn free_small(start: *mut u8, class: usize) {
    SMALL.with(|lists| {
        // SAFETY: nothing uses the memory, and it's large enough.
        unsafe { start.cast::<*mut u8>().write(lists[class]) };
        lists[class] = start;
    });
}

/// # Safety
/// `block` must come from [`allocate`].
unsafe fn header(block: *mut u8) -> Header {
    // SAFETY: `allocate` wrote it there.
    unsafe { block.cast::<Header>().sub(1).read() }
}

#[unsafe(no_mangle)]
pub extern "C" fn malloc(size: usize) -> *mut u8 {
    let block = allocate(size, HEADER);
    if block.is_null() {
        set_errno(ENOMEM);
    }
    block
}

#[unsafe(no_mangle)]
extern "C" fn calloc(count: usize, size: usize) -> *mut u8 {
    let Some(size) = count.checked_mul(size) else {
        set_errno(ENOMEM);
        return null_mut();
    };
    let block = malloc(size);
    if !block.is_null() {
        // SAFETY: the block is new and has this size.
        unsafe { block.write_bytes(0, size) };
    }
    block
}

/// # Safety
/// `block` must be null or come from one of these functions, and nothing may
/// use it any more.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn free(block: *mut u8) {
    if block.is_null() {
        return;
    }
    // SAFETY: the caller guarantees it.
    let Header { start, length } = unsafe { header(block) };
    if length <= LARGEST {
        let class = class_of(length);
        let cache = &threads::current().cache;
        cache.put(start, class);
        let most = most_kept(length);
        if cache.counts[class].get() > most {
            cache.shrink(class, most / 2);
        }
    } else {
        PAGES.with(|pages| pages.release(start as usize, length));
    }
}

/// How much of a block the program may use, which can be more than it asked for.
///
/// # Safety
/// As for [`free`].
#[unsafe(no_mangle)]
unsafe extern "C" fn malloc_usable_size(block: *mut u8) -> usize {
    if block.is_null() {
        return 0;
    }
    // SAFETY: the caller guarantees it.
    let Header { start, length } = unsafe { header(block) };
    start as usize + length - block as usize
}

/// # Safety
/// As for [`free`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn realloc(block: *mut u8, size: usize) -> *mut u8 {
    if block.is_null() {
        return malloc(size);
    }
    // SAFETY: the caller guarantees it.
    let available = unsafe { malloc_usable_size(block) };
    if size <= available {
        return block;
    }
    let new = malloc(size);
    if !new.is_null() {
        // SAFETY: the new block is larger, and both are separate.
        unsafe {
            ptr::copy_nonoverlapping(block, new, available);
            free(block);
        }
    }
    new
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_memalign(result: *mut *mut u8, alignment: usize, size: usize) -> i32 {
    if !alignment.is_power_of_two() || alignment < size_of::<usize>() {
        return EINVAL;
    }
    let block = allocate(size, alignment);
    if block.is_null() {
        return ENOMEM;
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write(block) };
    0
}
