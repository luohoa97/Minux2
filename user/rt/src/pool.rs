//! Memory on demand. One service has all memory that isn't set aside for something, and
//! programs ask it for more while they run.
//!
//! A program needs a capability for that, which stands for its account. Memory comes in
//! pieces of [`USABLE`] frames, each a region of untyped memory of its own, so that each
//! can go back on its own. The program that opens an account for another one can end it,
//! and gets nothing of what is in there. That also ends the program, and all accounts
//! that were opened with this one.
//!
//! An account can have a limit, and what others take whose accounts were opened with it
//! counts too. All limits together can be more than there is. Then there can be nothing
//! left, and [`Account::take`] fails with [`Error::OutOfMemory`]. Nobody else has to end
//! for that. The accounts of services, which init opens, can also use a small reserve that
//! all others leave alone.

use crate::{
    Endpoint, Extra, Message,
    object::{Source, delete},
};
use abi::{Error, kind};
use core::num::NonZeroU32;

/// How many frames one piece of memory takes altogether.
pub const PIECE: u64 = 128;
/// How many of them the program can use. One is for the region itself, and one for the
/// region around it, which only the pool has.
pub const USABLE: u64 = PIECE - 2;

/// Asks for a piece. The first word is a mark that the program chooses. The answer has
/// the region.
pub const TAKE: u64 = 1;
/// Gives all pieces with a mark back.
pub const GIVE_BACK: u64 = 2;
/// Opens another account. The first word is its limit in frames, or [`NO_LIMIT`]. The
/// answer has a capability to it, and the first word is its number.
pub const OPEN: u64 = 3;
/// Ends the account with the number in the first word.
pub const END: u64 = 4;
/// Only for init: takes back what ended accounts left behind. The answer says if something
/// still uses any of that.
pub const SETTLE: u64 = 6;
/// Says how much memory there is. See [`Usage`].
pub const USAGE: u64 = 5;
/// Asks for a capability that can end the account with the number in the first word, and
/// nothing else. See [`Ender`].
pub const ENDER_OF: u64 = 7;

/// Asks for a capability that can see how much the account with the number in the first word
/// has, and nothing else. With [`OWN`], that's the caller's. See [`Viewer`].
pub const VIEWER_OF: u64 = 8;

/// The caller's own account, for [`VIEWER_OF`].
pub const OWN: u64 = u64::MAX;
pub const NO_LIMIT: u64 = u64::MAX;

/// Labels of answers.
pub const OK: u64 = 0;
pub const NOTHING_LEFT: u64 = 1;
/// Something still uses the memory. The pool takes it back as soon as that's over.
pub const STILL_USED: u64 = 2;
pub const REFUSED: u64 = 3;

/// Init's badge.
pub const ROOT: u64 = u64::MAX;
/// All badges of accounts have this bit. Init's badges for clients are small numbers.
pub const ACCOUNT: u64 = 1 << 62;
/// The same for those that can only end an account. No badge has two of these.
pub const ENDER: u64 = 1 << 61;
/// The same for those that can only see how much an account has.
pub const VIEWER: u64 = 1 << 60;

/// The mark of what a program keeps until it ends.
pub const FOREVER: u64 = 0;

/// What the pool says about all memory, in frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    /// All that the pool looks after.
    pub total: u64,
    pub free: u64,
    /// What this account has, together with those opened with it.
    pub own: u64,
    /// What this account can still take.
    pub available: u64,
}

/// An account in the pool, by a capability to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account(pub u64);

/// An account that this program opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    pub account: Account,
    /// Only whoever opened it can use this.
    pub number: u64,
}

/// Ends one account, and with it the programs that have it. That's all it can do, so an
/// account's opener can hand it to a program that should end only this one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ender(pub u64);

