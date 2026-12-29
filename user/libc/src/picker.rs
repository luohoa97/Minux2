//! `<minux/picker.h>`: asks the user for a file. The [picker](rt::picker) is another
//! program, and this one gets only the file that they pick.

use crate::{
    descriptors::{Open, ServedFile, What, add, fail},
    files::Failure,
    lock::hold,
    service,
};
use alloc::rc::Rc;
use core::ffi::{CStr, c_char};
use rt::{
    Endpoint,
    object::delete,
    picker::{self, Picker},
    shell::PICKER,
    start,
};

impl From<picker::Failure> for Failure {
    fn from(failure: picker::Failure) -> Self {
        match failure {
            picker::Failure::Busy => Self::Busy,
            picker::Failure::Waiting => Self::TryAgain,
            picker::Failure::Cancelled => Self::Cancelled,
            picker::Failure::Refused => Self::Broken,
        }
    }
}

fn get() -> Result<Picker, Failure> {
    let handle = start::capability(PICKER).map_err(|_| Failure::NotPermitted)?;
    Ok(Picker(Endpoint(handle)))
}

/// See `minux/picker.h`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_save(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    match get().and_then(|picker| Ok(picker.save(name.to_bytes())?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_answer() -> i32 {
    let _lock = hold();
    open_answer().unwrap_or_else(fail)
}

fn open_answer() -> Result<i32, Failure> {
    let grant = get()?.answer()?;
    let file = service::open_grant(grant);
    let _ = delete(grant.0);
    let file = What::Served(ServedFile(file?));
    add(Rc::new(Open::new(file, false, true)))
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_forget() {
    let _lock = hold();
    let _ = get().map(|picker| picker.forget());
}
