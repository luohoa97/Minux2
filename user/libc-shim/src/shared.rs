//! Memory that several can have mapped, by number: `memfd_create`.

use crate::{
    Local,
    connections::Area,
    descriptors::{What, add_new, get},
    files::Failure,
    heap::{release_pages, zeroed_pages},
    lock::hold,
};
use alloc::{rc::Rc, vec::Vec};
use core::{
    cell::Cell,
    ffi::c_char,
    ptr::{self, null_mut},
};

pub struct Memory {
    start: Cell<*mut u8>,
    /// How much there is. More than its size, so that it can grow without moving.
    room: Cell<usize>,
    size: Cell<usize>,
    /// What can't be done any more, as `F_SEAL_` bits.
    seals: Cell<i32>,
    /// If another program shares it, what keeps it there.
    area: Option<Rc<Area>>,
}

// `F_SEAL_`.
const SEAL: i32 = 1;
const SHRINK: i32 = 2;
const GROW: i32 = 4;
const WRITE: i32 = 8;

/// Where memory is mapped, and which. All of its mappings are the same addresses.
static MAPPINGS: Local<Vec<(usize, Rc<Memory>)>> = Local::new(Vec::new());

impl Memory {
    const fn new() -> Self {
        Self {
            start: Cell::new(null_mut()),
            room: Cell::new(0),
            size: Cell::new(0),
            seals: Cell::new(0),
            area: None,
        }
    }

    /// Memory that is part of what another program shares.
    pub fn of_program(start: *mut u8, size: usize, area: Rc<Area>) -> Self {
        Self {
            start: Cell::new(start),
            room: Cell::new(size),
            size: Cell::new(size),
            seals: Cell::new(0),
            area: Some(area),
        }
    }

    pub fn size(&self) -> usize {
        self.size.get()
    }

    pub fn resize(&self, size: usize) -> Result<(), Failure> {
        if self.area.is_some() {
            return Err(Failure::BadArgument);
        }
        let old = self.size.get();
        let seal = if size > old { GROW } else { SHRINK };
        if size != old && self.seals.get() & seal != 0 {
            return Err(Failure::NotAllowed);
        }
        if size > self.room.get() {
            let start = self.start.get();
            if MAPPINGS.with(|all| all.iter().any(|(at, _)| *at == start as usize)) {
                // It can't move while someone uses it. Linux can do this. Here, making
                // it large enough first is what works.
                return Err(Failure::NoMemory);
            }
            let room = size.checked_next_power_of_two().ok_or(Failure::NoMemory)?;
            let room = room.max(4096);
            let new = zeroed_pages(room).ok_or(Failure::NoMemory)?;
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
        if self.room.get() > 0 && self.area.is_none() {
            release_pages(self.start.get(), self.room.get());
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
    let What::Memory(memory) = &open.what else {
        return Ok(None);
    };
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

/// The name is only for people who debug.
#[unsafe(no_mangle)]
pub extern "C" fn memfd_create(_name: *const c_char, _flags: u32) -> i32 {
    let _lock = hold();
    add_new(What::Memory(Rc::new(Memory::new())), 0)
}

/// Shared memory is the same everywhere at once.
#[unsafe(no_mangle)]
extern "C" fn msync(_start: *mut u8, _length: usize, _flags: i32) -> i32 {
    let _lock = hold();
    0
}
