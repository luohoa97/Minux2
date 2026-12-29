//! Capabilities: the only way a program can name anything outside itself.

use crate::object::ObjectId;

/// Something a capability can refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Object {
    /// The kernel's own log.
    Log,
    /// I/O ports.
    Ports(Span),
    /// Lines of the interrupt controller.
    Interrupts(Span),
    /// Physical addresses of device registers, in frames.
    Registers(Span),
    /// Learning where frames are in physical memory, which devices need to know.
    Dma,
    /// Making threads more urgent, up to these numbers of [`abi::urgency`].
    Urgency(Span),
    /// The screen's pixels.
    Screen,
    /// A file that was loaded with the kernel, by its number.
    File(u8),
    /// Anything made from untyped memory.
    Memory(ObjectId),
}

/// A range of numbers. Never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Span {
    first: u32,
    last: u32,
}

impl Span {
    pub const fn new(first: u32, last: u32) -> Option<Self> {
        if first <= last {
            Some(Self { first, last })
        } else {
            None
        }
    }

    pub const fn contains(self, number: u32) -> bool {
        self.first <= number && number <= self.last
    }

    /// The only number in it, if there is just one.
    pub const fn single(self) -> Option<u32> {
        if self.first == self.last {
            Some(self.first)
        } else {
            None
        }
    }
}

/// A set of things a capability allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Rights(u8);

impl Rights {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(0b1_1111);
    pub const READ: Self = Self(abi::rights::READ);
    pub const WRITE: Self = Self(abi::rights::WRITE);
    /// Call an endpoint or notify a notification.
    pub const SEND: Self = Self(abi::rights::SEND);
    /// Receive calls from an endpoint or wait for a notification.
    pub const RECV: Self = Self(abi::rights::RECV);
    /// Give the capability to another program.
    pub const GRANT: Self = Self(abi::rights::GRANT);

