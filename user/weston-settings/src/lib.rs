//! Finds the settings of Weston and its programs. The system has them in
//! `/etc/xdg/weston/weston.ini`, where a distro or a person can change them.
//!
//! If they are missing or make no sense, there is a copy of the first ones in here, so
//! that a mistake never takes the desktop away.
//!
//! Only for programs with the C code of Weston's own parser for them.

#![no_std]

use core::ffi::{CStr, c_char, c_int, c_void};
use minux_libc::files::{self, Failure};
use rt::Endpoint;

/// The directory that init grants, only to read.
const DIRECTORY: &str = "/etc/xdg/weston";
const SYSTEM: &CStr = c"/etc/xdg/weston/weston.ini";

const BUILT_IN: &CStr = c"/built-in/weston.ini";
static FIRST: &[u8] = include_bytes!("../../../image/etc/xdg/weston/weston.ini");

unsafe extern "C" {
    fn weston_config_parse(name: *const c_char) -> *mut c_void;
    fn weston_config_destroy(config: *mut c_void);
    fn setenv(name: *const c_char, value: *const c_char, replaces: c_int) -> c_int;
}

/// Returns the path of the settings to use, and whether those are the system's. Weston's
/// programs find them by themselves after this.
///
/// # Safety
/// The C library must be ready, and there must be only one thread.
pub unsafe fn find(directory: Endpoint) -> Result<(&'static CStr, bool), Failure> {
    files::add(BUILT_IN.to_str().unwrap_or_default(), FIRST)?;
    // Without the directory, there is nothing to find there.
    let _ = files::mount(DIRECTORY, directory);
    // SAFETY: the path is a C string.
    let config = unsafe { weston_config_parse(SYSTEM.as_ptr()) };
    let path = if config.is_null() {
        BUILT_IN
    } else {
        // SAFETY: it came from the parser, and nothing else has it.
        unsafe { weston_config_destroy(config) };
        SYSTEM
    };
    // SAFETY: both are C strings, and there is only one thread.
    unsafe { setenv(c"WESTON_CONFIG_FILE".as_ptr(), path.as_ptr(), 1) };
    Ok((path, path == SYSTEM))
}
