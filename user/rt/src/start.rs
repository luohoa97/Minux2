//! What this program can read about how it was started.

use abi::Error;

pub use start_page::{
    Builder, DESKTOP_MEMORY, Environment, Full, Mode, Needs, Network, Page, Path, Unclear, Words,
};

/// The start page. It's empty for the first program.
pub fn page() -> Page<'static> {
    // SAFETY: whoever started this program mapped it there, and this program can't
    // write to it.
    Page::new(unsafe {
        core::slice::from_raw_parts(abi::START_PAGE as *const u8, start_page::SIZE)
    })
}

/// The handle of a capability that this program got under a name.
pub fn capability(name: &str) -> Result<u64, Error> {
    page().capability(name).ok_or(Error::BadHandle)
}

/// The handle of a file that this program got.
pub fn file(name: &str) -> Result<u64, Error> {
    page().file(name).ok_or(Error::BadHandle)
}

/// An environment variable.
pub fn variable(name: &str) -> Option<&'static str> {
    page().variable(name)
}
