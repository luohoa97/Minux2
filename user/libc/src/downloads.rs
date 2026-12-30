//! Where programs that didn't come with the system keep what they save. Each has a
//! directory of its own in the user's `~/.local/programs`, and learns about no other.
//!
//! It belongs to exactly one program file, by its hash. The name is only for people, so a
//! program can't get at what another one saved by having the same name. It also means that
//! a new version starts with nothing, because nobody can tell whether it's by the same
//! people. The file service limits how much is in there.
//!
//! The command `hatpak` checked who signed the programs that it installed, so those are known
//! by that key and their name instead, and a new version finds what the old one saved. See
//! [`Hatpak`].

use crate::{
    files::{self, Failure, Kind, Name},
    paths,
    posix::getenv,
    service,
};
use alloc::{rc::Rc, string::String, vec::Vec};
use core::ffi::CStr;
use hatpak_core::{APP, Installed, NEEDS, PROGRAMS, VERSIONS};
use rt::files::{HOMES, MAX_NAME, downloads, entry};
use sha2::{Digest, Sha256};

/// No program can start from this file.
const ENOEXEC: i32 = 8;
/// How much of the hash is in the name of the directory, in bytes. Finding another file
/// with the same is out of reach.
const ID: usize = (downloads::ENDING - 1) / 2;
/// How much of the program's name is before that.
const MAX_LABEL: usize = 32;

/// Collects the files that a program is made of: itself, and the scripts that led to it.
#[derive(Clone, Default)]
pub struct Identity(Sha256);

impl Identity {
    pub fn add(&mut self, file: &[u8]) {
        self.0.update(Sha256::digest(file));
    }

    /// All versions of a program by the same people.
    pub fn signed(key: &[u8; 32], name: &str) -> Self {
        let mut identity = Self::default();
        // No file has this hash, so none can be taken for it.
        identity.0.update(b"hatpak");
        identity.0.update(key);
        identity.0.update(name);
        identity
    }

    /// Stands for exactly this program, or for all its versions if `hatpak` installed it. For
    /// whoever keeps what the user said about it.
    pub fn text(&self) -> String {
        let digits = self.0.clone().finalize();
        digits.iter().map(|b| alloc::format!("{b:02x}")).collect()
    }

    /// What the name of its directory ends in.
    pub fn ending(&self) -> String {
        let mut text = String::from("-");
        for byte in &self.0.clone().finalize()[..ID] {
            text += &alloc::format!("{byte:02x}");
        }
        text
    }
}

/// What people see of a program's name. It's whatever someone called the file.
pub fn label(program: &Name) -> String {
    let name = program.get().rsplit(|byte| *byte == b'/').next();
    let name = name.unwrap_or_default().iter().map(|byte| match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-' => char::from(*byte),
        _ => '_',
    });
    // Neither hidden nor like an option.
    let name = name.skip_while(|letter| matches!(letter, '.' | '-'));
    let label: String = name.take(MAX_LABEL).collect();
    match label.is_empty() {
        true => "program".into(),
        false => label,
    }
}

/// The user's directory, if this program knows one.
pub fn home() -> Option<&'static CStr> {
    // SAFETY: the name is a C string.
    let home = unsafe { getenv(c"HOME".as_ptr()) };
    // SAFETY: so is the value, if there is one. Callers use it right away.
    (!home.is_null()).then(|| unsafe { CStr::from_ptr(home) })
}

/// The same, but only for the user themselves. A downloaded program has another one, and could
/// make up what is in there.
fn own_home() -> Option<Name> {
    let home = Name::new(home()?.to_bytes()).ok()?;
    let homes = HOMES.trim_start_matches('/').as_bytes();
    (home.parent().get() == homes).then_some(home)
}

/// A program that `hatpak` installed, for the user or for everyone. Only that writes to where
/// these are, because no program can ask for hidden directories, or for any outside the home.
#[derive(Clone)]
pub struct Hatpak {
    pub identity: Identity,
    pub program: Name,
    /// What it says that it needs.
    pub needs: Name,
    /// Everything that was in its file. It finds that at [`APP`], only to read.
    pub files: Name,
    /// Where it's from, for people.
    pub origin: String,
}

impl Hatpak {
    pub const APP: &str = APP;

    /// Where programs are: first the user's own, then those for everyone.
    fn places() -> impl Iterator<Item = Name> {
        let own = || own_home()?.join(hatpak_core::DIRECTORY.as_bytes()).ok();
        let for_everyone = Name::new(hatpak_core::FOR_EVERYONE.as_bytes()).ok();
        [own(), for_everyone].into_iter().flatten()
    }

