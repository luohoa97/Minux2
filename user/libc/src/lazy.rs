//! Memory for `mmap` that a program only takes once it uses it.
//!
//! `mmap` just remembers which addresses belong to the program now, and what it may do
//! there. The first use of a page is a page fault, and the kernel lets the thread handle
//! that itself, on a small stack of its own. Here it gets a page, and then goes on where
//! it was. So a program can reserve far more than there is, as browsers do.
//!
//! The memory comes from the pool in pieces of [`USABLE`] frames, see [`rt::pool`]. Each
//! frame has a home, an address where it's mapped while the program doesn't use it. When
//! all frames of a piece are at home again, the piece goes back to the pool.
//!
//! Nothing in here may use memory from `mmap` itself, since handling a page fault can't
//! cause another one. So it has tables of its own.

use crate::{
    Local, descriptors,
    heap::{Memory, PAGE},
    lock::hold,
    posix::{EACCES, EEXIST, EINVAL, ENOMEM, ENOSYS, output, set_errno},
    threads,
};
use abi::{Error, FRAME_SIZE, access, kind};
use core::{
    arch::naked_asm,
    cell::UnsafeCell,
    fmt::{self, Write},
    marker::PhantomData,
    ops::Range,
    ptr::null_mut,
};
use rt::{
    object::{delete, make, make_region, map, map_table, move_pages, protect, unmap_pages},
    pool::{Account, USABLE},
    syscall,
};

/// What `mmap` hands out is from here to [`END`]. Nothing else uses these addresses, or
/// those of the tables and homes.
const START: usize = 0x100_0000_0000;
const END: usize = START + (32 << 40);
/// The last part of that is for code that programs write themselves, see `minux/jit.h`.
const CODE: usize = END - (1 << 40);
const HOMES: u64 = 0x80_0000_0000;
const REGIONS: u64 = 0x70_0000_0000;
const PIECES: u64 = 0x71_0000_0000;
const NODES: u64 = 0x72_0000_0000;

/// How many homes there are for a piece. Not all are used, but it makes a power of two.
const HOMES_EACH: usize = 128;
const FRAMES: usize = USABLE as usize;
const ALL: u128 = (1 << FRAMES) - 1;
const _: () = assert!(FRAMES < HOMES_EACH);
/// The number of a home's page is its mark in the pool, which has 32 bits.
const _: () = assert!(START as u64 / FRAME_SIZE <= u32::MAX as u64);
const MOST_PIECES: usize = (START - HOMES as usize) / PAGE / HOMES_EACH;
/// How many pieces it keeps for later although the program uses nothing of them.
const SPARE: usize = 8;

/// Entries of one node of the tree, as a power of two. Each is a `u32`.
const BITS: usize = 10;
const ROOTS: usize = ((END - START) / PAGE) >> (3 * BITS);

/// A list outside of the heap, which grows page by page and never moves.
struct List<T> {
    start: u64,
    length: usize,
    /// In bytes.
    mapped: u64,
    is_for: PhantomData<T>,
}

impl<T: Copy> List<T> {
    const fn new(start: u64) -> Self {
        Self {
            start,
            length: 0,
            mapped: 0,
            is_for: PhantomData,
        }
    }

    fn all(&self) -> &[T] {
        if self.length == 0 {
            return &[];
        }
        // SAFETY: that many are mapped and were written, and only this uses the memory.
        unsafe { core::slice::from_raw_parts(self.start as *const T, self.length) }
    }

    fn all_mut(&mut self) -> &mut [T] {
        if self.length == 0 {
            return &mut [];
        }
        // SAFETY: as above.
        unsafe { core::slice::from_raw_parts_mut(self.start as *mut T, self.length) }
    }

