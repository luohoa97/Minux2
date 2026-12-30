//! Kernel objects, made from untyped memory. [`kcore::object`] decides which
//! frames they get and who may name them. This applies it to real memory.

use crate::{
    ipc,
    memory::{Memory, Occupied},
    paging::{self, DirectMap, KernelSpace, Tables},
    smp,
    thread::{self, Program},
};
use abi::Error;
use kcore::{
    capability::{Capability, CopyError, LookupError, Object, Rights, Span, Table, TableFull},
    frame::{FRAME_SIZE, Frame},
    object::{Kind, ObjectId, Objects, ResetError, RetypeError, TABLE_FRAMES},
    paging::{Access, Foreign, MapError, is_user_address, is_user_page},
    space::Mappable,
};

pub type Capabilities = Table<{ abi::HANDLES }>;

const _: () = assert!(size_of::<Capabilities>() <= TABLE_FRAMES as usize * FRAME_SIZE as usize);

/// Where the pixels of the screen are.
#[derive(Clone, Copy)]
pub struct Screen {
    /// Physical, and the start of a frame.
    pub address: u64,
    pub width: u64,
    pub height: u64,
    /// Bytes from one row of pixels to the next.
    pub row: u64,
    /// Bytes of memory for pixels, from `address` on. There can be room for more
    /// than what fits on the screen.
    pub size: u64,
}

impl Screen {
    pub fn pages(&self) -> u64 {
        self.size.div_ceil(FRAME_SIZE)
    }
}

/// How many pages [`Kernel::unmap`] takes away before it tells the other CPUs. This is on the
/// kernel's stack.
const UNMAP_AT_ONCE: usize = 64;

/// The addresses of some pages that a program names, if programs can have all of them.
fn pages(start: u64, count: u64) -> Result<impl Iterator<Item = u64>, Error> {
    if count == 0 || count > abi::MOST_PAGES {
        return Err(Error::BadArgument);
    }
    let last = start.checked_add((count - 1) * FRAME_SIZE);
    let last = last.ok_or(Error::BadArgument)?;
    if !is_user_page(start) || !is_user_page(last) {
        return Err(Error::BadArgument);
    }
    Ok((start..=last).step_by(FRAME_SIZE as usize))
}

