//! The answers that the user gave, as files in a directory that no other program has. In there,
//! each user has one, by their number, which nobody gets again after them.

use alloc::{string::String, vec, vec::Vec};
use permissions_core::Record;
use rt::{
    Endpoint,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
    permissions::MAX_TEXT,
};

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

/// An answer has this name until all of it is there.
const NEW: &[u8] = b"new";

pub struct Answers {
    files: Files,
    top: Open,
}

impl Answers {
    /// Takes a grant of the directory for all users. Call this only once.
    pub fn new(grant: Endpoint, user: &str, space: u64, memory: u64) -> Result<Self, Failure> {
        // SAFETY: nothing else uses the addresses, and this runs once.
        let (mut files, all) = unsafe { Files::connect(grant, space, memory, BUFFER) }?;
        match files.make_directory(all, user.as_bytes()) {
            Ok(()) | Err(Failure::Exists) => {}
            Err(why) => return Err(why),
        }
        let how = flags::READ | flags::WRITE | flags::DIRECTORY;
        let top = files.open(all, user.as_bytes(), how)?;
        Ok(Self { files, top })
    }

    /// The answer to the question with this id.
    pub fn find(&mut self, id: &str) -> Option<Record> {
        let open = self.files.open(self.top, id.as_bytes(), flags::READ).ok()?;
        // The question, the answer and the end.
        let mut text = vec![0; MAX_TEXT + 64];
        let length = self.files.read(open, 0, &mut text);
        let _ = self.files.close(open);
        text.truncate(length.ok()?);
        Record::parse(id, str::from_utf8(&text).ok()?)
    }

    /// Forgets what the user said about another file that was there before, or about the same
    /// one when it wanted something else.
    pub fn keep(&mut self, record: &Record) -> Result<(), Failure> {
        self.remove(|old| {
            let (old, new) = (&old.question, &record.question);
            old.name == new.name && old.path == new.path
        })?;
        let how = flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let open = self.files.open(self.top, NEW, how)?;
        let text = record.text();
        let result = self.files.write(open, 0, text.as_bytes());
        self.files.close(open)?;
        if result?.0 < text.len() {
            return Err(Failure::NoSpace);
        }
        let name = record.question.id.as_bytes();
        self.files.rename((self.top, NEW), (self.top, name))?;
        self.files.save(self.top)
    }

    pub fn all(&mut self) -> Result<Vec<Record>, Failure> {
        let mut names: Vec<String> = Vec::new();
        let mut room = vec![0; 16 * entry::size(MAX_NAME)];
        let mut place = 0;
        loop {
            let mut any = false;
            for found in self.files.list(self.top, place, &mut room)? {
                any = true;
                place = found.place;
                names.extend(str::from_utf8(found.name).map(String::from));
            }
            if !any {
                break;
            }
        }
        Ok(names.iter().filter_map(|name| self.find(name)).collect())
    }

    /// Returns how many answers about programs with this name there were.
    pub fn forget(&mut self, name: &str) -> Result<u64, Failure> {
        let count = self.remove(|record| record.question.name == name)?;
        self.files.save(self.top)?;
        Ok(count)
    }

    fn remove(&mut self, is_meant: impl Fn(&Record) -> bool) -> Result<u64, Failure> {
        let mut count = 0;
        for record in self.all()?.iter().filter(|record| is_meant(record)) {
            let name = record.question.id.as_bytes();
            self.files.remove_file(self.top, name)?;
            count += 1;
        }
        Ok(count)
    }
}
