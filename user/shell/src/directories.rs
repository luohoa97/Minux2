//! The directories that init handed over. The shell only looks at them for `cd`, and
//! passes them on to the programs that ask for them.

use abi::Error;
use rt::{
    Endpoint,
    files::{Failure, Files, Open, flags},
    shell::{MEMORY, SPACE},
    start::{self, Path, capability},
};

/// Where the buffer goes. Nothing else here uses addresses like that.
const BUFFER: u64 = 0x50_0000_0000;
const MAX: usize = 8;

pub struct Directories {
    files: Files,
    /// By absolute path.
    all: [Option<(&'static str, Open)>; MAX],
    current: Path,
}

/// The handles of the directories, by absolute path.
pub fn given() -> impl Iterator<Item = (&'static str, u64)> {
    let all = start::page().capabilities();
    all.filter(|(name, _)| name.starts_with('/'))
}

impl Directories {
    /// Returns nothing if there are none. Call this only once.
    pub fn open() -> Result<Option<Self>, Error> {
        // Init starts this shell again if the file service has just ended.
        Self::connect().map_err(|_| Error::Disconnected)
    }

    fn connect() -> Result<Option<Self>, Failure> {
        let mut given = given();
        let Some((path, grant)) = given.next() else {
            return Ok(None);
        };
        let (space, memory) = (capability(SPACE)?, capability(MEMORY)?);
        // SAFETY: nothing else uses these addresses, and this runs once.
        let (mut files, open) = unsafe { Files::connect(Endpoint(grant), space, memory, BUFFER) }?;
        let mut all = [None; MAX];
        all[0] = Some((path, open));
        for ((path, grant), place) in given.zip(&mut all[1..]) {
            *place = Some((path, files.adopt(Endpoint(grant))?));
        }
        Ok(Some(Self {
            files,
            all,
            current: Path::TOP,
        }))
    }

    pub fn current(&self) -> &str {
        self.current.as_str()
    }

    /// Goes to a directory. It can also be one that is only on the way to those that
    /// this shell has.
    pub fn go(&mut self, path: &str) -> Result<(), Failure> {
        let new = self.current.join(path).map_err(|_| Failure::NameTooLong)?;
        let mut all = self.all.iter().flatten();
        let leads_somewhere = all.any(|(directory, _)| {
            let directory = Path::TOP.join(directory);
            directory.is_ok_and(|directory| directory.inside(new.as_str()).is_some())
        });
        if !leads_somewhere {
            let (open, rest) = self.find(&new).ok_or(Failure::NotFound)?;
            if !self.files.status(open, rest.as_bytes())?.is_directory {
                return Err(Failure::NotDirectory);
            }
        }
        self.current = new;
        Ok(())
    }

    /// Makes a grant of the current directory, for a program that needs only that. The
    /// program can write there if this shell can. Returns nothing if the directory is
    /// only on the way to others.
    pub fn share_current(&mut self) -> Result<Option<Endpoint>, Error> {
        let Some((at, rest)) = self.find(&self.current) else {
            return Ok(None);
        };
        let rest = rest.as_bytes();
        for rights in [flags::READ | flags::WRITE, flags::READ] {
            let open = match self.files.open(at, rest, rights | flags::DIRECTORY) {
                Ok(open) => open,
                Err(Failure::Unreachable) => return Err(Error::Disconnected),
                // It may be only to read, or someone removed it.
                Err(_) => continue,
            };
            let grant = self.files.share(open, rights as u8);
            let closed = self.files.close(open);
            let grant = grant.and_then(|grant| closed.map(|()| grant));
            return grant.map(Some).map_err(|_| Error::Disconnected);
        }
        Ok(None)
    }

    /// Makes a directory, unless there is one.
    pub fn make(&mut self, path: &str) -> Result<(), Failure> {
        let path = self.current.join(path).map_err(|_| Failure::NameTooLong)?;
        let (open, rest) = self.find(&path).ok_or(Failure::NotFound)?;
        match self.files.make_directory(open, rest.as_bytes()) {
            Err(Failure::Exists) => Ok(()),
            result => result,
        }
    }

    /// A grant for one directory, with the rights that this shell has there, and its
    /// absolute path. Delete the grant after handing it over.
    pub fn share(&mut self, path: &str, home: Option<&str>) -> Result<(Path, Endpoint), Failure> {
        let path = match path.strip_prefix("~/") {
            Some(rest) => {
                let home = Path::TOP.join(home.ok_or(Failure::NotFound)?);
                let path = home.and_then(|home| home.join(rest));
                let path = path.map_err(|_| Failure::NameTooLong)?;
                self.make(path.as_str())?;
                path
            }
            None => Path::TOP.join(path).map_err(|_| Failure::NameTooLong)?,
        };
        let (at, rest) = self.find(&path).ok_or(Failure::NotFound)?;
        let rights = self.files.status(at, rest.as_bytes())?.rights;
        let flags = u64::from(rights) | flags::DIRECTORY;
        let open = self.files.open(at, rest.as_bytes(), flags)?;
        let grant = self.files.share(open, rights);
        self.files.close(open)?;
        Ok((path, grant?))
    }

    /// The innermost directory that has this path, and the path from there.
    fn find<'a>(&self, path: &'a Path) -> Option<(Open, &'a str)> {
        let all = self.all.iter().flatten();
        let all = all.filter_map(|(directory, open)| Some((*open, path.inside(directory)?)));
        all.min_by_key(|(_, rest)| rest.len())
    }
}
