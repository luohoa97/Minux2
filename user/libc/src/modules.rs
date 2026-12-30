//! `dlopen` and `dlsym`, for [shared libraries](crate::libraries) and for programs that have
//! their modules built in.
//!
//! A program can say with [`set`] what is in the modules it would load, and then the functions
//! in here find that first.

use crate::{
    Local,
    libraries::{find_symbol, open_library},
    lock::hold,
};
use alloc::{borrow::Cow, ffi::CString, string::String};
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
static ERROR: Local<Option<CString>> = Local::new(None);
/// What [`dlerror`] returned last, which stays until the next call.
static SAID: Local<Option<CString>> = Local::new(None);

/// Replaces the list of what is built in.
pub fn set(symbols: &'static [Symbol]) {
    SYMBOLS.with(|all| *all = symbols);
}

fn fail(why: impl Into<Cow<'static, str>>) {
    let why = String::from(why.into()).replace('\0', "?");
    ERROR.with(|error| *error = CString::new(why).ok());
}

/// For a module that is built in, the directory makes no difference. Then this returns where
/// its symbols start in the list.
///
/// # Safety
/// `path` must be null or a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn dlopen(path: *const c_char, flags: i32) -> *mut c_void {
    const RTLD_NOLOAD: i32 = 4;
    const RTLD_GLOBAL: i32 = 0x100;
    let only_loaded = flags & RTLD_NOLOAD != 0;
    // SAFETY: the caller guarantees it.
    let path = (!path.is_null()).then(|| unsafe { CStr::from_ptr(path) }.to_bytes());
    let name = path.and_then(|path| path.rsplit(|byte| *byte == b'/').next());
    let symbols = SYMBOLS.with(|symbols| *symbols);
    let first = symbols.iter().find(|s| Some(s.module.as_bytes()) == name);
    if let Some(first) = first.filter(|_| !only_loaded) {
        return (&raw const *first).cast_mut().cast();
    }
    // Without the lock, since the library's constructors run now.
    match open_library(path, flags & RTLD_GLOBAL != 0, only_loaded) {
        Ok(library) => library,
        Err(why) => {
            fail(why);
            null_mut()
        }
    }
}

/// # Safety
/// `module` must come from [`dlopen`] or be null, and `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn dlsym(module: *mut c_void, name: *const c_char) -> *const c_void {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    let symbols = SYMBOLS.with(|symbols| *symbols);
    if !symbols.as_ptr_range().contains(&module.cast_const().cast()) {
        return find_symbol(module, name).unwrap_or_else(|why| {
            fail(why);
            null()
        });
    }
    // SAFETY: it's in the list.
    let module = unsafe { &*module.cast::<Symbol>() }.module;
    let mut symbols = symbols.iter().filter(|s| s.module == module);
    match symbols.find(|symbol| symbol.name.as_bytes() == name) {
        Some(symbol) => symbol.address,
        None => {
            fail("no such symbol");
            null()
        }
    }
}

/// Everything stays loaded.
#[unsafe(no_mangle)]
extern "C" fn dlclose(_module: *mut c_void) -> i32 {
    let _lock = hold();
    0
}

/// Says what went wrong since the last call, or returns null.
#[unsafe(no_mangle)]
extern "C" fn dlerror() -> *const c_char {
    let _lock = hold();
    let error = ERROR.with(Option::take);
    SAID.with(|said| {
        *said = error;
        said.as_ref().map_or(null(), |text| text.as_ptr())
    })
}
