//! The user's own directory. Nothing here goes to other programs but grants of single
//! files.

use abi::rights;
use alloc::{string::String, vec, vec::Vec};
use picker_core::Item;
use rt::{
    Endpoint,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
};

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

pub struct Home {
    files: Files,
    top: Open,
    /// The path from there to the user's directory.
    path: String,
}

impl Home {
    /// Takes a grant, and the path of the user's directory in it. Call this only once.
    pub fn new(grant: Endpoint, path: &str, space: u64, memory: u64) -> Result<Self, Failure> {
        // SAFETY: nothing else uses the addresses, and this runs once.
        let (files, top) = unsafe { Files::connect(grant, space, memory, BUFFER) }?;
        Ok(Self {
            files,
            top,
            path: path.into(),
        })
    }

    fn path(&self, path: &str) -> Vec<u8> {
        [&self.path, "/", path].concat().into_bytes()
    }

    /// Makes a directory in the user's own one, and that one too, unless they are there.
    pub fn prepare(&mut self, directory: &str) {
        // `list` says what is wrong, if anything is.
        let _ = self.files.make_directory(self.top, self.path.as_bytes());
        let path = self.path(directory);
        let _ = self.files.make_directory(self.top, &path);
    }

    pub fn list(&mut self, directory: &str) -> Result<Vec<Item>, Failure> {
        let path = self.path(directory);
        let how = flags::READ | flags::DIRECTORY;
        let open = self.files.open(self.top, &path, how)?;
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
        let path = self.path(path);
        let status = self.files.status(self.top, &path);
        status.is_ok_and(|status| status.is_directory)
    }

    /// Makes an empty file, and returns a grant to write there and nowhere else. If there
    /// is one already, it fails, or empties it.
    pub fn make_file(
        &mut self,
        path: &str,
        replace: bool,
        and_read: bool,
    ) -> Result<Endpoint, Failure> {
        let path = self.path(path);
        let old = if replace {
            flags::TRUNCATE
        } else {
            flags::EXCLUSIVE
        };
        let how = flags::WRITE | flags::CREATE | old;
        let open = self.files.open(self.top, &path, how)?;
        let read = if and_read { rights::READ } else { 0 };
        let grant = self.files.share(open, rights::WRITE | read);
        self.files.close(open)?;
        grant
    }

    /// Returns a grant of a file that is there, to read it, and to write if that's possible
    /// and wanted.
    pub fn open_file(&mut self, path: &str, only_read: bool) -> Result<Endpoint, Failure> {
        let path = self.path(path);
        let both = (flags::READ | flags::WRITE, rights::READ | rights::WRITE);
        let read = (flags::READ, rights::READ);
        let (how, rights) = if only_read { read } else { both };
        let (open, rights) = match self.files.open(self.top, &path, how) {
            Err(Failure::NotAllowed) if !only_read => {
                (self.files.open(self.top, &path, read.0)?, read.1)
            }
            other => (other?, rights),
        };
        let grant = self.files.share(open, rights);
        self.files.close(open)?;
        grant
    }
}
