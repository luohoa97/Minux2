//! Capabilities: the only way a program can name anything outside itself.

use crate::ipc::{EndpointId, NotificationId, Notifier, Receiver, Sender, Waiter};

/// Something a capability can refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Object {
    /// The kernel's own log.
    Log,
    Endpoint(EndpointId),
    Notification(NotificationId),
}

/// A set of things a capability allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Rights(u8);

impl Rights {
    pub const NONE: Self = Self(0);
    pub const WRITE: Self = Self(1 << 0);
    /// Call an endpoint or notify a notification.
    pub const SEND: Self = Self(1 << 1);
    /// Receive calls from an endpoint or wait for a notification.
    pub const RECV: Self = Self(1 << 2);

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Capability {
    pub object: Object,
    pub rights: Rights,
    /// Set by whoever hands the capability out, and never by its holder. A
    /// server sees the badge of each caller, and a notification collects the
    /// bits of the badges that notified it.
    pub badge: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LookupError {
    /// Nothing there, or an object of the wrong kind.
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

    /// Adds a capability in the first empty slot and returns its handle.
    pub fn insert(&mut self, capability: Capability) -> Result<u64, TableFull> {
        let slot = self.slots.iter().position(Option::is_none);
        let slot = slot.ok_or(TableFull)?;
        self.slots[slot] = Some(capability);
        Ok(slot as u64)
    }

    /// Finds the capability a handle names, if it has all the `needed` rights.
    pub fn lookup(&self, handle: u64, needed: Rights) -> Result<Capability, LookupError> {
        let slot = usize::try_from(handle)
            .ok()
            .and_then(|index| self.slots.get(index));
        let capability =
            (*slot.ok_or(LookupError::NoCapability)?).ok_or(LookupError::NoCapability)?;
        if capability.rights.contains(needed) {
            Ok(capability)
        } else {
            Err(LookupError::MissingRight)
        }
    }

    /// The right to call the endpoint a handle names.
    pub fn sender(&self, handle: u64) -> Result<Sender, LookupError> {
        let capability = self.lookup(handle, Rights::SEND)?;
        match capability.object {
            Object::Endpoint(endpoint) => Ok(Sender::new(endpoint, capability.badge)),
            _ => Err(LookupError::NoCapability),
        }
    }

    /// The right to receive from the endpoint a handle names.
    pub fn receiver(&self, handle: u64) -> Result<Receiver, LookupError> {
        match self.lookup(handle, Rights::RECV)?.object {
            Object::Endpoint(endpoint) => Ok(Receiver::new(endpoint)),
            _ => Err(LookupError::NoCapability),
        }
    }

    /// The right to notify the notification a handle names.
    pub fn notifier(&self, handle: u64) -> Result<Notifier, LookupError> {
        let capability = self.lookup(handle, Rights::SEND)?;
        match capability.object {
            Object::Notification(id) => Ok(Notifier::new(id, capability.badge)),
            _ => Err(LookupError::NoCapability),
        }
    }

    /// The right to wait for the notification a handle names.
    pub fn waiter(&self, handle: u64) -> Result<Waiter, LookupError> {
        match self.lookup(handle, Rights::RECV)?.object {
            Object::Notification(id) => Ok(Waiter::new(id)),
            _ => Err(LookupError::NoCapability),
        }
    }

    /// Every endpoint this table can receive from.
    pub fn receivable(&self) -> impl Iterator<Item = EndpointId> {
        self.slots.iter().flatten().filter_map(|c| match c.object {
            Object::Endpoint(id) if c.rights.contains(Rights::RECV) => Some(id),
            _ => None,
        })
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

    const LOG: Capability = Capability {
        object: Object::Log,
        rights: Rights::WRITE,
        badge: 0,
    };

    #[test]
    fn finds_only_inserted_capabilities() {
        let mut table = Table::<2>::new();
        assert_eq!(
            table.lookup(0, Rights::NONE),
            Err(LookupError::NoCapability)
        );
        assert_eq!(table.insert(LOG), Ok(0));
        assert_eq!(table.lookup(0, Rights::WRITE), Ok(LOG));
        for handle in [1, 2, u64::MAX] {
            assert_eq!(
                table.lookup(handle, Rights::NONE),
                Err(LookupError::NoCapability)
            );
        }
    }

    #[test]
    fn checks_rights_and_space() {
        let mut table = Table::<1>::new();
        let weak = Capability {
            rights: Rights::NONE,
            ..LOG
        };
        assert_eq!(table.insert(weak), Ok(0));
        assert_eq!(
            table.lookup(0, Rights::WRITE),
            Err(LookupError::MissingRight)
        );
        assert_eq!(table.insert(LOG), Err(TableFull));
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    const SLOTS: usize = 4;

    /// No forged capabilities: whatever number a program passes, it gets
    /// nothing, or exactly the capability in that slot of its own table with
    /// all the rights it needs.
    #[kani::proof]
    fn lookup_finds_only_what_the_table_holds() {
        let table = Table::<SLOTS> { slots: kani::any() };
        let handle: u64 = kani::any();
        let needed: Rights = kani::any();
        let result = table.lookup(handle, needed);

        kani::cover!(result.is_ok());
        kani::cover!(result == Err(LookupError::MissingRight));
        match result {
            Ok(found) => {
                assert!(handle < SLOTS as u64);
                assert!(table.slots[handle as usize] == Some(found));
                assert!(found.rights.contains(needed));
            }
            Err(LookupError::NoCapability) => {
                assert!(handle >= SLOTS as u64 || table.slots[handle as usize].is_none());
            }
            Err(LookupError::MissingRight) => {
                assert!(
                    !table.slots[handle as usize]
                        .unwrap()
                        .rights
                        .contains(needed)
                );
            }
        }
    }

    /// Inserting fills one empty slot and leaves the rest alone.
    #[kani::proof]
    #[kani::unwind(5)]
    fn insert_changes_one_empty_slot() {
        let before: [Option<Capability>; SLOTS] = kani::any();
        let mut table = Table::<SLOTS> { slots: before };
        let capability: Capability = kani::any();
        let result = table.insert(capability);
        let other: usize = kani::any_where(|&i: &usize| i < SLOTS);
        match result {
            Ok(handle) => {
                assert!(before[handle as usize].is_none());
                assert!(table.slots[handle as usize] == Some(capability));
                assert!(other as u64 == handle || table.slots[other] == before[other]);
            }
            Err(TableFull) => assert!(before[other].is_some()),
        }
    }

    /// A handle gives the right to use an endpoint or notification only if the
    /// table holds that very object with that very right. The badge comes from
    /// the capability, not from the program.
    #[kani::proof]
    fn ipc_rights_come_from_the_table() {
        let table = Table::<SLOTS> { slots: kani::any() };
        let handle: u64 = kani::any();
        let held = |object: Object, right: Rights, badge: Option<u64>| {
            table.slots[handle as usize].is_some_and(|c| {
                c.object == object && c.rights.contains(right) && badge.is_none_or(|b| b == c.badge)
            })
        };
        if let Ok(sender) = table.sender(handle) {
            let object = Object::Endpoint(sender.endpoint());
            assert!(held(object, Rights::SEND, Some(sender.badge())));
        }
        if let Ok(receiver) = table.receiver(handle) {
            let object = Object::Endpoint(receiver.endpoint());
            assert!(held(object, Rights::RECV, None));
        }
        if let Ok(notifier) = table.notifier(handle) {
            let object = Object::Notification(notifier.notification());
            assert!(held(object, Rights::SEND, Some(notifier.badge())));
        }
        if let Ok(waiter) = table.waiter(handle) {
            let object = Object::Notification(waiter.notification());
            assert!(held(object, Rights::RECV, None));
        }
        kani::cover!(table.sender(handle).is_ok());
        kani::cover!(table.waiter(handle).is_ok());
    }
}
