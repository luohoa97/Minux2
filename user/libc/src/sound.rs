//! `<minux/sound.h>`: plays through the [sound service](rt::sound).

use crate::{
    Local,
    heap::{self, Memory},
    lock::hold,
    posix::set_errno,
};
use abi::{FRAME_SIZE, kind};
use alloc::{boxed::Box, vec::Vec};
use core::ptr::null_mut;
use rt::{
    Endpoint, Notification,
    object::make,
    shell::SOUND,
    sound::{Failure, Sample, Sound},
    start,
};

/// The pages that this program shares with the service. Nothing else uses addresses from
/// here on.
const BUFFERS: u64 = 0x5000_0000_0000;

const EPERM: i32 = 1;
const EBUSY: i32 = 16;
const ENODEV: i32 = 19;

/// Closed ones. A connection lasts as long as the program, so the next sound gets one of
/// these.
#[expect(clippy::vec_box, reason = "C code has pointers to them")]
static CLOSED: Local<Vec<Box<Sound>>> = Local::new(Vec::new());
/// How many there are, with those.
static COUNT: Local<u64> = Local::new(0);

fn connect() -> Result<Sound, Failure> {
    let may_play = Endpoint(start::capability(SOUND).map_err(|_| Failure::Refused)?);
    let news = Notification(make(Memory, kind::NOTIFICATION)?);
    let address = COUNT.with(|count| {
        *count += 1;
        BUFFERS + (*count - 1) * FRAME_SIZE
    });
    let (space, memory) = heap::source();
    // SAFETY: each has a page of its own, even if it doesn't work.
    unsafe { Sound::connect(may_play, (news, 1), space, memory, address) }
}

#[unsafe(no_mangle)]
extern "C" fn minux_sound_open() -> *mut Sound {
    let _lock = hold();
    if let Some(sound) = CLOSED.with(Vec::pop) {
        return Box::into_raw(sound);
    }
    match connect() {
        Ok(sound) => Box::into_raw(Box::new(sound)),
        Err(why) => {
            set_errno(match why {
                Failure::Busy => EBUSY,
                Failure::Refused => EPERM,
                Failure::NoCard | Failure::Kernel(_) => ENODEV,
            });
            null_mut()
        }
    }
}

/// # Safety
/// `sound` must be open, and there must be this many samples.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_play(
    sound: *mut Sound,
    samples: *const Sample,
    count: i32,
) -> i32 {
    let _lock = hold();
    let Ok(count @ 1..) = usize::try_from(count) else {
        return 0;
    };
    // SAFETY: the caller guarantees it.
    let (sound, samples) = unsafe { (&mut *sound, core::slice::from_raw_parts(samples, count)) };
    sound.play(samples).map_or(-1, |count| count as i32)
}

/// # Safety
/// `sound` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_waiting(sound: *mut Sound) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let waiting = unsafe { &mut *sound }.waiting();
    waiting.map_or(-1, |count| count as i32)
}

/// # Safety
/// `sound` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_flush(sound: *mut Sound) {
    let _lock = hold();
    // If the service is gone, nothing waits.
    // SAFETY: the caller guarantees it.
    let _ = unsafe { &mut *sound }.take_back(0);
}

/// # Safety
/// `sound` must be open, and nothing may use it afterwards.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_close(sound: *mut Sound) {
    let _lock = hold();
    // SAFETY: it came from `minux_sound_open`.
    let mut sound = unsafe { Box::from_raw(sound) };
    // One that doesn't work any more isn't worth keeping.
    if sound.take_back(0).is_ok() {
        CLOSED.with(|closed| closed.push(sound));
    }
}