    /// Makes room for some more, so that [`Self::insert`] can't fail.
    fn reserve(&mut self, tables: &mut Tables, more: usize) -> Result<(), Error> {
        let needed = ((self.length + more) * size_of::<T>()) as u64;
        while self.mapped < needed {
            tables.add_page(self.start + self.mapped)?;
            self.mapped += FRAME_SIZE;
        }
        Ok(())
    }

    /// Needs [`Self::reserve`] first.
    fn insert(&mut self, at: usize, value: T) {
        assert!(((self.length + 1) * size_of::<T>()) as u64 <= self.mapped);
        // SAFETY: there is room for one more, and whatever is in new memory is only
        // overwritten.
        unsafe {
            let place = (self.start as *mut T).add(at);
            place.copy_to(place.add(1), self.length - at);
            place.write(value);
        }
        self.length += 1;
    }

    /// The same at the end, with nothing but zeros. That only works for a list that nothing
    /// was ever removed from.
    fn add_zeros(&mut self) {
        assert!(((self.length + 1) * size_of::<T>()) as u64 <= self.mapped);
        self.length += 1;
    }

    fn remove(&mut self, range: Range<usize>) {
        let count = range.len();
        self.all_mut().copy_within(range.end.., range.start);
        self.length -= count;
    }
}

/// The program's address space.
struct Tables {
    space: u64,
    /// A page table that wasn't needed after all, for the next time.
    spare: Option<u64>,
}

impl Tables {
    /// Adds the page tables that an address needs.
    fn add(&mut self, address: u64) -> Result<(), Error> {
        loop {
            let table = match self.spare.take() {
                Some(table) => table,
                None => make(Memory, kind::PAGE_TABLE)?,
            };
            match map_table(self.space, table, address) {
                Ok(()) => delete(table)?,
                Err(error) => {
                    self.spare = Some(table);
                    return match error {
                        Error::AlreadyMapped => Ok(()),
                        error => Err(error),
                    };
                }
            }
        }
    }

    /// Does something again with page tables, if they were missing.
    fn with(
        &mut self,
        address: u64,
        mut f: impl FnMut(u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        match f(self.space) {
            Err(Error::NoPageTable) => {
                self.add(address)?;
                f(self.space)
            }
            result => result,
        }
    }

    /// Maps a frame, and forgets its handle.
    fn map(&mut self, frame: u64, address: u64, access: u64) -> Result<(), Error> {
        // SAFETY: the callers know that nothing uses this address.
        let result = self.with(address, |space| unsafe {
            map(space, frame, address, access)
        });
        delete(frame)?;
        result
    }

    /// Maps a new page for one of the lists.
    fn add_page(&mut self, address: u64) -> Result<(), Error> {
        let frame = make(Memory, kind::FRAME)?;
        self.map(frame, address, access::READ_WRITE)
    }
}

/// Addresses that belong to the program. Neighbours differ in what they allow.
#[derive(Clone, Copy)]
struct Region {
    start: usize,
    end: usize,
    /// One of [`access`].
    access: u64,
}

#[derive(Clone, Copy)]
struct Piece {
    /// Whether it's from the pool now. Otherwise the place is free.
    is_here: bool,
    /// How many frames were made of it.
    made: usize,
    /// A bit for each frame that is at home.
    free: u128,
}

struct Lazy {
    pool: Account,
    tables: Tables,
    /// Sorted, and never overlapping.
    regions: List<Region>,
    /// Which frame each page has: a tree with the page's number as the key. A node has
    /// the numbers of nodes, and one at the bottom those of homes. Zero is none, and they
    /// all count from one.
    roots: [u32; ROOTS],
    nodes: List<[u32; 1 << BITS]>,
    pieces: List<Piece>,
    /// No piece before this one has free frames.
    lowest: usize,
    /// How many pieces are completely at home.
    whole: usize,
    /// The piece that frames are made of, and its region.
    current: Option<(usize, u64)>,
    /// Whether threads can switch to a view of [`CODE`] that lets them write there.
    has_view: bool,
}

static LAZY: Local<Option<Lazy>> = Local::new(None);

/// Where a home is.
const fn home_address(home: usize) -> u64 {
    HOMES + home as u64 * FRAME_SIZE
}

fn mark(piece: usize) -> u64 {
    home_address(piece * HOMES_EACH) / FRAME_SIZE
}

const fn number(address: usize) -> usize {
    (address - START) / PAGE
}

const fn address(page: usize) -> usize {
    START + page * PAGE
}

/// Whether [`mmap`](reserve) gives out such addresses.
pub fn is_here(address: usize) -> bool {
    (START..END).contains(&address)
}

/// Where a program wants its memory.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// There if possible, or else anywhere.
    Near,
    /// Only there, whatever is there now.
    Fixed,
    /// Only there, and only if nothing is.
    Free,
}

