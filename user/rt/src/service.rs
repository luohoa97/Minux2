//! What init gives every program it starts.

use crate::{Endpoint, Notification};
use abi::Error;

/// Finds the services this program may use. See [`crate::names`].
pub const NAMES: Endpoint = Endpoint(0);
/// Tells init that this program is ready for calls.
pub const READY: Notification = Notification(1);
/// Where this program receives calls, if it is a service.
pub const CALLS: Endpoint = Endpoint(2);
/// The handle of the first extra that init's service list grants. The others
/// follow in order.
pub const EXTRAS: u64 = 3;

pub fn ready() -> Result<(), Error> {
    READY.notify()
}
