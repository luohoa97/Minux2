//! The user's own directory. Nothing here goes to other programs but grants of single
//! files, or of a directory that the user picked for one.

use abi::rights;
use alloc::{vec, vec::Vec};
use picker_core::Item;
use rt::{
    Endpoint,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
    object::delete,
};

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

/// What happens to a file that is there already when something gets saved.
pub enum Old {
    /// Nothing, because saving fails.
    Refuse,
    Empty,
    /// The program can change it.
    Keep,
}

pub struct Home {
    files: Files,
    top: Open,
}

impl Home {
    /// Takes a grant of it. Call this only once.
    pub fn new(grant: Endpoint, space: u64, memory: u64) -> Result<Self, Failure> {
        // SAFETY: nothing else uses the addresses, and this runs once.
        let (files, top) = unsafe { Files::connect(grant, space, memory, BUFFER) }?;
        Ok(Self { files, top })
    }

    /// Makes a directory in there, unless there is one.
    pub fn prepare(&mut self, directory: &str) {
        // `list` says what is wrong, if anything is.
        let _ = self.files.make_directory(self.top, directory.as_bytes());
    }

    pub fn list(&mut self, directory: &str) -> Result<Vec<Item>, Failure> {
        let how = flags::READ | flags::DIRECTORY;
        let open = self.files.open(self.top, directory.as_bytes(), how)?;
        let result = self.list_open(open);
        self.files.close(open)?;
        result
    }

    fn list_open(&mut self, directory: Open) -> Result<Vec<Item>, Failure> {
        let mut items = Vec::new();
        let mut room = vec![0; 16 * entry::size(MAX_NAME)];
        let mut place = 0;
        loop {
            let mut any = false;
            for found in self.files.list(directory, place, &mut room)? {
                any = true;
                place = found.place;
                // Nobody could type the others.
                if let Ok(name) = str::from_utf8(found.name) {
                    items.push(Item {
                        name: name.into(),
                        is_directory: found.is_directory,
                    });
                }
            }
            if !any {
                return Ok(items);
            }
        }
    }

    pub fn is_directory(&mut self, path: &str) -> bool {
        let status = self.files.status(self.top, path.as_bytes());
        status.is_ok_and(|status| status.is_directory)
    }

    /// Makes an empty file, unless there is one already, and returns a grant to write there
    /// and nowhere else.
    pub fn make_file(&mut self, path: &str, old: Old, and_read: bool) -> Result<Endpoint, Failure> {
        let old = match old {
            Old::Refuse => flags::EXCLUSIVE,
            Old::Empty => flags::TRUNCATE,
            Old::Keep => 0,
        };
        // A grant can't have more rights than what it's made from.
        let (read, rights) = match and_read {
            true => (flags::READ, rights::READ | rights::WRITE),
            false => (0, rights::WRITE),
        };
        let how = flags::WRITE | flags::CREATE | read | old;
        let open = self.files.open(self.top, path.as_bytes(), how)?;
        let grant = self.files.share(open, rights);
        self.files.close(open)?;
        grant
    }

    /// Returns a grant of a file that is there, to read it, and to write if that's possible
    /// and wanted.
    pub fn open_file(&mut self, path: &str, only_read: bool) -> Result<Endpoint, Failure> {
        self.open(path, only_read, 0)
    }

    /// The same for a directory and everything in it.
    pub fn open_directory(&mut self, path: &str, only_read: bool) -> Result<Endpoint, Failure> {
        self.open(path, only_read, flags::DIRECTORY)
    }

    fn open(&mut self, path: &str, only_read: bool, kind: u64) -> Result<Endpoint, Failure> {
        let both = (flags::READ | flags::WRITE, rights::READ | rights::WRITE);
        let read = (flags::READ, rights::READ);
        let (how, rights) = if only_read { read } else { both };
        let (open, rights) = match self.files.open(self.top, path.as_bytes(), how | kind) {
            Err(Failure::NotAllowed) if !only_read => (
                self.files.open(self.top, path.as_bytes(), read.0 | kind)?,
                read.1,
            ),
            other => (other?, rights),
        };
        let grant = self.files.share(open, rights);
        self.files.close(open)?;
        grant
    }

    /// Makes two grants of what another program handed over, one with all rights that it has
    /// there and one only to read, if it's really what is at this path.
    pub fn check_and_share(
        &mut self,
        grant: Endpoint,
        path: &str,
    ) -> Result<(Endpoint, Endpoint), Failure> {
        let open = self.files.adopt_from_anyone(grant)?;
        let result = self.share_if_at(open, path);
        self.files.close(open)?;
        result
    }

    fn share_if_at(&mut self, open: Open, path: &str) -> Result<(Endpoint, Endpoint), Failure> {
        let given = self.files.status(open, b"")?;
        let there = self.files.status(self.top, path.as_bytes())?;
        if given.number != there.number || given.rights & rights::READ == 0 {
            return Err(Failure::NotAllowed);
        }
        // The service leaves out what `open` can't do.
        let all = self.files.share(open, rights::READ | rights::WRITE)?;
        match self.files.share(open, rights::READ) {
            Ok(read) => Ok((all, read)),
            Err(why) => {
                let _ = delete(all.0);
                Err(why)
            }
        }
    }
}
