//! Untyped memory: every kernel object made after boot, and the frames it uses.
//!
//! A region of untyped memory takes one frame for itself. Its owner turns the
//! rest into objects, one after another. The mark between used and unused
//! frames only moves forward, so objects never overlap. A region starts over
//! only when all its objects go at once. Then their generations change, which
//! makes every old capability to them useless.

use crate::{
    capability::{LookupError, Object, Rights, Table},
    frame::Frame,
    ipc::{Notifier, Queue, Receiver, Sender, Waiter},
};
use core::ops::Range;

/// Names one object. The generation tells it apart from earlier objects that
/// used the same frame. Only this module makes new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct ObjectId {
    frame: u32,
    generation: u32,
}

impl ObjectId {
    /// The first or only frame of the object.
    pub const fn frame(self) -> Frame {
        Frame::number(self.frame as usize)
    }

    #[cfg(any(test, kani))]
    pub(crate) const fn new(frame: u32, generation: u32) -> Self {
        Self { frame, generation }
    }
}

/// The kinds of object that can be made from untyped memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Kind {
    Untyped,
    /// Memory that programs can map.
    Frame,
    PageTable,
    Space,
    Capabilities,
    Thread,
    Endpoint,
    Notification,
}

/// A thread's frames hold its kernel stack.
pub const THREAD_FRAMES: u32 = 4;

/// A table of capabilities has room for 1024 of them.
pub const TABLE_FRAMES: u32 = 8;

impl Kind {
    /// How many frames an object takes. Regions of untyped memory have any size.
    pub const fn frames(self) -> u32 {
        match self {
            Self::Thread => THREAD_FRAMES,
            Self::Capabilities => TABLE_FRAMES,
            _ => 1,
        }
    }
}

/// The smallest region: its own frame, and one to use.
const SMALLEST_REGION: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
enum Use {
    /// Not in any region: the kernel, firmware, devices and holes.
    Reserved,
    /// In a region, past its mark.
    Unused,
    /// Belongs to the object that starts in an earlier frame.
    Rest,
    /// `size` counts all frames, this one included, and `used` those before
    /// the mark.
    Untyped { size: u32, used: u32 },
    /// `queue` is only for endpoints and notifications, and `bits` for notifications.
    Object { kind: Kind, queue: Queue, bits: u64 },
}

/// What the kernel remembers about one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Record {
    what: Use,
    generation: u32,
    /// How many mappings, threads or address spaces need this object.
    users: u32,
}

// There is one for every frame of memory. The queue fits where there was nothing before.
const _: () = assert!(size_of::<Record>() == 24);

impl Record {
    pub const RESERVED: Self = Self {
        what: Use::Reserved,
        generation: 0,
        users: 0,
    };

    pub(crate) fn kind(&self) -> Option<Kind> {
        match self.what {
            Use::Reserved | Use::Unused | Use::Rest => None,
            Use::Untyped { .. } => Some(Kind::Untyped),
            Use::Object { kind, .. } => Some(kind),
        }
    }

    pub(crate) fn is_reserved(&self) -> bool {
        self.what == Use::Reserved
    }

    /// An endpoint or notification in any state.
    #[cfg(kani)]
    pub(crate) fn any_with_queue(kind: Kind) -> Self {
        Self {
            what: Use::Object {
                kind,
                queue: kani::any(),
                bits: kani::any(),
            },
            generation: kani::any(),
            users: 0,
        }
    }