impl Lazy {
    // Which addresses belong to the program.

    /// The first region that ends after this address.
    fn first_after(&self, address: usize) -> usize {
        self.regions.all().partition_point(|r| r.end <= address)
    }

    fn is_free(&self, range: &Range<usize>) -> bool {
        let next = self.regions.all().get(self.first_after(range.start));
        next.is_none_or(|r| r.start >= range.end)
    }

    /// The first gap of this size.
    fn find_gap(&self, length: usize, within: &Range<usize>) -> Option<usize> {
        let mut start = within.start;
        for region in &self.regions.all()[self.first_after(start)..] {
            if region.start >= within.end {
                break;
            }
            if region.start.saturating_sub(start) >= length {
                return Some(start);
            }
            start = region.end;
        }
        (within.end.saturating_sub(start) >= length).then_some(start)
    }

    /// Lets threads write to [`CODE`] while others run what is there.
    fn add_view(&mut self) -> Result<(), Error> {
        if self.has_view {
            return Ok(());
        }
        let space = make(Memory, kind::SPACE)?;
        let (start, end) = (CODE as u64, END as u64);
        for view in [space].into_iter().chain([abi::NO_CAPABILITY; 3]) {
            // For the page tables. That's all of a piece from the pool.
            let tables = make_region(Memory, USABLE - 1)?;
            let arguments = [self.tables.space, view, tables, start, end, 0];
            // SAFETY: this changes nothing for threads that don't ask for it.
            unsafe { syscall(abi::SECOND_VIEW, arguments) }?;
            delete(tables)?;
        }
        delete(space)?;
        self.has_view = true;
        Ok(())
    }

    /// Makes sure that no region goes across this address. There must be room for one.
    fn split(&mut self, address: usize) {
        let i = self.first_after(address);
        if let Some(region) = self.regions.all_mut().get_mut(i)
            && region.start < address
        {
            let first = Region {
                end: address,
                ..*region
            };
            region.start = address;
            self.regions.insert(i, first);
        }
    }

    /// The regions inside a range. None of them reaches out of it.
    fn cut_out(&mut self, range: &Range<usize>) -> Result<Range<usize>, Error> {
        self.regions.reserve(&mut self.tables, 3)?;
        self.split(range.start);
        self.split(range.end);
        Ok(self.first_after(range.start)..self.first_after(range.end))
    }

    /// Joins regions from `first` to `last` with those before them that allow the same.
    fn join(&mut self, first: usize, last: usize) {
        for i in (first.max(1)..=last).rev() {
            if let [.., before, region] = &mut self.regions.all_mut()[..=i]
                && before.end == region.start
                && before.access == region.access
            {
                before.end = region.end;
                self.regions.remove(i..i + 1);
            }
        }
    }

    /// Joins what is in the range, and it with what is around it.
    fn join_around(&mut self, range: &Range<usize>) {
        let first = self.first_after(range.start);
        let last = self.first_after(range.end);
        if self.regions.length > 0 {
            self.join(first, last.min(self.regions.length - 1));
        }
    }

