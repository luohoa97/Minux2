//! Memory that several can have mapped, by number: `memfd_create` and `shm_open`.

use crate::{
    Local,
    compositor::{self, Pages},
    connections::Area,
    descriptors::{O_ACCESS, O_CREAT, O_EXCL, O_TRUNC, Open, What, add, add_new, fail, get},
    files::Failure,
    heap::{release_pages, zeroed_pages},
    lock::hold,
};
use alloc::{ffi::CString, rc::Rc, vec::Vec};
use core::{
    cell::Cell,
    ffi::{CStr, c_char},
    ptr::{self, null_mut},
};

const PAGE: usize = 4096;

pub struct Memory {
    start: Cell<*mut u8>,
    /// How much there is. More than its size, so that it can grow without moving.
    room: Cell<usize>,
    size: Cell<usize>,
    /// What can't be done any more, as `F_SEAL_` bits.
    seals: Cell<i32>,
    source: Source,
}

/// Where memory comes from, and with that who else can use it.
enum Source {
    /// Only this program.
    Heap,
    /// A program that connected to this one. Only that can change its size.
    Program(Rc<Area>),
    /// The compositor can use it too.
    Compositor(Rc<Pages>),
}

impl Source {
    fn allocate(&self, length: usize) -> Option<*mut u8> {
        match self {
            Self::Heap => zeroed_pages(length),
            Self::Program(_) => None,
            Self::Compositor(pages) => pages.allocate(length),
        }
    }
}

// `F_SEAL_`.
const SEAL: i32 = 1;
const SHRINK: i32 = 2;
const GROW: i32 = 4;
const WRITE: i32 = 8;

/// Where memory is mapped, and which. All of its mappings are the same addresses.
static MAPPINGS: Local<Vec<(usize, Rc<Memory>)>> = Local::new(Vec::new());

impl Memory {
    const fn new(source: Source) -> Self {
        Self {
            start: Cell::new(null_mut()),
            room: Cell::new(0),
            size: Cell::new(0),
            seals: Cell::new(0),
            source,
        }
    }

    /// Memory that is part of what another program shares.
    pub fn of_program(start: *mut u8, size: usize, area: Rc<Area>) -> Self {
        Self {
            start: Cell::new(start),
            room: Cell::new(size),
            size: Cell::new(size),
            seals: Cell::new(0),
            source: Source::Program(area),
        }
    }

    /// Memory that the compositor has, too.
    pub fn shared(start: *mut u8, size: usize, pages: Rc<Pages>) -> Self {
        Self {
            start: Cell::new(start),
            room: Cell::new(size.next_multiple_of(PAGE)),
            size: Cell::new(size),
            seals: Cell::new(0),
            source: Source::Compositor(pages),
        }
    }

    /// Where it is, if it's part of these.
    pub fn start_in(&self, pages: &Rc<Pages>) -> Option<*mut u8> {
        match &self.source {
            Source::Compositor(own) if Rc::ptr_eq(own, pages) && self.size() > 0 => {
                Some(self.start.get())
            }
            _ => None,
        }
    }

    pub fn start(&self) -> *mut u8 {
        self.start.get()
    }

    pub fn size(&self) -> usize {
        self.size.get()
    }

    pub fn resize(&self, size: usize) -> Result<(), Failure> {
        if matches!(self.source, Source::Program(_)) {
            return Err(Failure::BadArgument);
        }
        let old = self.size.get();
        let seal = if size > old { GROW } else { SHRINK };
        if size != old && self.seals.get() & seal != 0 {
            return Err(Failure::NotAllowed);
        }
        let room = self.room.get();
        if let Source::Compositor(pages) = &self.source
            && old > 0
            && size > room
            && pages.extend(self.start.get(), room, size)
        {
            // It stays where it is, so the compositor sees the same.
            self.room.set(size.next_multiple_of(PAGE));
        }
        if size > self.room.get() {
            let start = self.start.get();
            if MAPPINGS.with(|all| all.iter().any(|(at, _)| *at == start as usize)) {
                // It can't move while someone uses it. Linux can do this. Here, making
                // it large enough first is what works.
                return Err(Failure::NoMemory);
            }
            // More than it needs lets it grow in place. The compositor only has room for
            // the size that pictures really have.
            let room = match (&self.source, old) {
                (Source::Compositor(_), 0) => size.checked_next_multiple_of(PAGE),
                _ => size.checked_next_power_of_two(),
            };
            let room = room.ok_or(Failure::NoMemory)?.max(PAGE);
            let new = self.source.allocate(room).ok_or(Failure::NoMemory)?;
            if old > 0 {
                // SAFETY: both have that much, and the new one is separate.
                unsafe { ptr::copy_nonoverlapping(start, new, old) };
            }
            self.release();
            self.start.set(new);
            self.room.set(room);
        } else if size < old {
            // SAFETY: it's inside. What comes back later must be zeros.
            unsafe { self.start.get().add(size).write_bytes(0, old - size) };
        }
        self.size.set(size);
        Ok(())
    }

    /// Notices that a program made its memory larger. libwayland maps it again when the
    /// program says so.
    fn follow(&self, size: usize) {
        if let Source::Program(area) = &self.source
            && size > self.size.get()
            && area.has(self.start.get(), size)
        {
            self.size.set(size);
        }
    }

