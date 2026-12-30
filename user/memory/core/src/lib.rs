//! Who has which piece of memory. The service around this has the pieces themselves.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;

/// Accounts that can be open at once. The kernel has room for 512 threads.
pub const ACCOUNTS: usize = 512;

/// Why someone gets no memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// There isn't any, or the account can't have more.
    NothingLeft,
    /// There is no such account, or it isn't theirs.
    NotAllowed,
}

/// Names an account. Another one that takes its place later has another name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name(u64);

impl Name {
    fn new(place: usize, generation: u32) -> Self {
        Self(u64::from(generation) << 16 | place as u64)
    }

    pub const fn from_number(number: u64) -> Self {
        Self(number)
    }

    /// Less than 2^48.
    pub const fn number(self) -> u64 {
        self.0
    }

    fn place(self) -> usize {
        (self.0 & 0xffff) as usize
    }
}

/// Who opened an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    /// Whoever looks after the whole computer.
    Root,
    Account(Name),
}

#[derive(Clone, Copy)]
struct Account {
    name: Name,
    opener: Opener,
    /// In pieces, as everything here. Counts those that it opened too.
    used: u32,
    limit: u32,
}

/// A piece of memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    /// The number of the next free one, plus one, or zero.
    Free {
        next: u32,
    },
    Used {
        account: u16,
        mark: u32,
    },
    /// Its account is gone, but someone else still uses it.
    Left,
}

/// `PIECES` is how many it can look after at most.
pub struct Pool<const PIECES: usize> {
    pieces: [Piece; PIECES],
    count: usize,
    /// The first free one, plus one, or zero.
    first: u32,
    free: u32,
    left: u32,
    accounts: [Option<Account>; ACCOUNTS],
    generation: u32,
    /// How many are only for accounts that the root opened.
    reserve: u32,
}

/// What [`Pool::usage`] says, in pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub total: u32,
    pub free: u32,
    pub own: u32,
    pub available: u32,
}

impl<const PIECES: usize> Pool<PIECES> {
    pub const fn new() -> Self {
        Self {
            pieces: [Piece::Free { next: 0 }; PIECES],
            count: 0,
            first: 0,
            free: 0,
            left: 0,
            accounts: [None; ACCOUNTS],
            generation: 0,
            reserve: 0,
        }
    }

    /// Adds one more piece, which gets the next number. Fails if there is no room.
    pub fn add(&mut self) -> Option<usize> {
        let number = self.count;
        if number == PIECES {
            return None;
        }
        self.count += 1;
        self.put_back(number);
        Some(number)
    }

    /// Keeps that many for accounts that the root opened.
    pub fn set_reserve(&mut self, pieces: u32) {
        self.reserve = pieces;
    }

    fn put_back(&mut self, number: usize) {
        self.pieces[number] = Piece::Free { next: self.first };
        self.first = number as u32 + 1;
        self.free += 1;
    }

    fn account(&self, name: Name) -> Option<&Account> {
        let account = self.accounts.get(name.place())?.as_ref();
        account.filter(|account| account.name == name)
    }

    /// An account and all those above it.
    fn above(&self, name: Name) -> impl Iterator<Item = &Account> {
        core::iter::successors(self.account(name), |account| match account.opener {
            Opener::Root => None,
            Opener::Account(opener) => self.account(opener),
        })
    }

    /// Changes how much an account and all those above it have.
    fn charge(&mut self, name: Name, change: impl Fn(u32) -> u32) {
        let mut next = Some(name);
        while let Some(name) = next {
            let Some(account) = &mut self.accounts[name.place()] else {
                return;
            };
            account.used = change(account.used);
            next = match account.opener {
                Opener::Root => None,
                Opener::Account(opener) => Some(opener),
            };
        }
    }

    /// How much more an account can have. None if there is no such account.
    fn available(&self, name: Name) -> Option<u32> {
        let kept = match self.account(name)?.opener {
            Opener::Root => 0,
            Opener::Account(_) => self.reserve,
        };
        let limits = self.above(name).map(|a| a.limit.saturating_sub(a.used));
        limits.chain([self.free.saturating_sub(kept)]).min()
    }

    /// Finds a piece for an account, and returns its number. `clear` gets a piece ready to
    /// be used again, and says whether that worked.
    pub fn take(
        &mut self,
        name: Name,
        mark: u32,
        clear: impl FnMut(usize) -> bool,
    ) -> Result<usize, Refusal> {
        if self.available(name).ok_or(Refusal::NotAllowed)? == 0 {
            self.look_again(clear);
            if self.available(name) == Some(0) {
                return Err(Refusal::NothingLeft);
            }
        }
        let number = self.first.checked_sub(1).ok_or(Refusal::NothingLeft)? as usize;
        let Piece::Free { next } = self.pieces[number] else {
            return Err(Refusal::NothingLeft);
        };
        self.first = next;
        self.free -= 1;
        self.pieces[number] = Piece::Used {
            account: name.place() as u16,
            mark,
        };
        self.charge(name, |used| used + 1);
        Ok(number)
    }

