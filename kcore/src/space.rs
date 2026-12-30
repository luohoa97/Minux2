//! What programs can do to address spaces.
//!
//! An address space only leads to memory that someone put there with a capability to it.
//! Every page and every page table in one counts as a user of its frame, so nothing can be
//! made of that frame again before the page is gone.

use crate::{
    capability::{LookupError, Rights, Table},
    frame::Frame,
    object::{Kind, ObjectId, Objects},
    paging::{Access, AddressSpace, Entries, Foreign, MapError, is_user_page},
};

/// The right to map a frame with a certain access.
#[derive(Clone, Copy, Debug)]
pub struct Mappable {
    frame: ObjectId,
    access: Access,
    /// Whether the program could also have mapped it to write.
    may_write: bool,
}

impl Mappable {
    /// For the kernel, when it loads the first program. What starts as read-only stays
    /// that way.
    pub fn new(frame: ObjectId, access: Access) -> Self {
        Self {
            frame,
            access,
            may_write: access == Access::ReadWrite,
        }
    }
}

/// What a page had that isn't mapped any more. A CPU may still remember the page, so the
/// frame counts as used until [`Objects::let_go`].
#[must_use = "the frame stays in use until `let_go`"]
#[derive(Debug)]
pub struct Unmapped(Option<Frame>);

impl Objects<'_> {
    /// The right to map the frame a handle names, if the capability allows this access.
    pub fn mappable<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
        access: Access,
    ) -> Result<Mappable, LookupError> {
        let both = Rights::READ.union(Rights::WRITE);
        let needed = match access {
            Access::ReadWrite => both,
            Access::None | Access::Read | Access::Execute => Rights::READ,
        };
        let (frame, _) = self.find(table, handle, Kind::Frame, needed)?;
        let may_write = table.lookup(handle)?.rights.contains(both);
        Ok(Mappable {
            frame,
            access,
            may_write,
        })
    }

    /// The right to map a frame that was made from a region or something in it, but never to write to it.
    /// `offset` is how many frames after the start of the region it is. The caller has checked
    /// that the program may read what is in the region.
    pub fn mappable_in(&self, region: ObjectId, offset: usize, access: Access) -> Option<Mappable> {
        if access == Access::ReadWrite {
            return None;
        }
        let frame = self.frame_in(region, offset)?;
        Some(Mappable {
            frame,
            access,
            may_write: false,
        })
    }

    /// A program's address space, to look at.
    pub fn space<M: Entries>(&self, memory: M, id: ObjectId) -> AddressSpace<M> {
        assert!(self.is(id, Kind::Space), "not an address space");
        AddressSpace::new(id.frame(), memory)
    }

    /// Maps a frame for programs, which keeps the frame from being destroyed.
    pub fn map(
        &mut self,
        memory: impl Entries,
        space: ObjectId,
        page: u64,
        what: Mappable,
    ) -> Result<(), MapError> {
        if !is_user_page(page) {
            return Err(MapError::BadAddress);
        }
        assert!(self.is(what.frame, Kind::Frame), "not a frame");
        self.space(memory, space)
            .map(page, what.frame.frame(), what.access, what.may_write)?;
        self.retain(what.frame);
        Ok(())
    }

    /// Maps something for a program that no object is made of. Refuses all memory that
    /// objects can be made of. The caller decides about everything else.
    pub fn map_foreign(
        &self,
        memory: impl Entries,
        space: ObjectId,
        page: u64,
        frame: Frame,
        what: Foreign,
    ) -> Result<(), MapError> {
        // Frames have small numbers, so that their addresses fit into an entry.
        if !is_user_page(page) || u32::try_from(frame.index()).is_err() || self.manages(frame) {
            return Err(MapError::BadAddress);
        }
        self.space(memory, space).map_foreign(page, frame, what)
    }

    /// Gives an address space the next page table that a page needs.
    pub fn map_table(
        &mut self,
        memory: impl Entries,
        space: ObjectId,
        table: ObjectId,
        page: u64,
    ) -> Result<(), MapError> {
        if !is_user_page(page) {
            return Err(MapError::BadAddress);
        }
        assert!(self.is(table, Kind::PageTable), "not a page table");
        // One that is in use has entries, and a second user could change them. One that
        // isn't is all zeros: it's new, or `clear_space` emptied it.
        if self.is_used(table) {
            return Err(MapError::AlreadyMapped);
        }
        self.space(memory, space).add_table(page, table.frame())?;
        self.retain(table);
        Ok(())
    }

    /// Changes what a program may do with a page. Returns whether that is allowed, and
    /// nothing if there is no page. The caller must flush what CPUs know about it.
    pub fn protect(
        &self,
        memory: impl Entries,
        space: ObjectId,
        page: u64,
        access: Access,
    ) -> Option<bool> {
        if !is_user_page(page) {
            return None;
        }
        self.space(memory, space).protect(page, access)
    }

    /// Moves a page to a free place. Returns whether that is allowed, and nothing if there
    /// is no page. The caller must flush what CPUs know about the old one.
    pub fn move_page(
        &self,
        memory: impl Entries,
        space: ObjectId,
        from: u64,
        to: u64,
        access: Access,
    ) -> Option<bool> {
        if !is_user_page(from) || !is_user_page(to) {
            return None;
        }
        self.space(memory, space).move_page(from, to, access)
    }

    /// Unmaps a page. The caller must flush what CPUs know about it, and then
    /// [`Self::let_go`].
    pub fn unmap(&self, memory: impl Entries, space: ObjectId, page: u64) -> Option<Unmapped> {
        if !is_user_page(page) {
            return None;
        }
        let (frame, is_object) = self.space(memory, space).take(page)?;
        Some(Unmapped(is_object.then_some(frame)))
    }

    /// Counts one use less of what an unmapped page had.
    pub fn let_go(&mut self, page: Unmapped) {
        if let Some(frame) = page.0 {
            self.release_frame(frame);
        }
    }

    /// Unmaps everything in an address space, and lets go of it. No CPU may be using it.
    /// Does nothing while threads need it.
    pub fn clear_space(&mut self, memory: impl Entries, id: ObjectId) {
        if !self.is_used(id) {
            let mut space = self.space(memory, id);
            space.clear_user(|_, frame| self.release_frame(frame));
        }
    }

    fn release_frame(&mut self, frame: Frame) {
        let (id, _) = self.at(frame).expect("only objects get mapped");
        self.release(id);
    }
}