    /// Where a program with this name could be.
    pub fn paths(name: &str) -> impl Iterator<Item = Name> {
        let places = Self::places().filter(|_| hatpak_core::is_name(name));
        places.filter_map(|place| {
            let programs = place.join(PROGRAMS.as_bytes()).ok()?;
            programs.join(name.as_bytes()).ok()
        })
    }

    /// Whether this is one. Then `read` has to return the text of the file.
    pub fn find(
        path: &Name,
        read: impl FnOnce() -> Result<Rc<Vec<u8>>, i32>,
    ) -> Result<Option<Self>, i32> {
        let Some((place, name)) = Self::places().find_map(|place| {
            let programs = place.join(PROGRAMS.as_bytes()).ok()?;
            let name = str::from_utf8(path.inside(&programs)?).ok()?;
            hatpak_core::is_name(name).then(|| (place, String::from(name)))
        }) else {
            return Ok(None);
        };
        let file = read()?;
        let installed = str::from_utf8(&file).ok();
        let installed = installed.and_then(|text| Installed::parse(&name, text));
        let installed = installed.ok_or(ENOEXEC)?;
        let paths = || {
            let inside = alloc::format!("{VERSIONS}/{}", installed.files());
            let files = place.join(inside.as_bytes()).ok()?;
            let program = files.join(alloc::format!("bin/{name}").as_bytes()).ok()?;
            let needs = alloc::format!("{NEEDS}/{name}.needs");
            let needs = files.join(needs.as_bytes()).ok()?;
            Some((files, program, needs))
        };
        let (files, program, needs) = paths().ok_or(ENOEXEC)?;
        Ok(Some(Self {
            identity: Identity::signed(&installed.key, &name),
            program,
            needs,
            files,
            origin: match installed.repository {
                Some(url) => shorten(url),
                None => "installed from a file".into(),
            },
        }))
    }
}

/// The question on the screen shows the end of a long path, but the start of an address says
/// more.
fn shorten(url: &str) -> String {
    const MOST: usize = 56;
    match url.get(..MOST - 3) {
        Some(start) if url.len() > MOST => alloc::format!("{start}..."),
        _ => url.into(),
    }
}

/// Finds the directory of a program, or makes it. There is none if this program doesn't
/// have the user's files itself.
pub fn directory_for(program: &Name, identity: Identity) -> Option<Name> {
    // Anywhere else, nothing would limit it.
    let home = own_home()?;
    let mut all = home;
    for part in downloads::PLACE {
        all = all.join(part.as_bytes()).ok()?;
        // It may be there already.
        let _ = paths::make_directory(&all);
    }
    let ending = identity.ending();
    // The file may have had another name the last time.
    if let Some(found) = find(&all, ending.as_bytes()).ok()? {
        return Some(found);
    }
    let new = all.join((label(program) + &ending).as_bytes()).ok()?;
    paths::make_directory(&new).ok()?;
    Some(new)
}

fn find(all: &Name, ending: &[u8]) -> Result<Option<Name>, Failure> {
    let Some(Kind::Served(at, rest)) = files::find(all)? else {
        return Err(Failure::NotFound);
    };
    let open = service::with(|files| {
        let flags = rt::files::flags::READ | rt::files::flags::DIRECTORY;
        files.open(at, rest.get(), flags)
    })?;
    let mut place = 0;
    let mut space = [0; 4 * entry::size(MAX_NAME)];
    let result = loop {
        let mut any = false;
        let mut found = None;
        let listed = service::with(|files| {
            for entry in files.list(open, place, &mut space)? {
                (any, place) = (true, entry.place);
                if entry.is_directory && entry.name.ends_with(ending) {
                    found = Some(all.join(entry.name));
                }
            }
            Ok(())
        });
        match (listed, found) {
            (Err(why), _) => break Err(why),
            (_, Some(name)) => break name.map(Some),
            _ if !any => break Ok(None),
            _ => {}
        }
    };
    service::close(open);
    result
}

/// Removes the directory of a program that ended, if it saved nothing. Another one that
/// runs from the same file may still want it, and then this does nothing.
pub fn tidy(directory: &Name) {
    if let Ok(Some(Kind::Served(at, rest))) = files::find(directory) {
        let _ = service::with(|files| files.remove_unused_directory(at, rest.get()));
    }
}