    fn reserve(
        &mut self,
        hint: usize,
        length: usize,
        access: u64,
        place: Place,
    ) -> Result<usize, i32> {
        let wanted = hint..hint.checked_add(length).ok_or(ENOMEM)?;
        let fits = is_here(hint) && wanted.end <= END && hint.is_multiple_of(PAGE);
        let range = match place {
            Place::Fixed if !hint.is_multiple_of(PAGE) => return Err(EINVAL),
            Place::Fixed | Place::Free if !fits => return Err(ENOMEM),
            Place::Free if !self.is_free(&wanted) => return Err(EEXIST),
            Place::Near if !fits || !self.is_free(&wanted) => {
                let start = self.find_gap(length, &(START..CODE)).ok_or(ENOMEM)?;
                start..start + length
            }
            _ => wanted,
        };
        self.release(&range).map_err(|_| ENOMEM)?;
        // It left room for this one.
        let new = Region {
            start: range.start,
            end: range.end,
            access,
        };
        self.regions.insert(self.first_after(range.start), new);
        self.join_around(&range);
        Ok(range.start)
    }

    /// The addresses don't belong to the program any more, as far as they did.
    fn release(&mut self, range: &Range<usize>) -> Result<(), Error> {
        let regions = self.cut_out(range)?;
        if !regions.is_empty() {
            self.empty(range)?;
            self.regions.remove(regions);
        }
        Ok(())
    }

    fn change(&mut self, range: &Range<usize>, access: u64) -> Result<(), i32> {
        // All of it must belong to the program.
        let mut end = range.start;
        for region in &self.regions.all()[self.first_after(range.start)..] {
            if region.start > end || end >= range.end {
                break;
            }
            end = region.end;
        }
        if end < range.end {
            return Err(ENOMEM);
        }
        let regions = self.cut_out(range).map_err(|_| ENOMEM)?;
        for region in &mut self.regions.all_mut()[regions] {
            region.access = access;
        }
        self.join_around(range);
        // Pages that aren't there yet get it when they are.
        let end = number(range.end);
        let mut page = number(range.start);
        while let Some(first) = self.find_used(page, end) {
            let count = (end - first).min(abi::MOST_PAGES as usize);
            let start = address(first) as u64;
            // SAFETY: the program wants this for its own memory.
            let result = unsafe { protect(self.tables.space, start, count as u64, access) };
            result.map_err(|_| EINVAL)?;
            page = first + count;
        }
        Ok(())
    }

    // Which frames pages have.

    fn node(&self, number: u32) -> &[u32; 1 << BITS] {
        &self.nodes.all()[number as usize - 1]
    }

    /// The frame of a page, as a home, if it has one.
    fn home_of(&self, page: usize) -> Option<usize> {
        self.find_used(page, page + 1)?;
        let mut node = self.roots[page >> (3 * BITS)];
        for level in [2, 1, 0] {
            node = self.node(node)[page >> (level * BITS) & ((1 << BITS) - 1)];
        }
        Some(node as usize - 1)
    }

    /// The first page from here on that has a frame.
    fn find_used(&self, mut page: usize, end: usize) -> Option<usize> {
        while page < end {
            let mut level = 3;
            let mut node = self.roots[page >> (3 * BITS)];
            while node != 0 && level > 0 {
                level -= 1;
                node = self.node(node)[page >> (level * BITS) & ((1 << BITS) - 1)];
            }
            if node != 0 {
                return Some(page);
            }
            // Nothing below here.
            page = ((page >> (level * BITS)) + 1) << (level * BITS);
        }
        None
    }

