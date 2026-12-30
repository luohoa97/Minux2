//! Gets files from repositories.

use crate::files::{File, Result, c, hash, read_text, remove};
use alloc::{
    format,
    string::{String, ToString},
};
use core::ffi::{CStr, c_char, c_int, c_long};
use curl as _;
use hatpak_core::{LIST, List, Remote, Signed, is_text};
use rt::start;
use signed::{About, Statement};

/// What a system trusts besides the usual ones.
const CERTIFICATES: &CStr = c"/etc/certificates";
pub const MAX_LIST: u64 = 4 << 20;

unsafe extern "C" {
    fn hatpak_get(
        url: *const c_char,
        file: c_int,
        most: i64,
        seconds: c_long,
        certificates: *const c_char,
        why: *mut c_char,
        size: usize,
    ) -> c_int;
}

/// Saves what is at this address in a new file, if that's at most so many bytes and takes at
/// most so many seconds. With 0, that can be any time.
pub fn get(url: &str, path: &str, most: u64, seconds: u32) -> Result<()> {
    let file = File::new(path)?;
    let mut why = [0; 512];
    // It knows the others by itself.
    let has_more = start::page()
        .capabilities()
        .any(|(name, _)| CERTIFICATES.to_str() == Ok(name));
    let certificates = match has_more {
        true => CERTIFICATES.as_ptr(),
        false => core::ptr::null(),
    };
    let address = c(url);
    // SAFETY: these are C strings, and that's the size of the last one.
    let result = unsafe {
        hatpak_get(
            address.as_ptr().cast(),
            file.number(),
            most.min(i64::MAX as u64) as i64,
            seconds.into(),
            certificates,
            why.as_mut_ptr(),
            why.len(),
        )
    };
    if result == 0 {
        return Ok(());
    }
    // SAFETY: it wrote a C string.
    let why = unsafe { CStr::from_ptr(why.as_ptr()) };
    Err(format!("{url}: {}", why.to_string_lossy()))
}

/// The list of a repository, whose signature is good.
pub struct Fetched {
    /// What the user calls it.
    pub name: String,
    pub url: String,
    pub key: [u8; 32],
    pub number: u64,
    pub title: String,
    text: String,
}

impl Fetched {
    pub fn list(&self) -> List<'_> {
        List::parse(&self.text).expect("it was parsed before")
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn remote(&self) -> Remote<'_> {
        Remote {
            name: &self.name,
            url: &self.url,
            key: self.key,
            number: self.number,
            title: &self.title,
        }
    }
}

/// Gets the list. If the repository is known already, it must be signed with the same key, and
/// not be older than the last one: otherwise someone could hide that there are updates.
/// `path` is for a new file, which is gone after this.
pub fn fetch(url: &str, known: Option<&Remote>, path: &str, seconds: u32) -> Result<Fetched> {
    let text = get(&format!("{url}/{LIST}"), path, MAX_LIST, seconds)
        .and_then(|()| read_text(path, MAX_LIST));
    let _ = remove(path);
    let text = text?.unwrap_or_default();
    let bad = || format!("{url}: this isn't a repository");
    let signed = Signed::parse(&text).ok_or_else(bad)?;
    if known.is_some_and(|known| known.key != signed.key) {
        return Err(format!(
            "{url}: someone else signed its list than before, so nothing from there gets installed"
        ));
    }
    let statement = Statement::signed_by(&signed.key, About::Repository, signed.statement);
    let statement = statement.map_err(|why| format!("{url}: {why}"))?;
    if hash(signed.rest.as_bytes()) != statement.hash {
        return Err(format!("{url}: its list is damaged, or someone changed it"));
    }
    if known.is_some_and(|known| statement.number < known.number) {
        return Err(format!("{url}: its list is older than the one from before"));
    }
    if List::parse(signed.rest).is_none() || !is_text(statement.title) {
        return Err(bad());
    }
    Ok(Fetched {
        name: known.map_or(url, |known| known.name).into(),
        url: url.into(),
        key: signed.key,
        number: statement.number,
        title: statement.title.to_string(),
        text: signed.rest.to_string(),
    })
}
