//! Where programs that didn't come with the system keep what they save. Each has a
//! directory of its own in the user's `Programs`, and learns about no other.
//!
//! It belongs to exactly one program file, by its hash. The name is only for people, so a
//! program can't get at what another one saved by having the same name. It also means that
//! a new version starts with nothing, because nobody can tell whether it's by the same
//! people. The file service limits how much is in there.

use crate::{
    files::{self, Failure, Kind, Name},
    paths,
    posix::getenv,
    service,
};
use alloc::string::String;
use core::ffi::CStr;
use rt::files::{HOMES, MAX_NAME, downloads, entry};
use sha2::{Digest, Sha256};

/// How much of the hash is in the name of the directory, in bytes. Finding another file
/// with the same is out of reach.
const ID: usize = 16;
/// How much of the program's name is before that.
const MAX_LABEL: usize = 32;

/// Collects the files that a program is made of: itself, and the scripts that led to it.
#[derive(Clone, Default)]
pub struct Identity(Sha256);

impl Identity {
    pub fn add(&mut self, file: &[u8]) {
        self.0.update(Sha256::digest(file));
    }

    /// Stands for exactly this program with exactly these [wants](rt::start::Want). When
    /// either changes, a yes from before means nothing any more.
    pub fn question(&self, wants: &str) -> String {
        let mut all = Sha256::new();
        all.update(self.0.clone().finalize());
        all.update(wants);
        let digits = all.finalize();
        digits.iter().map(|b| alloc::format!("{b:02x}")).collect()
    }

    /// What the name of its directory ends in.
    fn ending(self) -> String {
        let mut text = String::from("-");
        for byte in &self.0.finalize()[..ID] {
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

/// Finds the directory of a program, or makes it. There is none if this program doesn't
/// have the user's files itself.
pub fn directory_for(program: &Name, identity: Identity) -> Option<Name> {
    let home = Name::new(home()?.to_bytes()).ok()?;
    // Anywhere else, nothing would limit it.
    if home.parent().get() != HOMES.trim_start_matches('/').as_bytes() {
        return None;
    }
    let all = home.join(downloads::NAME).ok()?;
    // It may be there already.
    let _ = paths::make_directory(&all);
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
