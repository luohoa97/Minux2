//! Talks to the service that changes the system, see `system_core::protocol`.

use crate::web::Result;
use abi::{Error, FRAME_SIZE, access};
use alloc::{format, string::String, vec::Vec};
use core::{convert::Infallible, iter};
use ext2::BLOCK;
use rt::{
    Endpoint, Extra, Message,
    loader::add_tables,
    object::{delete, map},
    shell::{MEMORY, SPACE, SYSTEM},
    start::capability,
};
use store::{File, fill::Measure};
use system_core::protocol::{
    ADD, BEGIN, CHOOSE, COMMIT, END, HAS, PAGE, PAGES, PART, Problem, SHARED, STATUS,
};

/// Nothing else is there.
const ADDRESS: u64 = 0x68_0000_0000;

pub struct Service {
    endpoint: Endpoint,
    /// See [`BEGIN`].
    session: u64,
    has_pages: bool,
}

/// What is installed.
#[derive(Default)]
pub struct Status {
    pub running: String,
    /// The key, as text.
    pub trusts: Option<String>,
    /// The first one starts next.
    pub versions: Vec<Version>,
}

#[derive(Default)]
pub struct Version {
    pub id: String,
    pub title: String,
    pub image: Option<String>,
    pub digest: Option<String>,
}

fn gone(_: Error) -> String {
    "the service that changes the system doesn't answer".into()
}

impl Service {
    pub fn new() -> Result<Self> {
        let endpoint = capability(SYSTEM);
        let endpoint = endpoint.map_err(|_| "this program can't ask for another system here")?;
        Ok(Self {
            endpoint: Endpoint(endpoint),
            session: 0,
            has_pages: false,
        })
    }

    fn call(&self, label: u64, words: [u64; 4]) -> Result<[u64; 4]> {
        let reply = self.endpoint.call(Message { label, words }).map_err(gone)?;
        match reply.label {
            0 => Ok(reply.words),
            label => Err(match Problem::from_label(label) {
                Some(problem) => format!("{problem}"),
                None => "the service makes no sense".into(),
            }),
        }
    }

    pub fn status(&self) -> Result<Status> {
        let mut text = Vec::new();
        let mut kind = None;
        loop {
            let [first, rest @ ..] = self.call(STATUS, [text.len() as u64, 0, 0, 0])?;
            // Someone else asked in between, so it's another text now.
            if *kind.get_or_insert(first) != first {
                text.clear();
                kind = None;
                continue;
            }
            text.extend(rest.iter().flat_map(|word| word.to_le_bytes()));
            let length = first as u32 as usize;
            if text.len() >= length {
                text.truncate(length);
                break;
            }
        }
        let text = String::from_utf8_lossy(&text);
        let mut status = Status::default();
        for (word, value) in text.lines().filter_map(|line| line.split_once(' ')) {
            let value = String::from(value);
            match (word, status.versions.last_mut()) {
                ("running", _) => status.running = value,
                ("trusts", _) => status.trusts = Some(value),
                ("version", _) => status.versions.push(Version {
                    id: value,
                    ..Version::default()
                }),
                ("title", Some(version)) => version.title = value,
                ("image", Some(version)) => version.image = Some(value),
                ("digest", Some(version)) => version.digest = Some(value),
                _ => {}
            }
        }
        Ok(status)
    }

    /// Makes an installed version the next one, or the one from before. Returns its ID.
    pub fn choose(&self, id: Option<&str>) -> Result<String> {
        let id = match id {
            Some(id) => u64::from_str_radix(id, 16).map_err(|_| "there is no such version")?,
            None => 0,
        };
        let [id, ..] = self.call(CHOOSE, [id, 0, 0, 0])?;
        Ok(format!("{id:016x}"))
    }

    pub fn begin(&mut self) -> Result<()> {
        if !self.has_pages {
            self.map_pages()?;
            self.has_pages = true;
        }
        [self.session, ..] = self.call(BEGIN, [0; 4])?;
        Ok(())
    }

    fn map_pages(&self) -> Result<()> {
        let no_room = |_| "out of memory";
        let space = capability(SPACE).map_err(no_room)?;
        let memory = capability(MEMORY).map_err(no_room)?;
        add_tables(memory, space, ADDRESS).map_err(no_room)?;
        for i in 0..PAGES as u64 {
            let message = Message {
                label: PAGE,
                words: [i, 0, 0, 0],
            };
            let extra = Extra {
                accept: true,
                ..Extra::default()
            };
            let reply = self.endpoint.call_with(message, extra).map_err(gone)?;
            let page = reply.capability.ok_or("the service makes no sense")?;
            // SAFETY: nothing else is there.
            unsafe { map(space, page, ADDRESS + i * FRAME_SIZE, access::READ_WRITE) }
                .map_err(no_room)?;
            let _ = delete(page);
        }
        Ok(())
    }

    fn share(&self, data: &[u8]) {
        for (at, byte) in data.iter().take(SHARED).enumerate() {
            // SAFETY: `begin` mapped the pages. The service reads them only when it's asked to.
            unsafe { (ADDRESS as *mut u8).add(at).write_volatile(*byte) };
        }
    }

    /// Whether the store has that file already.
    fn has(&self, file: &File) -> Result<bool> {
        self.share(&file.hash);
        Ok(self.call(HAS, [self.session, 0, 0, 0])?[0] == 1)
    }

    /// Adds a file if it isn't there yet.
    pub fn add(&self, contents: &[u8]) -> Result<File> {
        let mut measure = Measure::new(contents.len() as u64);
        for block in contents.chunks(BLOCK) {
            let Ok(()) = measure.add(block, |_, _| Ok::<_, Infallible>(()));
        }
        let file = measure.finish();
        if !self.has(&file)? {
            let mut parts = contents.chunks(SHARED).map(<[u8]>::to_vec);
            self.add_parts(contents.len() as u64, || {
                Ok(parts.next().unwrap_or_default())
            })?;
        }
        Ok(file)
    }

    /// Adds a file that comes in parts. All but the last must have [`SHARED`] bytes.
    pub fn add_parts(&self, size: u64, mut next: impl FnMut() -> Result<Vec<u8>>) -> Result<File> {
        self.call(ADD, [self.session, size, 0, 0])?;
        let mut left = size;
        while left > 0 {
            let part = next()?;
            left = left
                .checked_sub(part.len() as u64)
                .filter(|_| !part.is_empty())
                .ok_or("a file in the image has another size than it says")?;
            self.share(&part);
            self.call(PART, [self.session, part.len() as u64, 0, 0])?;
        }
        self.call(END, [self.session, 0, 0, 0])?;
        let mut hash = [0; 32];
        for (at, byte) in iter::zip(0.., &mut hash) {
            // SAFETY: as in `share`.
            *byte = unsafe { (ADDRESS as *const u8).add(at).read_volatile() };
        }
        Ok(File { hash, size })
    }

    pub fn commit(&self, recipe: &str) -> Result<()> {
        if recipe.len() > SHARED {
            return Err("the image has too many files in /usr/lib/minux/boot".into());
        }
        self.share(recipe.as_bytes());
        self.call(COMMIT, [self.session, recipe.len() as u64, 0, 0])?;
        Ok(())
    }
}
