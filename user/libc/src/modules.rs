//! `dlopen` and `dlsym` for programs that have their modules built in.
//!
//! There are no shared libraries on Minux. A program can say with [`set`] what is in
//! the modules it would load, and then the functions in here find that.

use crate::{Local, lock::hold};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
};

/// One symbol of a module.
pub struct Symbol {
    /// The name of its file, without a directory.
    pub module: &'static str,
    pub name: &'static str,
    pub address: *const c_void,
}

// SAFETY: it's only an address.
unsafe impl Sync for Symbol {}

static SYMBOLS: Local<&[Symbol]> = Local::new(&[]);
static ERROR: Local<Option<&CStr>> = Local::new(None);

/// Replaces the list of what is built in.
pub fn set(symbols: &'static [Symbol]) {
    SYMBOLS.with(|all| *all = symbols);
}

fn fail(why: &'static CStr) {
    ERROR.with(|error| *error = Some(why));
}

/// The directory makes no difference. Returns where the module's symbols start in
/// the list.
///
/// # Safety
/// `path` must be null or a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn dlopen(path: *const c_char, flags: i32) -> *mut c_void {
    let _lock = hold();
    const RTLD_NOLOAD: i32 = 4;
    if path.is_null() || flags & RTLD_NOLOAD != 0 {
        // There's nothing to load, so nobody has to ask first.
        fail(c"not loaded");
        return null_mut();
    }
    // SAFETY: the caller guarantees it.
    let path = unsafe { CStr::from_ptr(path) }.to_bytes();
    let name = path.rsplit(|byte| *byte == b'/').next().unwrap_or(path);
    let symbols = SYMBOLS.with(|symbols| *symbols);
    let first = symbols.iter().find(|s| s.module.as_bytes() == name);
    if first.is_none() {
        fail(c"this program has no such module");
    }
    first.map_or(null_mut(), |first| (&raw const *first).cast_mut().cast())
}

/// # Safety
/// `module` must come from [`dlopen`] or be null, and `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn dlsym(module: *mut c_void, name: *const c_char) -> *const c_void {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    // SAFETY: as above.
    let module = unsafe { module.cast::<Symbol>().as_ref() }.map(|first| first.module);
    let symbols = SYMBOLS.with(|symbols| *symbols);
    let mut symbols = symbols.iter().filter(|s| Some(s.module) == module);
    match symbols.find(|symbol| symbol.name.as_bytes() == name) {
        Some(symbol) => symbol.address,
        None => {
            fail(c"no such symbol");
            null()
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn dlclose(_module: *mut c_void) -> i32 {
    let _lock = hold();
    0
}

/// Says what went wrong since the last call, or returns null.
#[unsafe(no_mangle)]
extern "C" fn dlerror() -> *const c_char {
    let _lock = hold();
    ERROR.with(|error| error.take().map_or(null(), CStr::as_ptr))
}