impl Ender {
    /// Fails with [`Error::BadArgument`] if the account has ended before.
    pub fn end(self) -> Result<(), Error> {
        match Account(self.0).ask(END, 0, None) {
            // What others still use comes back later, but the programs are gone.
            Ok(_) | Err(Error::InUse) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// Sees how much memory one account has, and can't do anything with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewer(pub u64);

impl Viewer {
    /// In frames, without what accounts have that were opened with this one. Fails with
    /// [`Error::BadArgument`] if the account has ended.
    pub fn held(self) -> Result<u64, Error> {
        let ([held, ..], _) = Account(self.0).ask(USAGE, 0, None)?;
        Ok(held)
    }
}

impl Account {
    fn ask(
        self,
        label: u64,
        word: u64,
        limit: Option<NonZeroU32>,
    ) -> Result<([u64; 4], Option<u64>), Error> {
        let request = Message {
            label,
            words: [word, 0, 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let endpoint = Endpoint(self.0);
        let reply = match limit {
            Some(limit) => endpoint.call_with_for(request, extra, limit)?,
            None => endpoint.call_with(request, extra)?,
        };
        match reply.message.label {
            OK => Ok((reply.message.words, reply.capability)),
            NOTHING_LEFT => Err(Error::OutOfMemory),
            STILL_USED => Err(Error::InUse),
            _ => Err(Error::BadArgument),
        }
    }

    /// Gets a region of [`USABLE`] frames.
    pub fn take(self, mark: u64) -> Result<u64, Error> {
        let (_, region) = self.ask(TAKE, mark, None)?;
        // There was no free handle for it.
        region.ok_or(Error::TableFull)
    }

    /// Gives back everything with this mark. Unmap it first: with [`Error::InUse`], the
    /// pool only gets it when this program ends, or if it tries again.
    pub fn give_back(self, mark: u64) -> Result<(), Error> {
        self.ask(GIVE_BACK, mark, None).map(|_| ())
    }

    pub fn open(self, limit: u64) -> Result<Opened, Error> {
        self.open_within(limit, None)
    }

    pub fn open_within(self, limit: u64, within: Option<NonZeroU32>) -> Result<Opened, Error> {
        let ([number, ..], account) = self.ask(OPEN, limit, within)?;
        let account = Account(account.ok_or(Error::TableFull)?);
        Ok(Opened { account, number })
    }

    /// Ends an account that this one opened, and all programs whose memory it is. With
    /// [`Error::InUse`], another program still uses some of it, and the pool takes that
    /// back later.
    pub fn end(self, number: u64) -> Result<(), Error> {
        self.end_within(number, None)
    }

    pub fn end_within(self, number: u64, within: Option<NonZeroU32>) -> Result<(), Error> {
        self.ask(END, number, within).map(|_| ())
    }

    /// Makes a capability that can only end an account which this one opened.
    pub fn ender_of(self, number: u64) -> Result<Ender, Error> {
        let (_, ender) = self.ask(ENDER_OF, number, None)?;
        ender.map(Ender).ok_or(Error::TableFull)
    }

    /// Makes a capability that can only see how much an account has, which this one opened,
    /// or this one itself with [`OWN`].
    pub fn viewer_of(self, number: u64) -> Result<Viewer, Error> {
        let (_, viewer) = self.ask(VIEWER_OF, number, None)?;
        viewer.map(Viewer).ok_or(Error::TableFull)
    }

    /// See [`SETTLE`].
    pub fn settle_within(self, within: NonZeroU32) -> Result<(), Error> {
        self.ask(SETTLE, 0, Some(within)).map(|_| ())
    }

    pub fn usage(self) -> Result<Usage, Error> {
        let ([total, free, own, available], _) = self.ask(USAGE, 0, None)?;
        Ok(Usage {
            total,
            free,
            own,
            available,
        })
    }
}

/// Memory from an account, a piece at a time. What it makes stays until the account ends.
/// Drop this once nothing more is needed.
pub struct Supply {
    pub account: Account,
    /// The piece that it takes from, or [`abi::NO_CAPABILITY`].
    region: core::cell::Cell<u64>,
}

impl Supply {
    pub const fn new(account: Account) -> Self {
        Self::starting_with(account, abi::NO_CAPABILITY)
    }

    /// The same, but it uses up this region first, and deletes the handle then.
    pub const fn starting_with(account: Account, region: u64) -> Self {
        Self {
            account,
            region: core::cell::Cell::new(region),
        }
    }
}

impl Source for &Supply {
    fn retype(self, kind: u64, frames: u64) -> Result<u64, Error> {
        let region = self.region.get();
        if region != abi::NO_CAPABILITY {
            match region.retype(kind, frames) {
                Err(Error::OutOfMemory) => {}
                result => return result,
            }
        }
        if kind == kind::UNTYPED && frames > USABLE {
            return Err(Error::OutOfMemory);
        }
        let new = self.account.take(FOREVER)?;
        self.region.set(new);
        if region != abi::NO_CAPABILITY {
            delete(region)?;
        }
        new.retype(kind, frames)
    }
}

impl Drop for Supply {
    fn drop(&mut self) {
        // The memory stays, but nothing more comes from it.
        let _ = delete(self.region.get());
    }
}
