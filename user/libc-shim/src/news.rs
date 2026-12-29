//! One notification for everything that this program can wait for, with a bit for each
//! kind. After a wait, a program looks at everything again, so it doesn't matter who
//! takes which bits.

use crate::{Local, heap};
use abi::{Error, kind};
use core::num::NonZeroU32;
use rt::{Notification, object::make, sleep};

// The first two bits belong to `rt::terminal`.
/// A thread of this program ended.
pub const THREAD_ENDED: u64 = 1 << 4;
/// Something changed for a stream to another computer.
pub const NETWORK: u64 = 1 << 5;
/// The compositor sent something.
pub const COMPOSITOR: u64 = 1 << 6;
/// A thread of this program wants the first one to do something.
pub const FIRST_NEEDED: u64 = 1 << 7;

static NEWS: Local<Option<Notification>> = Local::new(None);

/// The notification, which the first call makes.
pub fn notification() -> Result<Notification, Error> {
    NEWS.with(|news| match *news {
        Some(news) => Ok(news),
        None => {
            let (_, memory) = heap::source();
            Ok(*news.insert(Notification(make(memory, kind::NOTIFICATION)?)))
        }
    })
}

/// Waits until something happens, or for this many milliseconds. All waiting goes through
/// here, except for that of a program that others connect to.
pub fn wait(limit: u64) {
    let short = u32::try_from(limit).unwrap_or(u32::MAX);
    let news = NEWS.with(|news| *news);
    let (Some(news), Some(short)) = (news, NonZeroU32::new(short)) else {
        return sleep(limit);
    };
    match news.wait_for(short) {
        Ok(_) | Err(Error::TimedOut) => {}
        // It can't be, but then this must not spin.
        Err(_) => sleep(short.get().into()),
    }
}