    /// The place in the tree for a page's home. This adds the nodes that it needs.
    fn entry(&mut self, page: usize) -> Result<&mut u32, Error> {
        self.nodes.reserve(&mut self.tables, 3)?;
        let mut entry: *mut u32 = &raw mut self.roots[page >> (3 * BITS)];
        for level in [2, 1, 0] {
            // SAFETY: it's in `roots` or a node, which never move.
            let node = unsafe { &mut *entry };
            if *node == 0 {
                self.nodes.add_zeros();
                *node = self.nodes.length as u32;
            }
            let node = *node as usize - 1;
            entry = &raw mut self.nodes.all_mut()[node][page >> (level * BITS) & ((1 << BITS) - 1)];
        }
        // SAFETY: as above.
        Ok(unsafe { &mut *entry })
    }

    /// Takes all frames from a range.
    fn empty(&mut self, range: &Range<usize>) -> Result<(), Error> {
        let end = number(range.end);
        let mut page = number(range.start);
        while let Some(first) = self.find_used(page, end) {
            let home = self.home_of(first).expect("just found");
            // Often, pages that follow each other have frames that do too.
            let most = (end - first).min(HOMES_EACH - home % HOMES_EACH);
            let mut count = 1;
            while count < most && self.home_of(first + count) == Some(home + count) {
                count += 1;
            }
            self.send_home(first, home, count)?;
            page = first + count;
        }
        Ok(())
    }

    // Frames.

    fn send_home(&mut self, page: usize, home: usize, count: usize) -> Result<(), Error> {
        let (from, to) = (address(page) as u64, home_address(home));
        // SAFETY: the program doesn't want what is there any more, and only this uses homes.
        self.tables.with(to, |space| unsafe {
            move_pages(space, from, to, count as u64, access::READ_WRITE)
        })?;
        for page in page..page + count {
            *self.entry(page)? = 0;
        }
        let number = home / HOMES_EACH;
        let piece = &mut self.pieces.all_mut()[number];
        piece.free |= ((1 << count) - 1) << (home % HOMES_EACH);
        self.lowest = self.lowest.min(number);
        if piece.free == ALL {
            if self.whole < SPARE {
                self.whole += 1;
                return Ok(());
            }
            *piece = Piece {
                is_here: false,
                made: 0,
                free: 0,
            };
            let start = home_address(number * HOMES_EACH);
            // SAFETY: all of them are at home, so nothing uses them.
            unsafe { unmap_pages(self.tables.space, start, USABLE) }?;
            self.pool.give_back(mark(number))?;
        }
        Ok(())
    }

    /// A frame that is at home, if any is. It doesn't count as free any more.
    fn take_free(&mut self) -> Option<usize> {
        let pieces = &mut self.pieces.all_mut()[self.lowest..];
        let Some((i, piece)) = pieces.iter_mut().enumerate().find(|(_, p)| p.free != 0) else {
            self.lowest = self.pieces.length;
            return None;
        };
        if piece.free == ALL {
            self.whole -= 1;
        }
        let frame = piece.free.trailing_zeros() as usize;
        piece.free &= piece.free - 1;
        self.lowest += i;
        Some(self.lowest * HOMES_EACH + frame)
    }

    /// The piece to make frames of, and its region.
    fn current(&mut self) -> Result<(usize, u64), Error> {
        if let Some(current) = self.current {
            return Ok(current);
        }
        let free = self.pieces.all().iter().position(|piece| !piece.is_here);
        let number = free.unwrap_or(self.pieces.length);
        if number == MOST_PIECES {
            return Err(Error::OutOfMemory);
        }
        self.pieces.reserve(&mut self.tables, 1)?;
        let region = self.pool.take(mark(number))?;
        let new = Piece {
            is_here: true,
            made: 0,
            free: 0,
        };
        match self.pieces.all_mut().get_mut(number) {
            Some(piece) => *piece = new,
            None => self.pieces.insert(number, new),
        }
        self.current = Some((number, region));
        Ok((number, region))
    }