    /// Takes back all pieces with a mark. Returns how many are still used, which stay with
    /// the account.
    pub fn give_back(
        &mut self,
        name: Name,
        mark: u32,
        mut clear: impl FnMut(usize) -> bool,
    ) -> Result<u32, Refusal> {
        self.account(name).ok_or(Refusal::NotAllowed)?;
        let account = name.place() as u16;
        let mut stay = 0;
        for number in 0..self.count {
            if self.pieces[number] != (Piece::Used { account, mark }) {
                continue;
            }
            if clear(number) {
                self.put_back(number);
                self.charge(name, |used| used - 1);
            } else {
                stay += 1;
            }
        }
        Ok(stay)
    }

    /// Opens an account. `limit` counts pieces.
    pub fn open(&mut self, opener: Opener, limit: u32) -> Result<Name, Refusal> {
        if let Opener::Account(name) = opener
            && self.account(name).is_none()
        {
            return Err(Refusal::NotAllowed);
        }
        let place = self.accounts.iter().position(Option::is_none);
        let place = place.ok_or(Refusal::NothingLeft)?;
        self.generation = self.generation.wrapping_add(1);
        let name = Name::new(place, self.generation);
        self.accounts[place] = Some(Account {
            name,
            opener,
            used: 0,
            limit,
        });
        Ok(name)
    }

    /// Who opened an account. None if there is no such account.
    pub fn opener(&self, name: Name) -> Option<Opener> {
        self.account(name).map(|account| account.opener)
    }

    /// Ends an account and those opened with it. Only its opener can. Returns how many of
    /// its pieces are still used by others.
    pub fn end(
        &mut self,
        opener: Opener,
        name: Name,
        mut clear: impl FnMut(usize) -> bool,
    ) -> Result<u32, Refusal> {
        let account = self.account(name).ok_or(Refusal::NotAllowed)?;
        if account.opener != opener {
            return Err(Refusal::NotAllowed);
        }
        let ends = self.accounts.map(|account| {
            account.is_some_and(|account| self.above(account.name).any(|a| a.name == name))
        });
        let used = account.used;
        if let Opener::Account(opener) = opener {
            self.charge(opener, |all| all - used);
        }
        for piece in &mut self.pieces[..self.count] {
            if let Piece::Used { account, .. } = *piece
                && ends[usize::from(account)]
            {
                *piece = Piece::Left;
                self.left += 1;
            }
        }
        for (account, ends) in self.accounts.iter_mut().zip(ends) {
            if ends {
                *account = None;
            }
        }
        let before = self.left - used;
        self.look_again(&mut clear);
        Ok(self.left.saturating_sub(before))
    }

    /// Takes back what accounts left behind that are gone. Returns how many pieces are still
    /// used.
    pub fn settle(&mut self, clear: impl FnMut(usize) -> bool) -> u32 {
        self.look_again(clear);
        self.left
    }

    fn look_again(&mut self, mut clear: impl FnMut(usize) -> bool) {
        // One piece can use another, like a space the frames that are mapped in it. So
        // again, until nothing changes.
        let mut before = 0;
        while self.left != before && self.left > 0 {
            before = self.left;
            for number in 0..self.count {
                if self.pieces[number] == Piece::Left && clear(number) {
                    self.put_back(number);
                    self.left -= 1;
                }
            }
        }
    }

    /// How many pieces an account has itself, without those opened with it. None if there is
    /// no such account.
    pub fn held(&self, name: Name) -> Option<u32> {
        self.account(name)?;
        let place = name.place();
        let is_its = |piece: &&Piece| matches!(piece, Piece::Used { account, .. } if usize::from(*account) == place);
        Some(self.pieces[..self.count].iter().filter(is_its).count() as u32)
    }

    pub fn usage(
        &mut self,
        name: Name,
        clear: impl FnMut(usize) -> bool,
    ) -> Result<Usage, Refusal> {
        self.look_again(clear);
        let account = self.account(name).ok_or(Refusal::NotAllowed)?;
        Ok(Usage {
            total: self.count as u32,
            free: self.free,
            own: account.used,
            available: self.available(name).unwrap_or(0),
        })
    }
}

impl<const PIECES: usize> Default for Pool<PIECES> {
    fn default() -> Self {
        Self::new()
    }
}