    /// Bits that mean nothing are ignored.
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & Self::ALL.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Capability {
    pub object: Object,
    pub rights: Rights,
    /// Set by whoever hands the capability out. A server sees the badge of each
    /// caller, and a notification collects the bits of the badges that notified
    /// it. Zero means that it has no badge yet.
    pub badge: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CopyError {
    /// The capability has a badge, which can't change any more.
    HasBadge,
    /// The capability is for something without numbers, or doesn't cover these.
    BadSpan,
}

impl Capability {
    pub const fn new(object: Object) -> Self {
        Self {
            object,
            rights: Rights::ALL,
            badge: 0,
        }
    }

    /// The same capability with at most the rights in `keep`, and with a badge
    /// if `badge` isn't zero.
    pub fn copy(self, keep: Rights, badge: u64) -> Result<Self, CopyError> {
        if badge != 0 && self.badge != 0 {
            return Err(CopyError::HasBadge);
        }
        Ok(Self {
            object: self.object,
            rights: self.rights.intersection(keep),
            badge: self.badge | badge,
        })
    }

    /// The same capability for only some of its ports, interrupts, registers or
    /// urgencies.
    pub fn narrow(self, to: Span) -> Result<Self, CopyError> {
        let object = match self.object {
            Object::Ports(all) if all.contains(to.first) && all.contains(to.last) => {
                Object::Ports(to)
            }
            Object::Interrupts(all) if all.contains(to.first) && all.contains(to.last) => {
                Object::Interrupts(to)
            }
            Object::Registers(all) if all.contains(to.first) && all.contains(to.last) => {
                Object::Registers(to)
            }
            Object::Urgency(all) if all.contains(to.first) && all.contains(to.last) => {
                Object::Urgency(to)
            }
            _ => return Err(CopyError::BadSpan),
        };
        Ok(Self { object, ..self })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LookupError {
    /// Nothing there, an object of the wrong kind, or one that is gone.
    NoCapability,
    MissingRight,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TableFull;

/// One program's capabilities. A handle is an index into this table, so a
/// program can only name what is in its own.
pub struct Table<const SLOTS: usize> {
    slots: [Option<Capability>; SLOTS],
}

impl<const SLOTS: usize> Table<SLOTS> {
    pub const fn new() -> Self {
        Self {
            slots: [None; SLOTS],
        }
    }

    pub fn is_full(&self) -> bool {
        self.slots.iter().all(Option::is_some)
    }

    /// Adds a capability in the first empty slot and returns its handle.
    pub fn insert(&mut self, capability: Capability) -> Result<u64, TableFull> {
        let slot = self.slots.iter().position(Option::is_none);
        let slot = slot.ok_or(TableFull)?;
        self.slots[slot] = Some(capability);
        Ok(slot as u64)
    }

    /// The capability a handle names. The object may be gone.
    pub fn lookup(&self, handle: u64) -> Result<Capability, LookupError> {
        usize::try_from(handle)
            .ok()
            .and_then(|index| *self.slots.get(index)?)
            .ok_or(LookupError::NoCapability)
    }

    /// Like [`Self::lookup`], for a capability to give to another program.
    pub fn grantable(&self, handle: u64) -> Result<Capability, LookupError> {
        let capability = self.lookup(handle)?;
        if capability.rights.contains(Rights::GRANT) {
            Ok(capability)
        } else {
            Err(LookupError::MissingRight)
        }
    }

    pub fn remove(&mut self, handle: u64) -> Result<(), LookupError> {
        self.lookup(handle)?;
        self.slots[handle as usize] = None;
        Ok(())
    }

    #[cfg(kani)]
    pub(crate) fn any() -> Self {
        Self {
            slots: core::array::from_fn(|_| kani::any()),
        }
    }

    #[cfg(kani)]
    pub(crate) fn get(&self, slot: usize) -> Option<Capability> {
        self.slots[slot]
    }
}

impl<const SLOTS: usize> Default for Table<SLOTS> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: Capability = Capability::new(Object::Log);

    #[test]
    fn finds_only_what_was_inserted() {
        let mut table = Table::<2>::new();
        assert_eq!(table.lookup(0), Err(LookupError::NoCapability));
        assert_eq!(table.insert(LOG), Ok(0));
        assert_eq!(table.insert(LOG), Ok(1));
        assert_eq!(table.insert(LOG), Err(TableFull));
        assert_eq!(table.lookup(1), Ok(LOG));
        assert_eq!(table.remove(0), Ok(()));
        for handle in [0, 2, u64::MAX] {
            assert_eq!(table.lookup(handle), Err(LookupError::NoCapability));
            assert_eq!(table.remove(handle), Err(LookupError::NoCapability));
        }
    }

    #[test]
    fn copies_only_get_weaker() {
        let weak = LOG.copy(Rights::WRITE, 5).unwrap();
        assert_eq!((weak.rights, weak.badge), (Rights::WRITE, 5));
        assert_eq!(weak.copy(Rights::ALL, 0), Ok(weak));
        assert_eq!(weak.copy(Rights::ALL, 6), Err(CopyError::HasBadge));

        let mut table = Table::<1>::new();
        table.insert(weak).unwrap();
        assert_eq!(table.grantable(0), Err(LookupError::MissingRight));
    }

    #[test]
    fn narrows_only_inwards() {
        let span = |first, last| Span::new(first, last).unwrap();
        let ports = Capability::new(Object::Ports(span(10, 20)));
        let some = ports.narrow(span(12, 12)).unwrap();
        assert_eq!(some.object, Object::Ports(span(12, 12)));
        assert_eq!(some.narrow(span(12, 13)), Err(CopyError::BadSpan));
        assert_eq!(ports.narrow(span(9, 10)), Err(CopyError::BadSpan));
        assert_eq!(LOG.narrow(span(1, 1)), Err(CopyError::BadSpan));
        assert_eq!(Span::new(2, 1), None);
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    const SLOTS: usize = 4;

    /// Any handle finds nothing, or exactly what is in that slot.
    #[kani::proof]
    fn lookup_finds_only_what_the_table_holds() {
        let table = Table::<SLOTS>::any();
        let handle: u64 = kani::any();
        kani::cover!(table.grantable(handle).is_ok());
        match table.lookup(handle) {
            Ok(found) => assert!(table.slots[handle as usize] == Some(found)),
            Err(_) => assert!(handle >= SLOTS as u64 || table.slots[handle as usize].is_none()),
        }
        if let Ok(found) = table.grantable(handle) {
            assert!(table.slots[handle as usize] == Some(found));
            assert!(found.rights.contains(Rights::GRANT));
        }
    }

    /// Inserting fills one empty slot and leaves the rest alone.
    #[kani::proof]
    #[kani::unwind(5)]
    fn insert_changes_one_empty_slot() {
        let mut table = Table::<SLOTS>::any();
        let before = table.slots;
        let capability: Capability = kani::any();
        let result = table.insert(capability);
        let other = kani::any_where(|&i: &usize| i < SLOTS);
        match result {
            Ok(handle) => {
                assert!(before[handle as usize].is_none());
                assert!(table.slots[handle as usize] == Some(capability));
                assert!(other as u64 == handle || table.slots[other] == before[other]);
            }
            Err(TableFull) => assert!(before[other].is_some()),
        }
    }

    #[kani::proof]
    fn remove_clears_one_slot() {
        let mut table = Table::<SLOTS>::any();
        let before = table.slots;
        let handle: u64 = kani::any();
        let result = table.remove(handle);
        let other = kani::any_where(|&i: &usize| i < SLOTS);
        if result.is_ok() && other as u64 == handle {
            assert!(table.slots[other].is_none());
        } else {
            assert!(table.slots[other] == before[other]);
        }
    }

    /// No gained rights: a copy names the same object, has no right the
    /// original lacks, and can't replace a badge.
    #[kani::proof]
    fn copy_never_gains_rights() {
        let original: Capability = kani::any();
        let (keep, badge): (Rights, u64) = (kani::any(), kani::any());
        let result = original.copy(keep, badge);
        kani::cover!(result.is_ok() && badge != 0);
        if let Ok(copy) = result {
            assert!(copy.object == original.object);
            assert!(original.rights.contains(copy.rights));
            assert!(keep.contains(copy.rights));
            assert!(original.badge == 0 || copy.badge == original.badge);
        }
    }

    /// Narrowing never reaches a port, interrupt or register the original didn't cover.
    #[kani::proof]
    fn narrow_never_reaches_further() {
        let original: Capability = kani::any();
        let to = Span::new(kani::any(), kani::any());
        kani::assume(to.is_some());
        let result = original.narrow(to.unwrap());
        kani::cover!(result.is_ok());
        let number: u32 = kani::any();
        if let Ok(narrow) = result {
            assert!(narrow.rights == original.rights && narrow.badge == original.badge);
            match (original.object, narrow.object) {
                (Object::Ports(all), Object::Ports(some))
                | (Object::Interrupts(all), Object::Interrupts(some))
                | (Object::Registers(all), Object::Registers(some))
                | (Object::Urgency(all), Object::Urgency(some)) => {
                    assert!(!some.contains(number) || all.contains(number));
                }
                _ => panic!("the kind changed"),
            }
        }
    }
}