    /// Gives a page a frame with zeros.
    fn fill(&mut self, page: usize, access: u64) -> Result<(), Error> {
        // First, since this can fail.
        self.entry(page)?;
        let to = address(page) as u64;
        let home = if let Some(home) = self.take_free() {
            let from = home_address(home);
            // SAFETY: it's mapped there, and nothing else uses it. Then it goes to where
            // nothing is. If that fails, the frame is lost, but the program is about to end.
            unsafe { (from as *mut u8).write_bytes(0, PAGE) };
            // SAFETY: as above.
            self.tables.with(to, |space| unsafe {
                move_pages(space, from, to, 1, access)
            })?;
            home
        } else {
            let (number, region) = self.current()?;
            let frame = make(region, kind::FRAME)?;
            let piece = &mut self.pieces.all_mut()[number];
            let home = number * HOMES_EACH + piece.made;
            piece.made += 1;
            if piece.made == FRAMES {
                self.current = None;
                delete(region)?;
            }
            self.tables.map(frame, to, access)?;
            home
        };
        *self.entry(page)? = home as u32 + 1;
        Ok(())
    }

    /// Handles a page fault. False if the program did something that it may not.
    fn fault(&mut self, address: usize, error: u64) -> Result<bool, Error> {
        const WRITE: u64 = 1 << 1;
        const EXECUTE: u64 = 1 << 4;
        let region = self.regions.all().get(self.first_after(address));
        let Some(region) = region.filter(|r| r.start <= address) else {
            return Ok(false);
        };
        let access = region.access;
        let writes_code = address >= CODE && threads::current().writes_code.get();
        let is_allowed = match access {
            access::NONE => false,
            access::EXECUTE if writes_code => error & EXECUTE == 0,
            access if error & WRITE != 0 => access == access::READ_WRITE,
            access if error & EXECUTE != 0 => access == access::EXECUTE,
            _ => true,
        };
        let page = number(address);
        // If it has one, another thread was faster, or just changed what is allowed.
        if is_allowed && self.home_of(page).is_none() {
            self.fill(page, access)?;
        }
        Ok(is_allowed)
    }

    /// How many bytes the program could still get.
    fn available(&self) -> Result<usize, Error> {
        let free = self
            .pieces
            .all()
            .iter()
            .map(|p| p.free.count_ones() as usize);
        let own = free.sum::<usize>() * PAGE;
        Ok(own + self.pool.usage()?.available as usize * PAGE)
    }
}

/// How large the stack of a thread is that it handles page faults on.
pub const STACK: usize = 16 << 10;

#[repr(align(16))]
struct Stack(UnsafeCell<[u8; STACK]>);
// SAFETY: only the first thread uses it.
unsafe impl Sync for Stack {}
static FIRST_STACK: Stack = Stack(UnsafeCell::new([0; STACK]));

/// From now on, `mmap` can use this. Call it from the first thread.
pub fn init(space: u64, pool: Account) -> Result<(), Error> {
    LAZY.with(|lazy| {
        *lazy = Some(Lazy {
            pool,
            tables: Tables { space, spare: None },
            regions: List::new(REGIONS),
            roots: [0; ROOTS],
            nodes: List::new(NODES),
            pieces: List::new(PIECES),
            lowest: 0,
            whole: 0,
            current: None,
            has_view: false,
        });
    });
    handle_faults(FIRST_STACK.0.get() as usize + STACK)
}

/// Without an account in the pool, there is none of this.
pub fn is_on() -> bool {
    LAZY.with(|lazy| lazy.is_some())
}

/// The calling thread handles its page faults from now on. Its stack for that ends here.
pub fn handle_faults(stack_end: usize) -> Result<(), Error> {
    let entry = on_fault as *const () as u64;
    // SAFETY: the handler only uses that stack.
    unsafe { syscall(abi::ON_FAULT, [entry, stack_end as u64, 0, 0, 0, 0]) }.map(|_| ())
}