    pub fn seals(&self) -> i32 {
        self.seals.get()
    }

    pub fn add_seals(&self, seals: i32) -> Result<(), Failure> {
        if self.seals.get() & SEAL != 0 {
            return Err(Failure::NotAllowed);
        }
        self.seals.update(|old| old | seals);
        Ok(())
    }

    fn release(&self) {
        let (start, room) = (self.start.get(), self.room.get());
        match &self.source {
            _ if room == 0 => {}
            Source::Heap => release_pages(start, room),
            Source::Program(_) => {}
            Source::Compositor(pages) => pages.give_back(start, room),
        }
    }

    pub fn read(&self, from: usize, to: &mut [u8]) -> usize {
        let count = to.len().min(self.size.get().saturating_sub(from));
        if count > 0 {
            // SAFETY: that much is there. C code can have it mapped, and may even
            // read into itself.
            unsafe { ptr::copy(self.start.get().add(from), to.as_mut_ptr(), count) };
        }
        count
    }

    /// Copies all of it to memory that another program can write to.
    pub fn copy_to(&self, to: *mut u8) {
        // SAFETY: the caller has that much room there, and it isn't part of this.
        unsafe { ptr::copy_nonoverlapping(self.start.get(), to, self.size.get()) };
    }

    pub fn write(&self, at: usize, from: &[u8]) -> Result<usize, Failure> {
        if self.seals.get() & WRITE != 0 {
            return Err(Failure::NotAllowed);
        }
        let end = at.checked_add(from.len()).ok_or(Failure::NoMemory)?;
        if end > self.size.get() {
            self.resize(end)?;
        }
        // SAFETY: there is room now, and as above.
        unsafe { ptr::copy(from.as_ptr(), self.start.get().add(at), from.len()) };
        Ok(from.len())
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        self.release();
    }
}

/// Maps what a number stands for, unless that isn't shared memory.
pub fn map(number: i32, offset: i64, length: usize) -> Result<Option<*mut u8>, Failure> {
    let open = get(number)?;
    let memory = match &open.what {
        What::Memory(memory) => memory,
        What::Card(card) => return card.map(offset as u64, length).map(Some),
        _ => return Ok(None),
    };
    memory.follow(length);
    // On Linux, using what is behind the end is what fails.
    if offset != 0 || length > memory.size() {
        return Err(Failure::BadArgument);
    }
    let start = memory.start.get();
    MAPPINGS.with(|all| all.push((start as usize, memory.clone())));
    Ok(Some(start))
}

/// Returns whether something of this was mapped there. It goes when nobody else has
/// it any more.
pub fn unmap(start: usize) -> bool {
    let old = MAPPINGS.with(|all| {
        let i = all.iter().position(|(at, _)| *at == start)?;
        Some(all.swap_remove(i))
    });
    old.is_some()
}

/// Memory that never goes to the compositor. Programs with a lot of shared memory of
/// their own would fill what there is room for, and the compositor could see it.
const MFD_MINUX_OWN: u32 = 1 << 30;

/// The name is only for people who debug.
#[unsafe(no_mangle)]
extern "C" fn memfd_create(_name: *const c_char, flags: u32) -> i32 {
    let _lock = hold();
    let source = match compositor::pages() {
        Some(pages) if flags & MFD_MINUX_OWN == 0 => Source::Compositor(pages),
        _ => Source::Heap,
    };
    add_new(What::Memory(Rc::new(Memory::new(source))), 0)
}

/// What `shm_open` made, until `shm_unlink`. Only this program sees the names.
static NAMED: Local<Vec<(CString, Rc<Memory>)>> = Local::new(Vec::new());

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn shm_open(name: *const c_char, flags: i32, _mode: u32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    let found = NAMED.with(|all| {
        let (_, memory) = all.iter().find(|(other, _)| **other == *name)?;
        Some(memory.clone())
    });
    let memory = match found {
        Some(_) if flags & (O_CREAT | O_EXCL) == O_CREAT | O_EXCL => {
            return fail(Failure::Exists);
        }
        Some(memory) => memory,
        None if flags & O_CREAT == 0 => return fail(Failure::NotFound),
        None => {
            let source = compositor::pages().map_or(Source::Heap, Source::Compositor);
            let memory = Rc::new(Memory::new(source));
            NAMED.with(|all| all.push((name.into(), memory.clone())));
            memory
        }
    };
    let writes = flags & O_ACCESS != 0;
    if writes
        && flags & O_TRUNC != 0
        && let Err(why) = memory.resize(0)
    {
        return fail(why);
    }
    add(Rc::new(Open::new(What::Memory(memory), true, writes))).unwrap_or_else(fail)
}

/// Whoever has the memory open keeps it.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn shm_unlink(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    let old = NAMED.with(|all| {
        let i = all.iter().position(|(other, _)| **other == *name)?;
        Some(all.swap_remove(i))
    });
    old.map_or_else(|| fail(Failure::NotFound), |_| 0)
}

/// The same, but nobody else ever sees it.
pub fn private_memory() -> i32 {
    add_new(What::Memory(Rc::new(Memory::new(Source::Heap))), 0)
}

/// Shared memory is the same everywhere at once.
#[unsafe(no_mangle)]
extern "C" fn msync(_start: *mut u8, _length: usize, _flags: i32) -> i32 {
    let _lock = hold();
    0
}