    #[cfg(kani)]
    pub(crate) fn users(&self) -> u32 {
        self.users
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum RetypeError {
    /// The region hasn't enough unused frames left.
    OutOfMemory,
    /// The new region would be too small to hold anything.
    BadSize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResetError {
    /// Something outside the region still uses an object in it.
    InUse,
    /// A frame ran out of generations, after four billion resets.
    WornOut,
}

/// One record for every frame, starting at physical address 0.
pub struct Objects<'a> {
    records: &'a mut [Record],
}

impl<'a> Objects<'a> {
    /// Starts with every frame reserved.
    pub fn new(records: &'a mut [Record]) -> Self {
        records.fill(Record::RESERVED);
        Self { records }
    }

    /// Makes reserved frames into a region of untyped memory. Returns nothing
    /// if the range is too small, or not all reserved.
    pub fn add_region(&mut self, frames: Range<usize>) -> Option<ObjectId> {
        let size = u32::try_from(frames.len()).ok()?;
        let first = u32::try_from(frames.start).ok()?;
        let records = self.records.get_mut(frames)?;
        let reserved = records.iter().all(|r| r.what == Use::Reserved);
        if size < SMALLEST_REGION || !reserved {
            return None;
        }
        for record in &mut *records {
            record.what = Use::Unused;
        }
        records[0].what = Use::Untyped { size, used: 1 };
        Some(self.id(first))
    }

    /// Makes an object from the next unused frames of a region. `size` is the
    /// number of frames for untyped memory, and ignored for everything else.
    pub fn retype(
        &mut self,
        region: ObjectId,
        kind: Kind,
        size: u32,
    ) -> Result<ObjectId, RetypeError> {
        let frames = match kind {
            Kind::Untyped if size < SMALLEST_REGION => return Err(RetypeError::BadSize),
            Kind::Untyped => size,
            _ => kind.frames(),
        };
        let (size, used) = self.region(region);
        if frames > size - used {
            return Err(RetypeError::OutOfMemory);
        }
        let first = region.frame + used;
        self.records[region.frame as usize].what = Use::Untyped {
            size,
            used: used + frames,
        };
        self.records[first as usize].what = match kind {
            Kind::Untyped => Use::Untyped {
                size: frames,
                used: 1,
            },
            _ => Use::Object {
                kind,
                queue: Queue::EMPTY,
                bits: 0,
            },
        };
        if kind != Kind::Untyped {
            for rest in first + 1..first + frames {
                self.records[rest as usize].what = Use::Rest;
            }
        }
        Ok(self.id(first))
    }

    /// The frames of everything made from a region, including what was made from
    /// regions inside it.
    pub fn contents(&self, region: ObjectId) -> Range<usize> {
        let (_, used) = self.region(region);
        region.frame as usize + 1..(region.frame + used) as usize
    }

    /// The object that starts in a frame.
    pub fn at(&self, frame: Frame) -> Option<(ObjectId, Kind)> {
        let kind = self.records.get(frame.index())?.kind()?;
        Some((self.id(frame.index() as u32), kind))
    }

    /// The region of untyped memory that starts this many frames after the start of
    /// another one, if there is one in there.
    pub fn region_at(&self, outer: ObjectId, offset: usize) -> Option<ObjectId> {
        self.object_in(outer, offset, Kind::Untyped)
    }

    /// The same for a frame that programs can map.
    pub fn frame_in(&self, region: ObjectId, offset: usize) -> Option<ObjectId> {
        self.object_in(region, offset, Kind::Frame)
    }

    fn object_in(&self, region: ObjectId, offset: usize, kind: Kind) -> Option<ObjectId> {
        let frame = (region.frame as usize).checked_add(offset)?;
        if offset == 0 || !self.contents(region).contains(&frame) {
            return None;
        }
        let (id, found) = self.at(Frame::number(frame))?;
        (found == kind).then_some(id)
    }

    /// Destroys every object in a region, so that all its frames but its own
    /// are unused again. Changes nothing if any of them is still needed.
    pub fn reset(&mut self, region: ObjectId) -> Result<(), ResetError> {
        let (size, _) = self.region(region);
        let contents = self.contents(region);
        for record in &self.records[contents.clone()] {
            if record.users > 0 {
                return Err(ResetError::InUse);
            }
            if record.generation == u32::MAX {
                return Err(ResetError::WornOut);
            }
        }
        for record in &mut self.records[contents] {
            record.what = Use::Unused;
            record.generation += 1;
        }
        self.records[region.frame as usize].what = Use::Untyped { size, used: 1 };
        Ok(())
    }

    /// Whether the object still exists.
    pub fn is_live(&self, id: ObjectId) -> bool {
        self.kind(id).is_some()
    }

    fn kind(&self, id: ObjectId) -> Option<Kind> {
        let record = self.records.get(id.frame as usize)?;
        if record.generation == id.generation {
            record.kind()
        } else {
            None
        }
    }

    /// Finds the object of a certain kind that a handle names, if it still
    /// exists and the capability has all the `needed` rights. Also returns the
    /// badge.
    pub fn find<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
        kind: Kind,
        needed: Rights,
    ) -> Result<(ObjectId, u64), LookupError> {
        let capability = table.lookup(handle)?;
        match capability.object {
            Object::Memory(id) if self.kind(id) == Some(kind) => {
                if capability.rights.contains(needed) {
                    Ok((id, capability.badge))
                } else {
                    Err(LookupError::MissingRight)
                }
            }
            _ => Err(LookupError::NoCapability),
        }
    }

    /// The right to call the endpoint a handle names.
    pub fn sender<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
    ) -> Result<Sender, LookupError> {
        let (id, badge) = self.find(table, handle, Kind::Endpoint, Rights::SEND)?;
        Ok(Sender::new(id, badge))
    }