/// The kernel sends threads here, with the arguments of [`handle`] in registers. It keeps
/// all others, except for those for floating point.
#[unsafe(naked)]
extern "C" fn on_fault() -> ! {
    naked_asm!(
        "sub rsp, 512",
        "fxsave64 [rsp]",
        "mov rcx, rbp",
        "call {handle}",
        "fxrstor64 [rsp]",
        "mov rdi, rax",
        "mov eax, {done}",
        "syscall",
        "ud2",
        handle = sym handle,
        done = const abi::FAULT_DONE,
    )
}

/// Returns what [`abi::FAULT_DONE`] wants. The thread was at the instruction `at`, and
/// `frame` is what it had in `rbp`.
extern "C" fn handle(address: usize, error: u64, at: usize, frame: usize) -> u64 {
    if error >> 32 == 0 && is_here(address) && fill(address, error) {
        return 0;
    }
    report(address, error, at, frame);
    1
}

/// Says where the program dies, so that someone can find the function. The program's file
/// has the same addresses, since nothing moves it.
fn report(address: usize, error: u64, at: usize, frame: usize) {
    const MOST_CALLERS: usize = 24;
    let mut line = Line::new();
    let what = match error {
        error if error >> 32 != 0 => {
            // Most of these are programs that stop themselves because something is wrong.
            let _ = writeln!(line, "stopped by CPU exception {}, at {at:#x}", error >> 32);
            ""
        }
        error if error & 1 << 4 != 0 => "run",
        error if error & 1 << 1 != 0 => "write",
        _ => "read",
    };
    if !what.is_empty() {
        let _ = writeln!(
            line,
            "segmentation fault: can't {what} {address:#x}, at {at:#x}"
        );
    }
    line.print();
    // This is a guess, because programs may use `rbp` for something else. A wrong one is
    // another fault, which ends the thread right here, as this one would have.
    let mut frame = frame;
    for number in 0..MOST_CALLERS {
        if frame < FRAME_SIZE as usize || !frame.is_multiple_of(align_of::<usize>()) {
            break;
        }
        // SAFETY: only reads, and see above for what happens if nothing is there.
        let [next, caller] = unsafe { (frame as *const [usize; 2]).read() };
        let start = if number == 0 { "called from:" } else { "" };
        let _ = write!(line, "{start} {caller:#x}");
        if next <= frame {
            break;
        }
        frame = next;
    }
    if line.length > 0 {
        let _ = writeln!(line);
        line.print();
    }
}

/// Text for standard error. A program that dies may have a broken heap, so it's here.
struct Line {
    text: [u8; 512],
    length: usize,
}

impl Line {
    fn new() -> Self {
        Self {
            text: [0; 512],
            length: 0,
        }
    }

    fn print(&mut self) {
        // SAFETY: the bytes are there.
        unsafe { descriptors::write(2, self.text.as_ptr(), self.length) };
        self.length = 0;
    }
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let left = &mut self.text[self.length..];
        let count = text.len().min(left.len());
        left[..count].copy_from_slice(&text.as_bytes()[..count]);
        self.length += count;
        Ok(())
    }
}

/// Returns whether the thread can go on.
fn fill(address: usize, error: u64) -> bool {
    // The thread may have the lock already. That's fine, since whatever it does with it
    // here has nothing to do with this memory.
    let _lock = hold();
    match with(|lazy| lazy.fault(address, error)) {
        Ok(done) => done,
        Err(_) => {
            output(b"out of memory: a page that it was promised isn't there\n");
            false
        }
    }
}

fn with<R>(f: impl FnOnce(&mut Lazy) -> R) -> R {
    LAZY.with(|lazy| f(lazy.as_mut().expect("nobody has such addresses before")))
}

/// Addresses for the program, which has an account in the pool. `length` must be a
/// multiple of the page size. If it's a `promise`, there must be enough memory now.
pub fn reserve(
    hint: usize,
    length: usize,
    access: u64,
    place: Place,
    promise: bool,
) -> Result<usize, i32> {
    /// Asking the pool takes longer than all the rest.
    const WORTH_ASKING: usize = 1 << 20;
    with(|lazy| {
        if promise && length >= WORTH_ASKING && lazy.available().map_err(|_| ENOMEM)? < length {
            return Err(ENOMEM);
        }
        lazy.reserve(hint, length, access, place)
    })
}