/// These proofs are about the whole path from an address to memory. Each starts from any
/// valid state, runs one operation with any arguments, and shows what changed and that the
/// state is still valid.
///
/// Tables have their real size and any contents. A proof can't hold 512 entries for each
/// of them, so [`Machine`] only has those that lead to the addresses in question, and any
/// other one. If the kernel read another entry, the proof would fail.
#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::{
        object::{
            Record,
            proofs::{FRAMES, any_records, any_region},
        },
        paging,
        paging::{
            ADDRESS, ENTRIES, KernelAccess, MAY_WRITE, NO_EXECUTE, NO_OBJECT, PRESENT, USER,
            USER_ENTRIES, WRITABLE, is_user_address, target,
        },
    };

    /// The CPU sets these: a page or table was used, and a page was written to.
    const SET_BY_CPU: u64 = 1 << 5 | 1 << 6;
    /// In an entry above the last level, this makes one page of 2 MiB or 1 GiB.
    const LARGE: u64 = 1 << 7;

    /// The one place where a page table is. In front of `level` other levels, it has the
    /// addresses that start with `prefix`.
    #[derive(Clone, Copy, PartialEq, kani::Arbitrary)]
    struct Position {
        /// The top-level table, or [`KERNEL`].
        space: u8,
        level: u8,
        prefix: u32,
    }

    /// The position of tables for the kernel half, which all address spaces share.
    const KERNEL: u8 = u8::MAX;

    /// What a frame is used for, as far as page tables care.
    #[derive(Clone, Copy, PartialEq)]
    enum Role {
        /// A table that the CPU can come across.
        Table(Position),
        /// A page table that is in no address space.
        UnusedTable,
        /// Memory that some page leads to.
        Mapped,
        /// Nothing that objects are made of.
        Foreign,
        Other,
    }

    /// All records, and where each page table is. The latter isn't in the kernel, and only
    /// says what "valid" means.
    #[derive(Clone, Copy)]
    struct State {
        records: [Record; FRAMES],
        positions: [Position; FRAMES],
        /// What follows from both, to make the proofs faster.
        roles: Option<[Role; FRAMES]>,
    }

    impl State {
        fn any(records: [Record; FRAMES]) -> Self {
            let mut state = Self {
                records,
                positions: kani::any(),
                roles: None,
            };
            let mut roles = [Role::Other; FRAMES];
            for frame in 0..FRAMES {
                roles[frame] = state.role(frame);
            }
            state.roles = Some(roles);
            state
        }

        /// The same tables, after the records changed.
        fn with(&self, records: [Record; FRAMES]) -> Self {
            Self {
                records,
                positions: self.positions,
                roles: None,
            }
        }

        /// There can be anything after the frames that have records, but no objects.
        fn role(&self, frame: usize) -> Role {
            if frame >= FRAMES {
                return Role::Foreign;
            }
            if let Some(roles) = &self.roles {
                return roles[frame];
            }
            let (record, position) = (self.records[frame], self.positions[frame]);
            let used = record.users() > 0;
            match record.kind() {
                Some(Kind::Space) => Role::Table(Position {
                    space: frame as u8,
                    level: 3,
                    prefix: 0,
                }),
                Some(Kind::PageTable) if !used => Role::UnusedTable,
                Some(Kind::PageTable) if position.level < 3 && position.space != KERNEL => {
                    Role::Table(position)
                }
                Some(Kind::Frame) if used => Role::Mapped,
                None if record.is_reserved() => {
                    if position.space == KERNEL && position.level <= 3 {
                        Role::Table(position)
                    } else {
                        Role::Foreign
                    }
                }
                _ => Role::Other,
            }
        }

        fn is(&self, frame: usize, kind: Kind) -> bool {
            frame < FRAMES && self.records[frame].kind() == Some(kind)
        }

        fn is_table(&self, frame: usize) -> bool {
            matches!(self.role(frame), Role::Table(_))
        }

        /// Whether a valid state can have this value in an entry of a table.
        fn allows(&self, place: Place, value: u64) -> bool {
            if value & PRESENT == 0 {
                return true;
            }
            let at = match self.role(place.table()) {
                Role::Table(at) => at,
                // They are empty.
                Role::UnusedTable => return false,
                _ => return true,
            };
            let kernel = is_kernel(at, place);
            if kernel && value & USER != 0 {
                return false;
            }
            let next = self.role(target(value).index());
            if at.level > 0 {
                let below = Position {
                    space: if kernel { KERNEL } else { at.space },
                    level: at.level - 1,
                    prefix: at.prefix << 9 | place.index() as u32,
                };
                let flags = PRESENT | WRITABLE | if kernel { 0 } else { USER };
                value & !ADDRESS & !SET_BY_CPU == flags && next == Role::Table(below)
            } else if kernel {
                true
            } else if value & NO_OBJECT != 0 {
                // That could also be a table of the kernel, as far as this can tell: the
                // kernel must not hand those out.
                let is_foreign = match next {
                    Role::Foreign => true,
                    Role::Table(at) => at.space == KERNEL,
                    _ => false,
                };
                is_foreign && (value & WRITABLE == 0 || value & NO_EXECUTE != 0)
            } else {
                let needed = NO_EXECUTE | MAY_WRITE;
                next == Role::Mapped && (value & WRITABLE == 0 || value & needed == needed)
            }
        }

        /// The object that an entry counts as a user of.
        fn user_of(&self, place: Place, value: u64) -> Option<usize> {
            let Role::Table(at) = self.role(place.table()) else {
                return None;
            };
            (!is_kernel(at, place) && value & PRESENT != 0 && value & NO_OBJECT == 0)
                .then(|| target(value).index())
        }
    }

    /// Whether an entry is about the kernel's half.
    fn is_kernel(at: Position, place: Place) -> bool {
        at.space == KERNEL || at.level == 3 && place.index() >= USER_ENTRIES
    }

    /// Where an entry is.
    #[derive(Clone, Copy, PartialEq)]
    struct Place(u32);

    impl Place {
        /// Where no entry is, because a table was missing on the way.
        const NOWHERE: Self = Self(u32::MAX);

        fn new(table: usize, index: usize) -> Self {
            assert!(table < FRAMES && index < ENTRIES);
            Self((table * ENTRIES + index) as u32)
        }

        fn table(self) -> usize {
            self.0 as usize / ENTRIES
        }

        fn index(self) -> usize {
            self.0 as usize % ENTRIES
        }
    }

    /// Memory with page tables in it. The entries are those that an operation needs, which
    /// is 4 for each address, and any other one.
    struct Machine {
        /// Before the operation.
        state: State,
        entries: [Entry; ENTRIES_READ],
        count: usize,
        written: [Option<Write>; 2],
    }

    const ENTRIES_READ: usize = 13;

    #[derive(Clone, Copy)]
    struct Entry {
        place: Place,
        value: u64,
    }

    #[derive(Clone, Copy)]
    struct Write {
        place: Place,
        old: u64,
        new: u64,
    }

    impl Machine {
        fn new(state: State) -> Self {
            const NOTHING: Entry = Entry {
                place: Place::NOWHERE,
                value: 0,
            };
            Self {
                state,
                entries: [NOTHING; ENTRIES_READ],
                count: 0,
                written: [None; 2],
            }
        }

        /// Fills an entry with any value that a valid state could have there. Call this
        /// before the operation.
        fn add(&mut self, place: Place) -> u64 {
            let value = kani::any();
            if place != Place::NOWHERE {
                kani::assume(self.state.allows(place, value));
                // It could be there already.
                for i in 0..ENTRIES_READ {
                    let entry = self.entries[i];
                    kani::assume(entry.place != place || entry.value == value);
                }
            }
            self.entries[self.count] = Entry { place, value };
            self.count += 1;
            value
        }

        /// Fills the entries that lead to an address.
        fn add_path(&mut self, space: usize, address: u64) {
            let mut place = Place::new(space, paging::index(address, 3));
            for level in [2, 1, 0] {
                let value = self.add(place);
                place = if place != Place::NOWHERE && value & PRESENT != 0 {
                    Place::new(target(value).index(), paging::index(address, level))
                } else {
                    Place::NOWHERE
                };
            }
            self.add(place);
        }

        fn get(&self, place: Place) -> u64 {
            let mut found = None;
            for i in 0..ENTRIES_READ {
                let entry = self.entries[i];
                if entry.place == place {
                    found = Some(entry.value);
                }
            }
            // Tables that aren't in use are all zeros.
            let unused = self.state.role(place.table()) == Role::UnusedTable;
            assert!(found.is_some() || unused, "not on the way to the page");
            found.unwrap_or(0)
        }

        /// How many entries more, or less, use an object now.
        fn new_users(&self, after: &State, object: usize) -> i64 {
            let mut count = 0;
            for i in 0..self.written.len() {
                let Some(write) = self.written[i] else {
                    continue;
                };
                count -= i64::from(self.state.user_of(write.place, write.old) == Some(object));
                count += i64::from(after.user_of(write.place, write.new) == Some(object));
            }
            count
        }

        /// What happens when a program uses an address, as the CPU's manual says. This is
        /// written apart from the code above, on purpose.
        fn reach(&self, space: usize, address: u64) -> Option<Reach> {
            let high = address >> 47;
            if high != 0 && high != 0x1_ffff {
                return None;
            }
            let (mut table, mut write, mut execute) = (space, true, true);
            for level in [3, 2, 1, 0] {
                let index = (address >> (12 + 9 * level) & 511) as usize;
                let entry = self.get(Place::new(table, index));
                if entry & 1 == 0 || entry & 1 << 2 == 0 {
                    return None;
                }
                assert!(level == 0 || entry & LARGE == 0, "a large page");
                write &= entry & 1 << 1 != 0;
                execute &= entry & 1 << 63 == 0;
                table = (entry >> 12 & 0xff_ffff_ffff) as usize;
            }
            Some(Reach {
                frame: table,
                write,
                execute,
            })
        }
    }

    /// Only touches page tables, and never those of another program or a data frame.
    impl Entries for &mut Machine {
        fn read(&self, table: Frame, index: usize) -> u64 {
            let table = table.index();
            assert!(self.state.is_table(table), "not a table");
            self.get(Place::new(table, index))
        }

        fn write(&mut self, table: Frame, index: usize, new: u64) {
            let old = self.read(table, index);
            let place = Place::new(table.index(), index);
            for i in 0..ENTRIES_READ {
                if self.entries[i].place == place {
                    self.entries[i].value = new;
                }
            }
            let free = usize::from(self.written[0].is_some());
            assert!(self.written[free].is_none(), "too many writes");
            self.written[free] = Some(Write { place, old, new });
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Reach {
        frame: usize,
        write: bool,
        execute: bool,
    }

    fn any_state() -> State {
        let state = State::any(kani::any());
        // More than four billion pages would need that many entries.
        let few = |record: &Record| record.users() < u32::MAX;
        kani::assume(state.records.iter().all(few));
        state
    }

    fn any_object(state: &State, kind: Kind) -> ObjectId {
        let mut records = state.records;
        let frame = kani::any_where(|&f: &usize| state.is(f, kind));
        let objects = Objects::new_for_proof(&mut records);
        objects.at(Frame::number(frame)).unwrap().0
    }

    /// Any entry of any table. Call this before the operation, and [`check`] after it.
    fn add_any_entry(machine: &mut Machine) -> (Place, u64) {
        let table = kani::any_where(|&f: &usize| f < FRAMES);
        let index = kani::any_where(|&i: &usize| i < ENTRIES);
        let place = Place::new(table, index);
        let value = machine.add(place);
        (place, value)
    }

    /// Checks that entry, and any object. `waiting` is what was unmapped, but not let go of
    /// yet.
    fn check(
        machine: &Machine,
        (place, before): (Place, u64),
        after: State,
        waiting: Option<Frame>,
    ) {
        let state = &machine.state;
        // The number of an object's users is right, so there are at least two if this
        // entry uses the same one as another that changed.
        if let Some(object) = state.user_of(place, before) {
            for i in 0..machine.written.len() {
                let Some(write) = machine.written[i] else {
                    continue;
                };
                if write.place != place && state.user_of(write.place, write.old) == Some(object) {
                    kani::assume(state.records[object].users() >= 2);
                }
            }
        }
        assert!(after.allows(place, machine.get(place)));

        let object = kani::any_where(|&f: &usize| f < FRAMES);
        let (old, new) = (state.records[object], after.records[object]);
        assert!(old.kind() == new.kind() && old.is_reserved() == new.is_reserved());
        let waiting = i64::from(waiting == Some(Frame::number(object)));
        let change = i64::from(new.users()) - i64::from(old.users());
        assert!(change == machine.new_users(&after, object) + waiting);
    }

    /// Any address in any address space.
    fn any_place(machine: &mut Machine) -> (usize, u64) {
        let space = any_object(&machine.state, Kind::Space).frame().index();
        let address = kani::any();
        machine.add_path(space, address);
        (space, address)
    }

    fn page_of(address: u64) -> u64 {
        address & !0xfff
    }

    /// The main one. Whatever address a program uses, it gets nothing, or a frame made for
    /// programs that counts as used, or something that no object can be made of. It never
    /// gets a page table, a thread, a capability table, unused memory, or anything in the
    /// kernel's half, and can't write to what it may execute.
    #[kani::proof]
    #[kani::unwind(14)]
    fn a_program_only_reaches_its_own_memory() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let (space, address) = any_place(&mut machine);
        let reach = machine.reach(space, address);
        kani::cover!(reach.is_some_and(|r| r.write && r.frame < FRAMES));
        kani::cover!(reach.is_some_and(|r| r.execute));
        if let Some(Reach {
            frame,
            write,
            execute,
        }) = reach
        {
            assert!(is_user_address(address));
            assert!(!(write && execute));
            match state.role(frame) {
                Role::Mapped => assert!(state.is(frame, Kind::Frame)),
                _ => assert!(frame >= FRAMES || state.records[frame].is_reserved()),
            }
        }
    }

    /// Mapping gives a program that frame at that page with that access, and changes
    /// nothing else that any program reaches.
    #[kani::proof]
    #[kani::unwind(14)]
    fn map_changes_one_page() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let what = any_mappable(&state);
        let page: u64 = kani::any();
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        machine.add_path(space.frame().index(), page);
        let mut records = state.records;
        let mut objects = Objects::new_for_proof(&mut records);
        let result = objects.map(&mut machine, space, page, what);
        kani::cover!(result.is_ok());
        let after = machine.reach(other, address);
        if result.is_ok() && other == space.frame().index() && page_of(address) == page {
            assert!(before.is_none());
            assert!(after == expected(what.frame.frame(), what.access));
        } else {
            assert!(after == before);
        }
    }

    #[kani::proof]
    #[kani::unwind(14)]
    fn map_keeps_the_state_valid() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let what = any_mappable(&state);
        let page: u64 = kani::any();
        machine.add_path(space.frame().index(), page);
        let entry = add_any_entry(&mut machine);
        let mut records = state.records;
        let mut objects = Objects::new_for_proof(&mut records);
        let result = objects.map(&mut machine, space, page, what);
        kani::cover!(result.is_ok());
        assert!(result.is_ok() || machine.written[0].is_none());
        check(&machine, entry, state.with(records), None);
    }

    /// Any that [`Objects::mappable`] or [`Mappable::new`] could make.
    fn any_mappable(state: &State) -> Mappable {
        let what = Mappable {
            frame: any_object(state, Kind::Frame),
            access: kani::any(),
            may_write: kani::any(),
        };
        kani::assume(what.may_write || what.access != Access::ReadWrite);
        what
    }

    /// What a program reaches with this access.
    fn expected(frame: Frame, access: Access) -> Option<Reach> {
        (access != Access::None).then_some(Reach {
            frame: frame.index(),
            write: access == Access::ReadWrite,
            execute: access == Access::Execute,
        })
    }

    /// Only a capability to a frame gives the right to map it, and only one to write gives
    /// the right to do that, now or later.
    #[kani::proof]
    #[kani::unwind(14)]
    fn mapping_needs_a_capability() {
        const SLOTS: usize = 4;
        let state = any_state();
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let table = Table::<SLOTS>::any();
        let (handle, access): (u64, Access) = (kani::any(), kani::any());
        let result = objects.mappable(&table, handle, access);
        kani::cover!(result.is_ok());
        if let Ok(what) = result {
            let held = table.get(handle as usize).unwrap();
            assert!(held.object == crate::capability::Object::Memory(what.frame));
            assert!(objects.is(what.frame, Kind::Frame));
            assert!(held.rights.contains(Rights::READ));
            assert!(what.access == access);
            assert!(!what.may_write || held.rights.contains(Rights::WRITE));
            assert!(what.may_write || access != Access::ReadWrite);
        }
    }

    /// Through a region, a program only gets frames that are in there, and never to write.
    #[kani::proof]
    #[kani::unwind(9)]
    fn mapping_from_a_region_stays_in_it() {
        // Other than in [`State::any`], the regions make sense here.
        let mut records = any_records();
        let objects = Objects::new_for_proof(&mut records);
        let region = any_region(&objects);
        let (offset, access) = (kani::any(), kani::any());
        let result = objects.mappable_in(region, offset, access);
        kani::cover!(result.is_some());
        if let Some(what) = result {
            let frame = what.frame.frame().index();
            assert!(objects.contents(region).contains(&frame));
            assert!(objects.is(what.frame, Kind::Frame));
            assert!(what.access == access);
            assert!(!what.may_write && access != Access::ReadWrite);
        }
    }

    /// Mapping the screen, a file or a device never reaches memory that objects are made
    /// of, and changes nothing else that any program reaches.
    #[kani::proof]
    #[kani::unwind(14)]
    fn map_foreign_changes_one_page() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let (page, what): (u64, Foreign) = (kani::any(), kani::any());
        let frame = Frame::number(kani::any());
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        machine.add_path(space.frame().index(), page);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let result = objects.map_foreign(&mut machine, space, page, frame, what);
        kani::cover!(result.is_ok());
        let after = machine.reach(other, address);
        if result.is_ok() && other == space.frame().index() && page_of(address) == page {
            assert!(before.is_none());
            assert!(frame.index() >= FRAMES || state.records[frame.index()].is_reserved());
            let new = Reach {
                frame: frame.index(),
                write: what != Foreign::File,
                execute: false,
            };
            assert!(after == Some(new));
        } else {
            assert!(after == before);
        }
    }

    #[kani::proof]
    #[kani::unwind(14)]
    fn map_foreign_keeps_the_state_valid() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let frame = Frame::number(kani::any());
        let page: u64 = kani::any();
        machine.add_path(space.frame().index(), page);
        let entry = add_any_entry(&mut machine);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let result = objects.map_foreign(&mut machine, space, page, frame, kani::any());
        kani::cover!(result.is_ok());
        assert!(result.is_ok() || machine.written[0].is_none());
        check(&machine, entry, state.with(records), None);
    }

    /// Runs `map_table`, and says where the table is afterwards.
    fn add_any_table(machine: &mut Machine) -> (Result<(), MapError>, State) {
        let mut after = machine.state.with(machine.state.records);
        let space = any_object(&after, Kind::Space);
        let table = any_object(&after, Kind::PageTable);
        let page: u64 = kani::any();
        machine.add_path(space.frame().index(), page);
        let mut objects = Objects::new_for_proof(&mut after.records);
        let result = objects.map_table(&mut *machine, space, table, page);
        if result.is_ok() {
            let place = machine.written[0].unwrap().place;
            let Role::Table(parent) = machine.state.role(place.table()) else {
                panic!("not a table");
            };
            assert!(usize::from(parent.space) == space.frame().index() && parent.level > 0);
            assert!(place.index() == paging::index(page, parent.level.into()));
            after.positions[table.frame().index()] = Position {
                level: parent.level - 1,
                prefix: (page >> (12 + 9 * u32::from(parent.level))) as u32,
                ..parent
            };
        }
        (result, after)
    }

    /// Adding a page table changes nothing that any program reaches.
    #[kani::proof]
    #[kani::unwind(14)]
    fn map_table_changes_no_page() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);
        let (result, _) = add_any_table(&mut machine);
        kani::cover!(result.is_ok());
        assert!(machine.reach(other, address) == before);
    }

    /// A page table is only ever in one place.
    #[kani::proof]
    #[kani::unwind(14)]
    fn map_table_keeps_the_state_valid() {
        let mut machine = Machine::new(any_state());
        let entry = add_any_entry(&mut machine);
        let (result, after) = add_any_table(&mut machine);
        kani::cover!(result.is_ok());
        assert!(result.is_ok() || machine.written[0].is_none());
        check(&machine, entry, after, None);
    }

    /// Changing the access of a page keeps its frame, and never lets a program write that
    /// couldn't have mapped the frame to write.
    #[kani::proof]
    #[kani::unwind(14)]
    fn protect_changes_one_page() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let (page, access): (u64, Access) = (kani::any(), kani::any());
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        machine.add_path(space.frame().index(), page);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let old = objects.space(&mut machine, space).entry_for_proof(page);
        let result = objects.protect(&mut machine, space, page, access);
        kani::cover!(result == Some(true));
        let after = machine.reach(other, address);
        if result == Some(true) && other == space.frame().index() && page_of(address) == page {
            let old = old.unwrap();
            assert!(after == expected(target(old), access));
            assert!(access != Access::ReadWrite || old & MAY_WRITE != 0);
            assert!(before.is_none_or(|before| before.frame == target(old).index()));
        } else {
            assert!(after == before);
        }
    }

    #[kani::proof]
    #[kani::unwind(14)]
    fn protect_keeps_the_state_valid() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let page: u64 = kani::any();
        machine.add_path(space.frame().index(), page);
        let entry = add_any_entry(&mut machine);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let result = objects.protect(&mut machine, space, page, kani::any());
        kani::cover!(result == Some(true));
        assert!(result == Some(true) || machine.written[0].is_none());
        check(&machine, entry, state.with(records), None);
    }

    /// Moving a page takes its frame along, and changes only those two places.
    #[kani::proof]
    #[kani::unwind(14)]
    fn move_page_changes_two_pages() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let (from, to, access): (u64, u64, Access) = (kani::any(), kani::any(), kani::any());
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        machine.add_path(space.frame().index(), from);
        machine.add_path(space.frame().index(), to);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let old = objects.space(&mut machine, space).entry_for_proof(from);
        let result = objects.move_page(&mut machine, space, from, to, access);
        kani::cover!(result == Some(true));
        let after = machine.reach(other, address);
        let moved = result == Some(true) && other == space.frame().index();
        if moved && page_of(address) == from {
            assert!(after.is_none());
        } else if moved && page_of(address) == to {
            let old = old.unwrap();
            assert!(before.is_none());
            assert!(after == expected(target(old), access));
            assert!(access != Access::ReadWrite || old & MAY_WRITE != 0);
        } else {
            assert!(after == before);
        }
    }

    #[kani::proof]
    #[kani::unwind(14)]
    fn move_page_keeps_the_state_valid() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let (from, to): (u64, u64) = (kani::any(), kani::any());
        machine.add_path(space.frame().index(), from);
        machine.add_path(space.frame().index(), to);
        let entry = add_any_entry(&mut machine);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let result = objects.move_page(&mut machine, space, from, to, kani::any());
        kani::cover!(result == Some(true));
        assert!(result == Some(true) || machine.written[0].is_none());
        check(&machine, entry, state.with(records), None);
    }

    /// Nobody reaches an unmapped page any more, and everything else stays.
    #[kani::proof]
    #[kani::unwind(14)]
    fn unmap_changes_one_page() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let page: u64 = kani::any();
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        machine.add_path(space.frame().index(), page);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let result = objects.unmap(&mut machine, space, page);
        kani::cover!(result.is_some());
        let after = machine.reach(other, address);
        if result.is_some() && other == space.frame().index() && page_of(address) == page {
            assert!(after.is_none());
        } else {
            assert!(after == before);
        }
    }

    /// The frame counts as used until [`Objects::let_go`], and then exactly one time less.
    #[kani::proof]
    #[kani::unwind(14)]
    fn unmap_keeps_the_state_valid() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let page: u64 = kani::any();
        machine.add_path(space.frame().index(), page);
        let entry = add_any_entry(&mut machine);
        let mut records = state.records;
        let mut objects = Objects::new_for_proof(&mut records);
        let result = objects.unmap(&mut machine, space, page);
        kani::cover!(result.is_some());
        kani::cover!(matches!(result, Some(Unmapped(None))));
        assert!(result.is_some() || machine.written[0].is_none());
        let mut waiting = None;
        if let Some(page) = result {
            if kani::any() {
                objects.let_go(page);
            } else {
                waiting = page.0;
            }
        }
        check(&machine, entry, state.with(records), waiting);
    }

    /// The kernel reads a program's memory only where the program could read it too, and
    /// finds the same frame there.
    #[kani::proof]
    #[kani::unwind(14)]
    fn the_kernel_reads_what_the_program_could() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let space = any_object(&state, Kind::Space);
        let address: u64 = kani::any();
        machine.add_path(space.frame().index(), address);
        let mut records = state.records;
        let objects = Objects::new_for_proof(&mut records);
        let found = objects.space(&mut machine, space).user_address(address);
        kani::cover!(found.is_some());
        let reach = machine.reach(space.frame().index(), address);
        let memory = reach.filter(|reach| state.is(reach.frame, Kind::Frame));
        assert!(found == memory.map(|r| r.frame as u64 * 4096 + address % 4096));
    }

    /// What the kernel maps for itself changes nothing that any program reaches.
    #[kani::proof]
    #[kani::unwind(14)]
    fn kernel_pages_stay_out_of_reach() {
        let state = any_state();
        let mut machine = Machine::new(state);
        let root = kani::any_where(
            |&f: &usize| matches!(state.role(f), Role::Table(at) if f < FRAMES && at.space == KERNEL && at.level == 3 && at.prefix == 0),
        );
        let (other, address) = any_place(&mut machine);
        let before = machine.reach(other, address);

        let page: u64 = kani::any();
        machine.add_path(root, page);
        let entry = add_any_entry(&mut machine);
        let mut space = AddressSpace::new(Frame::number(root), &mut machine);
        let frame = Frame::number(kani::any_where(|&f: &usize| f < 1 << 40));
        let changed = if kani::any() {
            let access: KernelAccess = kani::any();
            space.map_kernel(page, frame, access).is_ok()
        } else {
            space.unmap_kernel(page).is_some()
        };
        kani::cover!(changed);
        assert!(changed || machine.written[0].is_none());
        assert!(machine.reach(other, address) == before);
        check(&machine, entry, state, None);
    }

    /// Making objects and destroying them leaves no page behind that leads to them. The
    /// kernel fills new tables with zeros, and what is in destroyed ones doesn't matter.
    #[kani::proof]
    #[kani::unwind(14)]
    fn no_page_leads_to_a_destroyed_object() {
        let state = State::any(any_records());
        let mut machine = Machine::new(state);
        let (place, value) = add_any_entry(&mut machine);
        kani::assume(state.is_table(place.table()));

        let mut records = state.records;
        let mut objects = Objects::new_for_proof(&mut records);
        let region = any_region(&objects);
        let changed = if kani::any() {
            objects.retype(region, kani::any(), kani::any()).is_ok()
        } else {
            objects.reset(region).is_ok()
        };
        kani::cover!(changed && value & PRESENT != 0);
        let after = state.with(records);
        if after.is_table(place.table()) {
            assert!(after.allows(place, value));
        }
    }

    /// All address spaces get the kernel's half of the top-level table, and only that.
    #[kani::proof]
    #[kani::unwind(513)]
    fn new_spaces_share_the_kernel_half() {
        struct Two([[u64; ENTRIES]; 2]);
        impl Entries for &mut Two {
            fn read(&self, table: Frame, index: usize) -> u64 {
                self.0[table.index()][index]
            }
            fn write(&mut self, table: Frame, index: usize, value: u64) {
                self.0[table.index()][index] = value;
            }
        }
        let kernel: [u64; ENTRIES] = kani::any();
        let mut tables = Two([kernel, [0; ENTRIES]]);
        AddressSpace::new(Frame::number(0), &mut tables).share_kernel_half(Frame::number(1));
        let index = kani::any_where(|&i: &usize| i < ENTRIES);
        let expected = if index < USER_ENTRIES {
            0
        } else {
            kernel[index]
        };
        assert!(tables.0[0][index] == kernel[index] && tables.0[1][index] == expected);
    }

    /// Emptying an address space takes away every page and table, says so once for each
    /// that is an object, and lets go of a table only when it's empty. This one has tables
    /// with two entries, and one entry in the top-level table.
    #[kani::proof]
    #[kani::unwind(9)]
    fn clearing_empties_every_table_once() {
        const TABLES: usize = 8;
        /// Frames 1 to 7 are the tables of a full tree, and 0 is the top-level one.
        struct Tree([[u64; 2]; TABLES]);
        impl Entries for &mut Tree {
            fn read(&self, table: Frame, index: usize) -> u64 {
                self.0[table.index()][index]
            }
            fn write(&mut self, table: Frame, index: usize, value: u64) {
                self.0[table.index()][index] = value;
            }
        }
        let mut tree = Tree([[0; 2]; TABLES]);
        let table = |present: bool, frame: u64| match present {
            true => frame << 12 | PRESENT | WRITABLE | USER,
            false => 0,
        };
        // Any object that isn't a table.
        let object: u64 = kani::any_where(|&f: &u64| f >= TABLES as u64 && f < 1 << 32);
        let mut expected = 0;
        tree.0[0][0] = table(kani::any(), 1);
        for parent in 1..TABLES {
            // An empty table has no tables below it, and isn't in use itself.
            let used = parent == 1 && tree.0[0][0] != 0
                || parent > 1 && tree.0[parent / 2][parent % 2] != 0;
            for index in 0..2 {
                tree.0[parent][index] = if !used {
                    0
                } else if parent < 4 {
                    table(kani::any(), (parent * 2 + index) as u64)
                } else {
                    let value: u64 = kani::any();
                    let next = target(value).index() as u64;
                    kani::assume(value & PRESENT == 0 || next >= TABLES as u64);
                    if value & PRESENT != 0 && value & NO_OBJECT == 0 && next == object {
                        expected += 1;
                    }
                    value
                };
            }
        }
        let was_used: [bool; TABLES] = core::array::from_fn(|i| {
            i == 1 && tree.0[0][0] != 0 || i > 1 && tree.0[i / 2][i % 2] != 0
        });

        let mut found = 0;
        let mut let_go = [false; TABLES];
        let mut space = AddressSpace::new(Frame::number(0), &mut tree);
        space.clear_user(|memory, frame| {
            if let Some(done) = let_go.get_mut(frame.index()) {
                assert!(!*done, "a table was let go of twice");
                *done = true;
                assert!(
                    memory.0[frame.index()]
                        .iter()
                        .all(|value| value & PRESENT == 0)
                );
            } else if frame.index() as u64 == object {
                found += 1;
            }
        });
        kani::cover!(found == 8);
        assert!(found == expected && let_go == was_used);
        assert!(tree.0.iter().flatten().all(|value| value & PRESENT == 0));
    }
}
