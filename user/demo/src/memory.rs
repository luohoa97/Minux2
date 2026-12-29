//! A client of the memory service.

use crate::LOG;
use abi::{Error, kind};
use rt::{
    object::{delete, make},
    pool::{Account, FOREVER, NO_LIMIT, USABLE},
    shell::POOL,
    start::capability,
};

/// Marks memory that goes back early.
const MARK: u64 = 7;

/// Takes as much as this account can have, and says how many pieces that was.
fn take_all(account: Account, mark: u64) -> Option<u64> {
    let mut taken = 0;
    loop {
        match account.take(mark) {
            Ok(region) => delete(region).ok()?,
            Err(Error::OutOfMemory) => return Some(taken),
            Err(_) => return None,
        }
        taken += 1;
    }
}

pub fn use_everything() -> Option<()> {
    let own = Account(capability(POOL).ok()?);
    let before = own.usage().ok()?;

    // A limit counts everything below it.
    let limited = own.open(4 * USABLE).ok()?;
    let inner = limited.account.open(NO_LIMIT).ok()?;
    let region = inner.account.take(FOREVER).ok()?;
    let counts = (0..USABLE + 1).take_while(|_| make(region, kind::FRAME).and_then(delete).is_ok());
    if counts.count() as u64 != USABLE {
        return None;
    }
    let taken = (
        take_all(limited.account, MARK)?,
        take_all(inner.account, MARK)?,
    );
    limited.account.give_back(MARK).ok()?;
    let again = take_all(inner.account, MARK)?;
    if (taken, again) != ((3, 0), 3) {
        return None;
    }
    // Only whoever opened an account can end it.
    if inner.account.end(limited.number).is_ok() || own.end(inner.number).is_ok() {
        return None;
    }
    own.end(limited.number).ok()?;
    let is_over = inner.account.take(FOREVER).is_err() && make(region, kind::FRAME).is_err();
    if !is_over || own.usage().ok()?.free != before.free {
        return None;
    }
    delete(region).ok()?;
    LOG.line(format_args!("demo: limits hold, and all of it came back"))
        .ok()?;

    // All limits together can be more than there is.
    let greedy = own.open(NO_LIMIT).ok()?;
    take_all(greedy.account, FOREVER)?;
    let left = own.usage().ok()?.free;
    let for_services = own.take(MARK).ok()?;
    delete(for_services).ok()?;
    own.end(greedy.number).ok()?;
    own.give_back(MARK).ok()?;
    if left == 0 || own.usage().ok()?.free != before.free {
        return None;
    }
    LOG.line(format_args!(
        "demo: one program took everything, and there was still some for services"
    ))
    .ok()
}