/// See `minux/jit.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_jit_reserve(size: usize) -> *mut u8 {
    let _lock = hold();
    let start = LAZY.with(|lazy| {
        let lazy = lazy.as_mut().ok_or(ENOSYS)?;
        let size = size.checked_next_multiple_of(PAGE).ok_or(ENOMEM)?;
        if size == 0 {
            return Err(EINVAL);
        }
        lazy.add_view().map_err(|why| match why {
            Error::UnknownSyscall => ENOSYS,
            _ => ENOMEM,
        })?;
        let start = lazy.find_gap(size, &(CODE..END)).ok_or(ENOMEM)?;
        lazy.reserve(start, size, access::NONE, Place::Free)
    });
    match start {
        Ok(start) => start as *mut u8,
        Err(why) => {
            set_errno(why);
            null_mut()
        }
    }
}

/// See `minux/jit.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_jit_write(may_write: i32) {
    let may_write = may_write != 0;
    let writes_code = &threads::current().writes_code;
    if writes_code.get() != may_write {
        // SAFETY: only what is in `CODE` changes, as the program wants.
        let done = unsafe { syscall(abi::SET_VIEW, [may_write.into(), 0, 0, 0, 0, 0]) };
        if done.is_ok() {
            writes_code.set(may_write);
        }
    }
}

/// Whether memory is for code that the program writes itself. Then it can be writable and
/// executable, since no thread can do both.
pub fn is_for_code(start: usize, length: usize) -> bool {
    start >= CODE && start.checked_add(length).is_some_and(|end| end <= END)
}

/// Calls `f` with a range of whole pages that starts here.
fn with_range(
    start: usize,
    length: usize,
    f: impl FnOnce(&mut Lazy, Range<usize>) -> Result<(), i32>,
) -> Result<(), i32> {
    let end = start.checked_add(length).filter(|end| *end <= END);
    let range = start..end.ok_or(EINVAL)?.next_multiple_of(PAGE);
    if !start.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    with(|lazy| f(lazy, range))
}

/// The opposite of [`reserve`], also for parts of it.
pub fn release(start: usize, length: usize) -> Result<(), i32> {
    with_range(start, length, |lazy, range| {
        lazy.release(&range).map_err(|_| ENOMEM)
    })
}

/// Changes what the program may do there.
pub fn change(start: usize, length: usize, access: u64) -> Result<(), i32> {
    with_range(start, length, |lazy, range| lazy.change(&range, access))
}

/// The same for what the program was loaded with, so its code and its variables. Like all
/// memory that isn't from here, it stays as it is without an account in the pool.
pub fn change_own(start: usize, length: usize, access: u64) -> Result<(), i32> {
    if !start.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    let Some(space) = LAZY.with(|lazy| lazy.as_ref().map(|lazy| lazy.tables.space)) else {
        return if access == access::EXECUTE {
            Err(EACCES)
        } else {
            Ok(())
        };
    };
    let pages = length.div_ceil(PAGE);
    for done in (0..pages).step_by(abi::MOST_PAGES as usize) {
        let count = (pages - done).min(abi::MOST_PAGES as usize) as u64;
        let part = (start + done * PAGE) as u64;
        // SAFETY: the program wants this for its own memory.
        let result = unsafe { protect(space, part, count, access) };
        result.map_err(|_| EACCES)?;
    }
    Ok(())
}

/// Forgets what is in the memory, but it stays the program's.
pub fn empty(start: usize, length: usize) -> Result<(), i32> {
    with_range(start, length, |lazy, range| {
        lazy.empty(&range).map_err(|_| ENOMEM)
    })
}
