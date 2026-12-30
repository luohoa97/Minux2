//! Loads programs from `/usr`, through the file service.
//!
//! The bootloader is slow, so it only loads what the files themselves need, and what is there
//! if they don't work. The file service checks everything in `/usr` against a list that the
//! bootloader checked, so programs from here are as safe as those.

use crate::ANSWER_WITHIN;
use abi::{Error, init, rights};
use core::cell::Cell;
use elf::Elf;
use rt::{
    Endpoint,
    files::{self, BUFFER_FRAMES, Failure, Files, Open, flags},
    loader::{Child, LoadError, add_tables},
    object::{delete, make_region, reset, unmap_pages},
};

/// Where services are, in this order. The first has those that nobody starts by hand.
const DIRECTORIES: [&str; 2] = ["/usr/libexec", "/usr/bin"];

/// Where init maps what it shares with the file service. Nothing else uses addresses like that.
const BUFFER: u64 = 0x3f_0000_0000;

/// How much of a program to read for its headers.
const START: usize = 4096;

/// What init needs to read programs.
pub struct Loader {
    /// For a single connection to the file service, which notices when this is free.
    region: u64,
}

pub enum Problem {
    /// There is no such program.
    Missing,
    /// The file service ended or is busy. It can work later.
    Later,
    /// The disk doesn't work, or what's on it is damaged.
    Unreadable(Failure),
    Load(LoadError),
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self::Load(error.into())
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::NotFound => Self::Missing,
            Failure::Unreachable | Failure::TooManyOpen => Self::Later,
            failure => Self::Unreadable(failure),
        }
    }
}

impl Loader {
    /// How many frames [`Self::new`] takes.
    pub const FRAMES: u64 = REGION + 3;

    pub fn new(memory: u64) -> Result<Self, Error> {
        // They stay, so that the region has nothing that init itself uses.
        add_tables(memory, init::SPACE, BUFFER)?;
        let region = make_region(memory, REGION)?;
        Ok(Self { region })
    }

    /// Loads a program into memory from `region`. `root` lets init open every directory.
    pub fn load(&self, root: Endpoint, region: u64, name: &str) -> Result<Child, Problem> {
        for directory in DIRECTORIES {
            let grant = match files::grant(root, directory, rights::READ, ANSWER_WITHIN) {
                Ok(Some(grant)) => grant,
                Ok(None) => continue,
                Err(Error::Disconnected | Error::TimedOut) => return Err(Problem::Later),
                Err(error) => return Err(error.into()),
            };
            let result = self.load_in(Endpoint(grant), region, name);
            delete(grant)?;
            if !matches!(result, Err(Problem::Missing)) {
                return result;
            }
        }
        Err(Problem::Missing)
    }

    fn load_in(&self, grant: Endpoint, region: u64, name: &str) -> Result<Child, Problem> {
        // SAFETY: nothing else uses these addresses, and an earlier connection is gone.
        let connected = unsafe {
            Files::connect_within(grant, init::SPACE, self.region, BUFFER, Some(ANSWER_WITHIN))
        };
        let result = match connected {
            Ok((mut files, directory)) => {
                let result = read(&mut files, directory, region, name);
                files.disconnect(init::SPACE)?;
                result
            }
            Err(failure) => {
                // It can have some of the buffer. The service could never end if that stayed.
                // SAFETY: there is no connection that uses it.
                let _ = unsafe { unmap_pages(init::SPACE, BUFFER, BUFFER_FRAMES) };
                Err(failure.into())
            }
        };
        reset(self.region)?;
        result
    }
}

/// How many frames a connection needs, with some to spare.
const REGION: u64 = 4;

fn read(files: &mut Files, at: Open, region: u64, name: &str) -> Result<Child, Problem> {
    let file = files.open(at, name.as_bytes(), flags::READ)?;
    let size = files.status(file, b"")?.size;
    let mut start = [0; START];
    let count = files.read(file, 0, &mut start)?;
    let elf = Elf::parse_start(&start[..count], size).map_err(|_| LoadError::BadProgram);
    let problem = Cell::new(None);
    let child = Child::load_from(
        init::SPACE,
        region,
        &elf.map_err(Problem::Load)?,
        |offset, to| match files.read(file, offset, to) {
            Ok(count) if count == to.len() => Ok(()),
            Ok(_) => Err(LoadError::Unreadable),
            Err(failure) => {
                problem.set(Some(failure));
                Err(LoadError::Unreadable)
            }
        },
    );
    child.map_err(|error| match problem.take() {
        Some(failure) => failure.into(),
        None => Problem::Load(error),
    })
}
