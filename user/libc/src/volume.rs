//! `<minux/volume.h>`: how loud everything is, for the desktop's own control. The
//! [sound service](rt::sound) does it.

use crate::{descriptors::fail, files::Failure, posix::set_errno};
use core::ffi::{c_char, c_int, c_uint, c_ulong};
use rt::{
    Endpoint,
    shell::VOLUME,
    sound::{self, Control, EVERYTHING, NAME_LENGTH},
    start,
};

const ENODEV: i32 = 19;

#[repr(C)]
struct Volume {
    number: c_ulong,
    changes: c_ulong,
    level: c_uint,
    muted: c_int,
    name: [c_char; NAME_LENGTH + 1],
}

fn control() -> Result<Control, Failure> {
    let handle = start::capability(VOLUME).map_err(|_| Failure::NotPermitted)?;
    Ok(Control(Endpoint(handle)))
}

fn number(result: Result<(), Result<sound::Failure, Failure>>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(Ok(sound::Failure::NoCard)) => set_errno(ENODEV),
        Err(Ok(sound::Failure::Refused)) => fail(Failure::NotFound),
        // It may be starting again.
        Err(Ok(_)) => fail(Failure::Broken),
        Err(Err(why)) => fail(why),
    }
}

/// See `minux/volume.h`.
///
/// # Safety
/// `volume` must be valid for writes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_volume_look(place: c_uint, volume: *mut Volume) -> i32 {
    let look = || {
        let control = control().map_err(Err)?;
        let found = control.look(place.into()).map_err(Ok)?;
        let mut name = [0; NAME_LENGTH + 1];
        if found.number > EVERYTHING {
            let bytes = control.name(found.number).map_err(Ok)?;
            for (to, byte) in name.iter_mut().zip(bytes) {
                *to = byte as c_char;
            }
        }
        let found = Volume {
            number: found.number,
            changes: found.changes,
            level: found.level,
            muted: found.muted.into(),
            name,
        };
        // SAFETY: the caller guarantees it.
        unsafe { volume.write(found) };
        Ok(())
    };
    number(look())
}

/// See `minux/volume.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_volume_change(program: c_ulong, level: c_uint, muted: c_int) -> i32 {
    let change = || {
        let control = control().map_err(Err)?;
        control.change(program, level, muted != 0).map_err(Ok)
    };
    number(change())
}