/// The files loaded with the kernel, as names and contents. Each contents start on
/// a page of their own.
pub type Files = [Option<([u8; abi::FILE_NAME], &'static [u8])>; 48];

/// Everything the kernel needs to manage memory after boot.
pub struct Kernel {
    pub objects: Objects<'static>,
    /// Kernel threads use this address space, and every other has the same
    /// kernel half.
    space: KernelSpace,
    memory: DirectMap,
    screen: Option<Screen>,
    files: Files,
    occupied: Occupied,
    firmware: Occupied,
    /// Where the firmware's tables start.
    tables: Option<u64>,
    views: [Option<View>; MOST_VIEWS],
}

/// How many programs can have a second view of their memory.
const MOST_VIEWS: usize = 32;

/// See [`abi::SECOND_VIEW`]. It has a page only if the program's normal address space has the
/// same one, and gets it from there once a thread with this view needs it.
#[derive(Clone, Copy)]
struct View {
    /// The program's normal address space.
    of: ObjectId,
    space: ObjectId,
    /// What its page tables are made of, and nothing else.
    memory: [Option<ObjectId>; abi::VIEW_REGIONS],
    /// Where code can be written.
    start: u64,
    end: u64,
}

static mut KERNEL: Option<Kernel> = None;

/// Runs `f` on the kernel's state. `f` must not switch threads or call this.
pub fn with<T>(f: impl FnOnce(&mut Kernel) -> T) -> T {
    smp::assert_locked();
    let kernel = &raw mut KERNEL;
    // SAFETY: with the lock, nothing else is using this.
    f(unsafe { (*kernel).as_mut() }.expect("programs only run after `take_over`"))
}

/// Ends the boot allocator, and turns all free memory into regions of untyped
/// memory. Calls `region` with each.
pub fn take_over(
    memory: Memory,
    screen: Option<Screen>,
    files: Files,
    mut region: impl FnMut(ObjectId, usize),
) {
    /// Smaller pieces aren't worth a handle. They stay unused.
    const WORTH_IT: usize = 64;
    let occupied = memory.occupied;
    let firmware = memory.firmware;
    let mut objects = Objects::new(memory.records);
    memory.frames.finish(|frames| {
        let size = frames.len();
        if size >= WORTH_IT {
            let id = objects.add_region(frames);
            region(id.expect("free frames were reserved"), size);
        }
    });
    smp::assert_locked();
    let kernel = Kernel {
        objects,
        space: memory.space,
        memory: memory.direct_map,
        screen,
        files,
        occupied,
        firmware,
        tables: crate::limine::firmware_tables(),
        views: [None; MOST_VIEWS],
    };
    // SAFETY: as in `with`.
    unsafe { (&raw mut KERNEL).write(Some(kernel)) };
}

pub fn lookup_error(error: LookupError) -> Error {
    match error {
        LookupError::NoCapability => Error::BadHandle,
        LookupError::MissingRight => Error::MissingRight,
    }
}

pub fn map_error(error: MapError) -> Error {
    match error {
        MapError::BadAddress => Error::BadArgument,
        MapError::AlreadyMapped => Error::AlreadyMapped,
        MapError::NoTable => Error::NoPageTable,
        MapError::OutOfFrames => Error::OutOfMemory,
    }
}

impl Kernel {
    /// Makes an object and gets its frames ready.
    pub fn retype(&mut self, region: ObjectId, kind: Kind, size: u32) -> Result<ObjectId, Error> {
        let slot = match kind {
            Kind::Thread => Some(thread::free_slot().ok_or(Error::TooManyThreads)?),
            _ => None,
        };
        let id = self
            .objects
            .retype(region, kind, size)
            .map_err(|error| match error {
                RetypeError::OutOfMemory => Error::OutOfMemory,
                RetypeError::BadSize => Error::BadArgument,
            })?;
        // Zeros, so that no program sees what was there before, and so that
        // page tables start out empty.
        let frames = kind.frames();
        let start = self.memory.pointer::<u8>(id.frame());
        // SAFETY: the frames were unused, and the direct map covers them.
        unsafe { start.write_bytes(0, frames as usize * FRAME_SIZE as usize) };
        match kind {
            // SAFETY: the frame is new and all zeros.
            Kind::Space => unsafe { self.space.prepare_user(id.frame()) },
            // SAFETY: the frames are new, and large and aligned enough.
            Kind::Capabilities => unsafe {
                // A copy of that, because a table is large for a kernel stack.
                static EMPTY: Capabilities = Table::new();
                start
                    .cast::<Capabilities>()
                    .copy_from_nonoverlapping(&EMPTY, 1);
            },
            _ => {}
        }
        if let Some(slot) = slot {
            thread::create(&mut self.space, slot, id);
        }
        Ok(id)
    }

    /// Destroys everything made from a region.
    pub fn reset(&mut self, region: ObjectId) -> Result<(), Error> {
        let contents = self.objects.contents(region);
        let current = thread::object(thread::current());
        if current.is_some_and(|id| contents.contains(&id.frame().index())) {
            return Err(Error::InUse);
        }
        // Threads first, since they use address spaces and tables. Then address
        // spaces, since they use frames and page tables.
        self.destroy_each(region, Kind::Thread, |kernel, id| {
            if let Some(program) = thread::destroy(&mut kernel.space, &mut kernel.objects, id) {
                kernel.objects.release(program.space);
                kernel.objects.release(program.capabilities);
            }
        });
        self.destroy_each(region, Kind::Space, |kernel, id| {
            kernel.forget_view(id);
            // Only a CPU that runs one of its threads has it active. If there are none
            // left, this empties it.
            kernel.objects.clear_space(kernel.tables(), id);
        });
        for kind in [Kind::Endpoint, Kind::Notification] {
            self.destroy_each(region, kind, |kernel, id| {
                ipc::object_destroyed(&mut kernel.objects, id);
            });
        }
        self.objects.reset(region).map_err(|error| match error {
            ResetError::InUse | ResetError::WornOut => Error::InUse,
        })
    }

    fn destroy_each(&mut self, region: ObjectId, kind: Kind, f: impl Fn(&mut Self, ObjectId)) {
        for frame in self.objects.contents(region) {
            if let Some((id, k)) = self.objects.at(Frame::number(frame))
                && k == kind
            {
                f(self, id);
            }
        }
    }

    /// The page tables of programs, for `objects` to work on.
    fn tables(&self) -> Tables {
        // SAFETY: `retype` made the frames of address spaces and page tables ready, and
        // after that only `objects` changes them.
        unsafe { Tables::new(self.memory) }
    }

    /// Maps a frame for programs, which keeps the frame from being destroyed.
    pub fn map(&mut self, space: ObjectId, page: u64, what: Mappable) -> Result<(), MapError> {
        self.objects.map(self.tables(), space, page, what)
    }

    /// Maps some of the frames in a region, only to read or execute.
    pub fn map_region(
        &mut self,
        space: ObjectId,
        region: ObjectId,
        start: u64,
        first: u64,
        count: u64,
        access: Access,
    ) -> Result<(), Error> {
        let first = u32::try_from(first).map_err(|_| Error::BadArgument)? as usize;
        let what = |objects: &Objects, i| {
            let what = objects.mappable_in(region, first + i, access);
            what.ok_or(Error::BadArgument)
        };
        for (i, page) in pages(start, count)?.enumerate() {
            what(&self.objects, i)?;
            let space = self.objects.space(self.tables(), space);
            space.is_free(page).map_err(map_error)?;
        }
        for (i, page) in pages(start, count)?.enumerate() {
            // This works, since it was just checked.
            let what = what(&self.objects, i)?;
            self.map(space, page, what).map_err(map_error)?;
        }
        Ok(())
    }

    /// Unmaps some pages, up to the first that isn't mapped.
    pub fn unmap(&mut self, id: ObjectId, start: u64, count: u64) -> Result<(), Error> {
        let mut result = Ok(());
        let mut unmapped = [const { None }; UNMAP_AT_ONCE];
        let mut pages = pages(start, count)?.peekable();
        while result.is_ok() && pages.peek().is_some() {
            for (old, page) in unmapped.iter_mut().zip(&mut pages) {
                *old = self.objects.unmap(self.tables(), id, page);
                if old.is_none() {
                    result = Err(Error::BadArgument);
                    break;
                }
                self.unmap_in_view(id, page);
                paging::forget_page(page);
            }
            // Before anything else can get the frames.
            thread::flush_space(id);
            for old in unmapped.iter_mut().filter_map(Option::take) {
                self.objects.let_go(old);
            }
        }
        result
    }

    /// Changes what a program may do with some of its pages.
    pub fn protect(
        &mut self,
        id: ObjectId,
        start: u64,
        count: u64,
        access: Access,
    ) -> Result<(), Error> {
        let space = self.objects.space(self.tables(), id);
        for page in pages(start, count)? {
            if space.allows(page, access) == Some(false) {
                return Err(Error::MissingRight);
            }
        }
        for page in pages(start, count)? {
            // Pages that aren't mapped don't matter, and all others were just checked.
            self.objects.protect(self.tables(), id, page, access);
            self.unmap_in_view(id, page);
        }
        self.flush(id);
        Ok(())
    }

    /// Moves some of a program's pages.
    pub fn move_pages(
        &mut self,
        id: ObjectId,
        from: u64,
        to: u64,
        count: u64,
        access: Access,
    ) -> Result<(), Error> {
        let space = self.objects.space(self.tables(), id);
        for (from, to) in pages(from, count)?.zip(pages(to, count)?) {
            match space.allows(from, access) {
                None => return Err(Error::BadArgument),
                Some(false) => return Err(Error::MissingRight),
                Some(true) => space.is_free(to).map_err(map_error)?,
            }
        }
        for (from, to) in pages(from, count)?.zip(pages(to, count)?) {
            // This works, since it was just checked, and the two ranges don't overlap: all
            // of one is mapped and nothing of the other.
            self.objects.move_page(self.tables(), id, from, to, access);
            self.unmap_in_view(id, from);
        }
        self.flush(id);
        Ok(())
    }

    /// Makes all CPUs forget what they know about a program's pages.
    fn flush(&self, space: ObjectId) {
        smp::flush();
        thread::flush_space(space);
    }

    /// Gives a program a second view of its memory. See [`abi::SECOND_VIEW`].
    pub fn add_view(
        &mut self,
        of: ObjectId,
        space: ObjectId,
        memory: ObjectId,
        start: u64,
        end: u64,
    ) -> Result<(), Error> {
        if !is_user_page(start) || !is_user_page(end) || start >= end || of == space {
            return Err(Error::BadArgument);
        }
        let mut views = self.views.iter().flatten();
        if self.objects.is_used(space) || views.any(|view| view.of == of || view.of == space) {
            return Err(Error::InUse);
        }
        let place = self.views.iter_mut().find(|view| view.is_none());
        let view = View {
            of,
            space,
            memory: [None; abi::VIEW_REGIONS],
            start,
            end,
        };
        *place.ok_or(Error::OutOfMemory)? = Some(view);
        self.objects.retain(space);
        // Someone could have mapped something there before.
        self.empty_view(view)?;
        self.add_to_view(of, memory)
    }

    /// Gives the second view of an address space more memory for page tables.
    pub fn add_to_view(&mut self, of: ObjectId, memory: ObjectId) -> Result<(), Error> {
        if !self.objects.contents(memory).is_empty() {
            return Err(Error::InUse);
        }
        let mut views = self.views.iter_mut().flatten();
        let view = views.find(|view| view.of == of);
        let mut places = view.ok_or(Error::BadArgument)?.memory.iter_mut();
        let place = places.find(|place| place.is_none());
        *place.ok_or(Error::InUse)? = Some(memory);
        self.objects.retain(memory);
        Ok(())
    }

    /// The second view of a program's address space.
    pub fn view_of(&self, space: ObjectId) -> Option<ObjectId> {
        self.view(space).map(|view| view.space)
    }

    fn view(&self, of: ObjectId) -> Option<View> {
        self.views.iter().flatten().find(|v| v.of == of).copied()
    }

    /// Gives the second view a page that the normal one has. Returns false if it doesn't
    /// lack that one, so the page fault has another reason.
    pub fn fill_view(&mut self, of: ObjectId, address: u64, was_missing: bool) -> bool {
        let Some(view) = self.view(of) else {
            return false;
        };
        let page = address / FRAME_SIZE * FRAME_SIZE;
        let filled = self.objects.space(self.tables(), view.space);
        if was_missing && filled.access(page).is_some() {
            // Another thread with this view needed it at the same time, and was first.
            return true;
        }
        let space = self.objects.space(self.tables(), of);
        let (Some(access), Some(memory)) = (space.access(page), space.user_address(page)) else {
            return false;
        };
        let is_code = access == Access::Execute && (view.start..view.end).contains(&page);
        let may_write = space.allows(page, Access::ReadWrite) == Some(true);
        let access = match is_code && may_write {
            true => Access::ReadWrite,
            false => access,
        };
        let Some((frame, Kind::Frame)) = self.objects.at(Frame::containing(memory)) else {
            return false;
        };
        let mut emptied = false;
        loop {
            match self.map(view.space, page, Mappable::new(frame, access)) {
                Ok(()) => return true,
                Err(MapError::NoTable) => {}
                Err(_) => return false,
            }
            let mut memory = view.memory.iter().flatten();
            let table = memory.find_map(|region| self.retype(*region, Kind::PageTable, 0).ok());
            let added = match table {
                Some(table) => self.map_table(view.space, table, page).is_ok(),
                // It has had many pages by now. It starts again, with those that it needs.
                None if !emptied => {
                    emptied = true;
                    self.empty_view(view).is_ok()
                }
                None => false,
            };
            if !added {
                return false;
            }
        }
    }

    /// Takes everything out of a second view, and gives back what its tables were made of.
    fn empty_view(&mut self, view: View) -> Result<(), Error> {
        self.objects.release(view.space);
        self.objects.clear_space(self.tables(), view.space);
        self.objects.retain(view.space);
        // Before anything else can use the tables. This rarely happens, so all CPUs may as
        // well do it.
        smp::flush();
        smp::flush_others((0..smp::count()).filter(|cpu| *cpu != smp::this_cpu()));
        // Nothing uses the tables now. The program could have made something else of it, too.
        view.memory
            .iter()
            .flatten()
            .try_for_each(|region| self.reset(*region))
    }

    /// The page looks different now, or is gone. The caller must flush what CPUs know about
    /// it, before the frame is free. Until then, it's in use, or [`Objects::unmap`] took it
    /// from the normal view, but nobody let go of it yet.
    fn unmap_in_view(&mut self, of: ObjectId, page: u64) {
        if let Some(view) = self.view(of)
            && let Some(old) = self.objects.unmap(self.tables(), view.space, page)
        {
            self.objects.let_go(old);
        }
    }

    /// Lets go of a program's second view, if none of its threads are left.
    fn forget_view(&mut self, of: ObjectId) {
        if self.objects.is_used(of) {
            return;
        }
        for place in &mut self.views {
            if let Some(view) = place.take_if(|view| view.of == of) {
                self.objects.release(view.space);
                for region in view.memory.into_iter().flatten() {
                    self.objects.release(region);
                }
                // SAFETY: as in `tables`.
                let tables = unsafe { Tables::new(self.memory) };
                self.objects.clear_space(tables, view.space);
            }
        }
    }

    /// The screen that the current program's capability is for.
    pub fn screen(&self, handle: u64, needed: Rights) -> Result<Screen, Error> {
        self.check_device(handle, needed, |object| object == Object::Screen)?;
        self.screen.ok_or(Error::NoDevice)
    }

    /// Maps a page of a screen's pixels for a program.
    pub fn map_screen(
        &mut self,
        space: ObjectId,
        screen: Screen,
        page: u64,
        number: u64,
    ) -> Result<(), Error> {
        if !is_user_page(page) || number >= screen.pages() {
            return Err(Error::BadArgument);
        }
        let frame = Frame::containing(screen.address + number * FRAME_SIZE);
        // The bootloader keeps the screen apart from usable memory, and the kernel never
        // touches it.
        self.map_foreign(space, page, frame, Foreign::Screen)
    }

    /// The file that a capability of the current program is for.
    pub fn file(&self, handle: u64) -> Result<([u8; abi::FILE_NAME], &'static [u8]), Error> {
        let mut number = 0;
        self.check_device(handle, Rights::READ, |object| match object {
            Object::File(n) => {
                number = n;
                true
            }
            _ => false,
        })?;
        let file = self.files.get(usize::from(number)).copied().flatten();
        file.ok_or(Error::NoDevice)
    }

    /// Maps a page of a file for a program.
    pub fn map_file(
        &mut self,
        space: ObjectId,
        file: &'static [u8],
        page: u64,
        number: u64,
    ) -> Result<(), Error> {
        if !is_user_page(page) || number >= (file.len() as u64).div_ceil(FRAME_SIZE) {
            return Err(Error::BadArgument);
        }
        let start = file.as_ptr() as u64 - self.memory.address(0);
        let frame = Frame::containing(start + number * FRAME_SIZE);
        // The bootloader keeps files apart from usable memory, and nobody can write to them.
        self.map_foreign(space, page, frame, Foreign::File)
    }

    /// Maps a page of device registers for a program. `number` is their physical
    /// address in frames.
    pub fn map_registers(
        &mut self,
        space: ObjectId,
        registers: u64,
        page: u64,
        number: u64,
    ) -> Result<(), Error> {
        let number = u32::try_from(number).map_err(|_| Error::BadArgument)?;
        let mut covered = false;
        let both = Rights::READ.union(Rights::WRITE);
        self.check_device(registers, both, |object| match object {
            Object::Registers(span) => {
                covered = span.contains(number);
                true
            }
            _ => false,
        })?;
        if !covered || !is_user_page(page) || self.occupied.contains(number) {
            return Err(Error::BadArgument);
        }
        let frame = Frame::number(number as usize);
        // There is no memory at this address, and nothing that the kernel uses. What the
        // device does is up to whoever handed out the capability.
        self.map_foreign(space, page, frame, Foreign::Registers)
    }

    pub fn firmware_tables(&self, registers: u64) -> Result<u64, Error> {
        let address = self.tables.ok_or(Error::BadArgument)?;
        let number = u32::try_from(address / FRAME_SIZE).map_err(|_| Error::BadArgument)?;
        self.check_device(
            registers,
            Rights::READ,
            |object| matches!(object, Object::Registers(span) if span.contains(number)),
        )?;
        Ok(address)
    }

    pub fn map_firmware(
        &mut self,
        space: ObjectId,
        registers: u64,
        page: u64,
        number: u64,
    ) -> Result<(), Error> {
        let number = u32::try_from(number).map_err(|_| Error::BadArgument)?;
        self.check_device(
            registers,
            Rights::READ,
            |object| matches!(object, Object::Registers(span) if span.contains(number)),
        )?;
        let known = number != u32::MAX && self.firmware.contains(number);
        if !known || !is_user_page(page) {
            return Err(Error::BadArgument);
        }
        let frame = Frame::number(number as usize);
        // The firmware keeps this memory for itself, so the kernel never uses it, and the
        // program can only read it.
        self.map_foreign(space, page, frame, Foreign::File)
    }

    /// Maps memory that no object is made of. The caller makes sure that programs may have
    /// it, and `objects` refuses what objects could be made of.
    fn map_foreign(
        &self,
        space: ObjectId,
        page: u64,
        frame: Frame,
        what: Foreign,
    ) -> Result<(), Error> {
        self.objects
            .map_foreign(self.tables(), space, page, frame, what)
            .map_err(map_error)
    }

    pub fn map_table(
        &mut self,
        space: ObjectId,
        table: ObjectId,
        page: u64,
    ) -> Result<(), MapError> {
        self.objects.map_table(self.tables(), space, table, page)
    }

    /// Starts a thread, which keeps its space and table from being destroyed.
    pub fn start(&mut self, thread: ObjectId, program: Program) -> Result<(), Error> {
        // The CPU would fault in the kernel if it left for an impossible address.
        if !is_user_address(program.entry) || !is_user_address(program.stack) {
            return Err(Error::BadArgument);
        }
        thread::start(thread, program)?;
        self.objects.retain(program.space);
        self.objects.retain(program.capabilities);
        Ok(())
    }

    /// Writes to a frame that no program uses yet.
    pub fn fill(&mut self, frame: ObjectId, offset: usize, data: &[u8]) {
        assert!(self.objects.is_live(frame) && offset + data.len() <= FRAME_SIZE as usize);
        let start = self
            .memory
            .pointer::<u8>(frame.frame())
            .wrapping_add(offset);
        // SAFETY: the range is inside the frame, which only programs use.
        unsafe { start.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
    }

    /// Copies from a program's memory, if the program could read all of it.
    pub fn read(&self, space: ObjectId, address: u64, buffer: &mut [u8]) -> Result<(), Error> {
        let space = self.objects.space(self.tables(), space);
        for (offset, byte) in (0..).zip(buffer) {
            let physical = address
                .checked_add(offset)
                .and_then(|address| space.user_address(address))
                .ok_or(Error::BadAddress)?;
            // SAFETY: user pages are always RAM, which the direct map covers.
            // Another thread of the program may write there meanwhile. Then this
            // gets the old byte or the new one.
            *byte = unsafe { (self.memory.address(physical) as *const u8).read_volatile() };
        }
        Ok(())
    }

    /// Runs `f` on a capability table.
    pub fn with_table<T>(&self, id: ObjectId, f: impl FnOnce(&mut Capabilities) -> T) -> T {
        assert!(self.objects.is_live(id));
        let table = self.memory.pointer::<Capabilities>(id.frame());
        // SAFETY: `retype` put a table there. Nothing else refers to it, since
        // no caller nests this.
        f(unsafe { &mut *table })
    }

    pub fn insert(&self, table: ObjectId, capability: Capability) -> Result<u64, Error> {
        self.with_table(table, |table| table.insert(capability))
            .map_err(|TableFull| Error::TableFull)
    }

    /// Finds an object through the current program's capabilities.
    pub fn find(&self, handle: u64, kind: Kind, needed: Rights) -> Result<ObjectId, Error> {
        self.look_up(|objects, table| objects.find(table, handle, kind, needed))
            .map(|(id, _)| id)
    }

    /// Finds an address space to change or use. Second views only change along with the
    /// normal one, since [`Self::flush`] knows which CPUs use that.
    pub fn find_space(&self, handle: u64) -> Result<ObjectId, Error> {
        let id = self.find(handle, Kind::Space, Rights::WRITE)?;
        match self.views.iter().flatten().any(|view| view.space == id) {
            true => Err(Error::InUse),
            false => Ok(id),
        }
    }

    /// Looks something up in the current program's capabilities.
    pub fn look_up<T>(
        &self,
        f: impl FnOnce(&Objects, &Capabilities) -> Result<T, LookupError>,
    ) -> Result<T, Error> {
        self.with_table(thread::program().capabilities, |table| {
            f(&self.objects, table)
        })
        .map_err(lookup_error)
    }

    pub fn copy(
        &self,
        handle: u64,
        keep: Rights,
        badge: u64,
        destination: u64,
    ) -> Result<u64, Error> {
        let (table, capability) = if destination == abi::OWN_TABLE {
            let capability = self.look_up(|_, table| table.lookup(handle))?;
            (thread::program().capabilities, capability)
        } else {
            let table = self.find(destination, Kind::Capabilities, Rights::WRITE)?;
            (table, self.look_up(|_, table| table.grantable(handle))?)
        };
        let copy = capability.copy(keep, badge).map_err(copy_error)?;
        self.insert(table, copy)
    }

    pub fn narrow(&self, handle: u64, first: u64, last: u64) -> Result<u64, Error> {
        let number = |n| u32::try_from(n).map_err(|_| Error::BadArgument);
        let span = Span::new(number(first)?, number(last)?).ok_or(Error::BadArgument)?;
        let capability = self.look_up(|_, table| table.lookup(handle))?;
        let narrow = capability.narrow(span).map_err(copy_error)?;
        self.insert(thread::program().capabilities, narrow)
    }

    /// Whether the current program's capability covers something that isn't
    /// memory.
    pub fn check_device(
        &self,
        handle: u64,
        needed: Rights,
        covers: impl FnOnce(Object) -> bool,
    ) -> Result<(), Error> {
        let capability = self.look_up(|_, table| table.lookup(handle))?;
        if !covers(capability.object) {
            Err(Error::BadHandle)
        } else if !capability.rights.contains(needed) {
            Err(Error::MissingRight)
        } else {
            Ok(())
        }
    }
}

fn copy_error(error: CopyError) -> Error {
    match error {
        CopyError::HasBadge => Error::HasBadge,
        CopyError::BadSpan => Error::BadArgument,
    }
}