    /// The right to receive from the endpoint a handle names.
    pub fn receiver<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
    ) -> Result<Receiver, LookupError> {
        let (id, _) = self.find(table, handle, Kind::Endpoint, Rights::RECV)?;
        Ok(Receiver::new(id))
    }

    /// The right to notify the notification a handle names.
    pub fn notifier<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
    ) -> Result<Notifier, LookupError> {
        let (id, badge) = self.find(table, handle, Kind::Notification, Rights::SEND)?;
        Ok(Notifier::new(id, badge))
    }

    /// The right to wait for the notification a handle names.
    pub fn waiter<const SLOTS: usize>(
        &self,
        table: &Table<SLOTS>,
        handle: u64,
    ) -> Result<Waiter, LookupError> {
        let (id, _) = self.find(table, handle, Kind::Notification, Rights::RECV)?;
        Ok(Waiter::new(id))
    }

    /// The bits set in a notification, if it still exists.
    pub fn bits(&mut self, notification: ObjectId) -> Option<&mut u64> {
        if self.kind(notification) != Some(Kind::Notification) {
            return None;
        }
        match &mut self.records[notification.frame as usize].what {
            Use::Object { bits, .. } => Some(bits),
            _ => None,
        }
    }

    /// Who waits at a live endpoint or notification.
    pub(crate) fn queue(&mut self, id: ObjectId) -> &mut Queue {
        let kind = self.kind(id);
        assert!(
            matches!(kind, Some(Kind::Endpoint | Kind::Notification)),
            "waiting on something that is gone"
        );
        match &mut self.records[id.frame as usize].what {
            Use::Object { queue, .. } => queue,
            _ => unreachable!("it has a kind like that"),
        }
    }

    /// Keeps a live object from being destroyed until [`Self::release`].
    pub fn retain(&mut self, id: ObjectId) {
        assert!(self.is_live(id), "using a destroyed object");
        let users = &mut self.records[id.frame as usize].users;
        *users = users.checked_add(1).expect("too many users");
    }

    pub fn release(&mut self, id: ObjectId) {
        assert!(self.is_live(id), "releasing a destroyed object");
        let users = &mut self.records[id.frame as usize].users;
        *users = users.checked_sub(1).expect("released too often");
    }

    pub fn is_used(&self, id: ObjectId) -> bool {
        self.is_live(id) && self.records[id.frame as usize].users > 0
    }

    /// Whether this is a live object of that kind.
    pub(crate) fn is(&self, id: ObjectId, kind: Kind) -> bool {
        self.kind(id) == Some(kind)
    }

    /// Whether objects are or can be made of this frame.
    pub(crate) fn manages(&self, frame: Frame) -> bool {
        let record = self.records.get(frame.index());
        record.is_some_and(|record| !record.is_reserved())
    }

    fn id(&self, frame: u32) -> ObjectId {
        ObjectId {
            frame,
            generation: self.records[frame as usize].generation,
        }
    }

    /// The size and mark of a live region.
    fn region(&self, region: ObjectId) -> (u32, u32) {
        assert!(self.is_live(region), "using a destroyed region");
        match self.records[region.frame as usize].what {
            Use::Untyped { size, used } => (size, used),
            _ => panic!("not a region"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability::Capability;

    #[test]
    fn a_region_runs_out_and_starts_over() {
        let mut records = [Record::RESERVED; 8];
        let mut objects = Objects::new(&mut records);
        assert_eq!(objects.add_region(6..9), None);
        let region = objects.add_region(1..8).unwrap();
        assert_eq!(objects.add_region(7..8), None);

        let thread = objects.retype(region, Kind::Thread, 0).unwrap();
        let frame = objects.retype(region, Kind::Frame, 0).unwrap();
        assert_eq!(thread, ObjectId::new(2, 0));
        assert_eq!(frame, ObjectId::new(6, 0));
        assert_eq!(
            objects.retype(region, Kind::Untyped, 2),
            Err(RetypeError::OutOfMemory)
        );
        assert_eq!(
            objects.retype(region, Kind::Untyped, 1),
            Err(RetypeError::BadSize)
        );
        assert_eq!(objects.contents(region), 2..7);
        assert_eq!(objects.at(frame.frame()), Some((frame, Kind::Frame)));
        assert_eq!(objects.at(Frame::number(3)), None);

        objects.retain(frame);
        assert_eq!(objects.reset(region), Err(ResetError::InUse));
        assert!(objects.is_live(thread));
        objects.release(frame);
        assert_eq!(objects.reset(region), Ok(()));
        assert!(!objects.is_live(thread) && objects.is_live(region));
        let new = objects.retype(region, Kind::Frame, 0).unwrap();
        assert_eq!(new, ObjectId::new(2, 1));
    }

    #[test]
    fn resetting_a_region_destroys_the_regions_inside() {
        let mut records = [Record::RESERVED; 8];
        let mut objects = Objects::new(&mut records);
        let outer = objects.add_region(0..8).unwrap();
        let inner = objects.retype(outer, Kind::Untyped, 4).unwrap();
        let endpoint = objects.retype(inner, Kind::Endpoint, 0).unwrap();
        let sibling = objects.retype(outer, Kind::Endpoint, 0).unwrap();

        assert_eq!(objects.reset(inner), Ok(()));
        assert!(!objects.is_live(endpoint));
        assert!(objects.is_live(inner) && objects.is_live(sibling));
        assert_eq!(objects.reset(outer), Ok(()));
        assert!(!objects.is_live(inner) && !objects.is_live(sibling));
    }

    #[test]
    fn regions_are_found_by_their_place() {
        let mut records = [Record::RESERVED; 12];
        let mut objects = Objects::new(&mut records);
        let outer = objects.add_region(1..10).unwrap();
        let a = objects.retype(outer, Kind::Untyped, 4).unwrap();
        let b = objects.retype(outer, Kind::Untyped, 3).unwrap();
        objects.retype(a, Kind::Frame, 0).unwrap();
        let nested = objects.retype(a, Kind::Untyped, 2).unwrap();
        assert_eq!(objects.region_at(outer, 1), Some(a));
        assert_eq!(objects.region_at(outer, 5), Some(b));
        assert_eq!(objects.region_at(outer, 3), Some(nested));
        // Not itself, no other kind, and nothing that is unused or outside.
        for offset in [0, 2, 4, 6, 8, 9, usize::from(u16::MAX)] {
            assert_eq!(objects.region_at(outer, offset), None, "{offset}");
        }
        assert_eq!(objects.region_at(a, 4), None);
        objects.reset(outer).unwrap();
        assert_eq!(objects.region_at(outer, 1), None);
    }

    #[test]
    fn a_stale_handle_finds_nothing() {
        let mut records = [Record::RESERVED; 4];
        let mut objects = Objects::new(&mut records);
        let region = objects.add_region(0..4).unwrap();
        let old = objects.retype(region, Kind::Endpoint, 0).unwrap();
        let mut table = Table::<1>::new();
        let capability = Capability {
            object: Object::Memory(old),
            rights: Rights::SEND,
            badge: 3,
        };
        let handle = table.insert(capability).unwrap();
        assert_eq!(objects.sender(&table, handle), Ok(Sender::new(old, 3)));
        assert_eq!(
            objects.receiver(&table, handle),
            Err(LookupError::MissingRight)
        );
        assert_eq!(
            objects.notifier(&table, handle),
            Err(LookupError::NoCapability)
        );

        // A new endpoint in the same frame is a different object.
        objects.reset(region).unwrap();
        let new = objects.retype(region, Kind::Endpoint, 0).unwrap();
        assert_eq!(new.frame(), old.frame());
        assert_eq!(
            objects.sender(&table, handle),
            Err(LookupError::NoCapability)
        );
    }
}

/// Each proof starts from any valid state and shows that one operation does the
/// right thing and leaves a valid state. So it holds for any number of
/// operations, on a table of `FRAMES`.
#[cfg(kani)]
pub(crate) mod proofs {
    use super::*;

    pub(crate) const FRAMES: usize = 8;

    /// How many frames the object that starts here covers.
    fn extent(record: &Record) -> usize {
        match record.what {
            Use::Untyped { size, .. } => size as usize,
            Use::Object { kind, .. } => kind.frames() as usize,
            Use::Reserved | Use::Unused | Use::Rest => 0,
        }
    }

    /// Objects lie inside the table and inside the used part of every region
    /// they start in. No frame of a region is reserved, and everything past its
    /// mark is unused.
    fn valid(records: &[Record; FRAMES]) -> bool {
        let mut valid = true;
        for i in 0..FRAMES {
            valid &= extent(&records[i]) <= FRAMES - i;
            match records[i].what {
                Use::Untyped { size, used } => {
                    valid &= used >= 1 && used <= size && size >= SMALLEST_REGION;
                    if !valid {
                        return false;
                    }
                    let (used, end) = (i + used as usize, i + size as usize);
                    for j in i + 1..FRAMES {
                        let what = records[j].what;
                        if j < used {
                            valid &= j + extent(&records[j]) <= used;
                            valid &= what != Use::Reserved;
                        } else if j < end {
                            valid &= what == Use::Unused;
                        }
                    }
                }
                Use::Object {
                    kind: Kind::Untyped,
                    ..
                } => valid = false,
                Use::Object { kind, .. } => {
                    if !valid {
                        return false;
                    }
                    for j in i + 1..i + kind.frames() as usize {
                        valid &= records[j].what == Use::Rest;
                    }
                }
                _ => {}
            }
        }
        valid
    }

    pub(crate) fn any_records() -> [Record; FRAMES] {
        let records = kani::any();
        kani::assume(valid(&records));
        records
    }

    pub(crate) fn any_region(objects: &Objects) -> ObjectId {
        let frame = kani::any_where(|&f: &u32| (f as usize) < FRAMES);
        let id = objects.id(frame);
        kani::assume(objects.kind(id) == Some(Kind::Untyped));
        id
    }

    /// No double allocation: a new object only takes frames that were unused,
    /// inside its region, and nothing else changes.
    #[kani::proof]
    #[kani::unwind(9)]
    fn retype_takes_only_unused_frames() {
        let before = any_records();
        let mut records = before;
        let mut objects = Objects::new_for_proof(&mut records);
        let region = any_region(&objects);
        let (size, _) = objects.region(region);
        let kind: Kind = kani::any();
        let result = objects.retype(region, kind, kani::any());
        kani::cover!(result.is_ok() && kind == Kind::Thread);
        kani::cover!(result.is_ok() && kind == Kind::Untyped);

        let other = kani::any_where(|&f: &usize| f < FRAMES);
        if let Ok(id) = result {
            let start = id.frame as usize;
            let end = start + extent(&records[start]);
            assert!(records[start].kind() == Some(kind));
            assert!(start > region.frame as usize && end <= (region.frame + size) as usize);
            if other >= start && other < end {
                assert!(before[other].what == Use::Unused);
                assert!(records[other].generation == before[other].generation);
            } else if other != region.frame as usize {
                assert!(records[other] == before[other]);
            }
        } else {
            assert!(records[other] == before[other]);
        }
        assert!(valid(&records));
    }

    /// Resetting a region destroys exactly what is in it, only if nothing needs
    /// it, and makes every old capability to it useless for good.
    #[kani::proof]
    #[kani::unwind(9)]
    fn reset_destroys_exactly_the_contents() {
        let before = any_records();
        let mut records = before;
        let mut objects = Objects::new_for_proof(&mut records);
        let region = any_region(&objects);
        let (_, used) = objects.region(region);
        // A capability from any time in the past.
        let old: ObjectId = kani::any();
        kani::assume((old.frame as usize) < FRAMES);
        kani::assume(old.generation <= before[old.frame as usize].generation);
        let result = objects.reset(region);
        kani::cover!(result.is_ok() && used > 2);

        let contents = region.frame + 1..region.frame + used;
        if result.is_ok() && contents.contains(&old.frame) {
            assert!(before[old.frame as usize].users == 0);
            assert!(!objects.is_live(old));
            assert!(records[old.frame as usize].what == Use::Unused);
            assert!(old.generation < records[old.frame as usize].generation);
        } else if old.frame != region.frame {
            assert!(records[old.frame as usize] == before[old.frame as usize]);
        }
        assert!(valid(&records));
    }

    /// Adding a region only takes frames that were reserved.
    #[kani::proof]
    #[kani::unwind(9)]
    fn add_region_takes_only_reserved_frames() {
        let before = any_records();
        let mut records = before;
        let mut objects = Objects::new_for_proof(&mut records);
        let range = kani::any::<usize>()..kani::any::<usize>();
        let result = objects.add_region(range.clone());
        kani::cover!(result.is_some());
        let other = kani::any_where(|&f: &usize| f < FRAMES);
        if result.is_some() && range.contains(&other) {
            assert!(before[other].what == Use::Reserved);
        } else {
            assert!(records[other] == before[other]);
        }
        assert!(valid(&records));
    }

    const SLOTS: usize = 4;

    /// No forged capabilities: whatever number a program passes, it finds
    /// nothing, or a live object that its own table names, of the right kind,
    /// with the rights and badge stored there.
    #[kani::proof]
    #[kani::unwind(9)]
    fn find_needs_a_live_capability() {
        let mut records: [Record; FRAMES] = kani::any();
        let objects = Objects::new_for_proof(&mut records);
        let table = Table::<SLOTS>::any();
        let handle: u64 = kani::any();
        let (kind, needed): (Kind, Rights) = (kani::any(), kani::any());
        let result = objects.find(&table, handle, kind, needed);
        kani::cover!(result.is_ok());
        if let Ok((id, badge)) = result {
            let stored = table.get(handle as usize).unwrap();
            assert!(handle < SLOTS as u64);
            assert!(stored.object == Object::Memory(id) && stored.badge == badge);
            assert!(stored.rights.contains(needed));
            let record = &objects.records[id.frame as usize];
            assert!(record.kind() == Some(kind) && record.generation == id.generation);
        }
    }

    /// The four IPC rights ask for the right kind of object and the right right.
    #[kani::proof]
    #[kani::unwind(9)]
    fn ipc_rights_come_from_the_table() {
        let mut records: [Record; FRAMES] = kani::any();
        let objects = Objects::new_for_proof(&mut records);
        let table = Table::<SLOTS>::any();
        let handle: u64 = kani::any();
        let held = |id, right, badge: Option<u64>| {
            table.get(handle as usize).is_some_and(|c| {
                c.object == Object::Memory(id)
                    && c.rights.contains(right)
                    && badge.is_none_or(|b| b == c.badge)
            })
        };
        if let Ok(to) = objects.sender(&table, handle) {
            assert!(held(to.endpoint(), Rights::SEND, Some(to.badge())));
            assert!(objects.kind(to.endpoint()) == Some(Kind::Endpoint));
        }
        if let Ok(from) = objects.receiver(&table, handle) {
            assert!(held(from.endpoint(), Rights::RECV, None));
            assert!(objects.kind(from.endpoint()) == Some(Kind::Endpoint));
        }
        if let Ok(to) = objects.notifier(&table, handle) {
            assert!(held(to.notification(), Rights::SEND, Some(to.badge())));
            assert!(objects.kind(to.notification()) == Some(Kind::Notification));
        }
        if let Ok(on) = objects.waiter(&table, handle) {
            assert!(held(on.notification(), Rights::RECV, None));
            assert!(objects.kind(on.notification()) == Some(Kind::Notification));
        }
    }

    impl<'a> Objects<'a> {
        pub(crate) fn new_for_proof(records: &'a mut [Record]) -> Self {
            Self { records }
        }

        /// Whatever object of this kind the frame has.
        pub(crate) fn id_for_proof(&self, frame: usize) -> ObjectId {
            self.id(frame as u32)
        }
    }
}
