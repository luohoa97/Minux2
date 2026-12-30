//! `<minux/picker.h>`: asks the user for a file. The [picker](rt::picker) is another
//! program, and this one gets only the file that they pick.

use crate::{
    descriptors::{Open, ServedFile, What, add, fail},
    files::{self, Failure},
    lock::hold,
    service,
};
use alloc::{format, rc::Rc};
use core::ffi::{CStr, c_char};
use rt::{
    Endpoint,
    object::delete,
    picker::{self, Picker},
    shell::{BUS, PICKER},
    start,
};

/// How long the name of a file can be, in bytes.
const MAX_NAME: usize = 255;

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
    match get().and_then(|picker| Ok(picker.save(name.to_bytes(), false)?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_save_document(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    match get().and_then(|picker| Ok(picker.save(name.to_bytes(), true)?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_open() -> i32 {
    let _lock = hold();
    match get().and_then(|picker| Ok(picker.open()?)) {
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
    let (grant, _) = get()?.answer()?;
    let file = service::open_grant(grant);
    let _ = delete(grant.0);
    let file = What::Served(ServedFile(file?));
    add(Rc::new(Open::new(file, false, true)))
}

/// See `minux/picker.h`.
///
/// # Safety
/// `path` must be valid for writes of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_path(path: *mut c_char, size: usize) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    match unsafe { mount_answer(path, size) } {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// # Safety
/// The same as for [`minux_picker_path`].
unsafe fn mount_answer(to: *mut c_char, size: usize) -> Result<(), Failure> {
    let picker = get()?;
    let (grant, number) = picker.answer()?;
    let mut name = [0; MAX_NAME];
    let result = picker.name(&mut name).map_err(Failure::from);
    let result = result.and_then(|length| {
        let name = str::from_utf8(&name[..length]).map_err(|_| Failure::Broken)?;
        let path = format!("/picked/{number}/{name}");
        if path.len() >= size {
            return Err(Failure::TooSmall);
        }
        files::mount_again(&path, grant)?;
        // SAFETY: it fits with the zero, and the caller guarantees the rest.
        unsafe {
            to.copy_from_nonoverlapping(path.as_ptr().cast(), path.len());
            to.add(path.len()).write(0);
        }
        Ok(())
    });
    let _ = delete(grant.0);
    result
}

/// Mounts a file that the user picked when the program asked the portal, if this is a path of
/// one, without `/picked/`. The portal only says that path, and the file waits at the picker.
/// It can be there again, because the user picked the same one again.
pub fn take(path: &[u8]) {
    let number = path.split(|byte| *byte == b'/').next().unwrap_or(path);
    let number = str::from_utf8(number).ok().and_then(|n| n.parse().ok());
    // Without the bus, there is no portal.
    if let Some(number) = number
        && start::capability(BUS).is_ok()
        && let Ok(picker) = get()
        && let Ok(grant) = picker.take(number)
    {
        // If that fails, there is no such file.
        let _ = mount_taken(picker, number, grant);
        let _ = delete(grant.0);
    }
}

fn mount_taken(picker: Picker, number: u64, grant: Endpoint) -> Result<(), Failure> {
    let mut name = [0; MAX_NAME];
    let length = picker.name_of(number, &mut name)?;
    let name = str::from_utf8(&name[..length]).map_err(|_| Failure::Broken)?;
    files::mount_again(&format!("/picked/{number}/{name}"), grant)
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_forget() {
    let _lock = hold();
    let _ = get().map(|picker| picker.forget());
}
