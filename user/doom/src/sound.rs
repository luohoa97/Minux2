//! Plays what `glue/sound.c` makes. Without a capability to play, or without a sound
//! card, Doom is silent.

use abi::kind;
use core::{
    cell::UnsafeCell,
    ffi::{c_int, c_short},
    slice,
};
use rt::{
    Endpoint, Notification,
    object::make,
    shell::{MEMORY, SOUND, SPACE},
    sound::Sound,
    start::capability,
};

/// How many samples wait at a time, which is 45 milliseconds. Doom makes more with each
/// picture, 35 times a second. `glue/sound.h` says the same.
const AHEAD: usize = 2160;

/// The page for the samples. Nothing else here uses an address like this.
const BUFFER: u64 = 0x5000_0000_0000;

/// Doom's code calls without saying for whom, so there is one for all.
struct Shared(UnsafeCell<Option<Sound>>);

// SAFETY: there is only one thread.
unsafe impl Sync for Shared {}

static SOUND_CARD: Shared = Shared(UnsafeCell::new(None));

fn connect() -> Option<Sound> {
    let may_play = Endpoint(capability(SOUND).ok()?);
    let (space, memory) = (capability(SPACE).ok()?, capability(MEMORY).ok()?);
    let news = Notification(make(memory, kind::NOTIFICATION).ok()?);
    // SAFETY: nothing else uses the address, and `minux_sound_start` calls this once.
    unsafe { Sound::connect(may_play, (news, 1), space, memory, BUFFER) }.ok()
}

fn sound() -> &'static mut Option<Sound> {
    // SAFETY: there is one thread, and nobody keeps this while calling something that
    // comes here.
    unsafe { &mut *SOUND_CARD.0.get() }
}

#[unsafe(no_mangle)]
extern "C" fn minux_sound_start() -> c_int {
    if sound().is_none() {
        *sound() = connect();
    }
    sound().is_some().into()
}

#[unsafe(no_mangle)]
extern "C" fn minux_sound_room() -> c_int {
    let waiting = sound().as_mut().map(Sound::waiting);
    match waiting {
        Some(Ok(waiting)) => AHEAD.saturating_sub(waiting) as c_int,
        // The service is gone. The game goes on without it.
        _ => 0,
    }
}

/// # Safety
/// There must be as many samples as `count` says.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_play(samples: *const [c_short; 2], count: c_int) {
    // SAFETY: the caller promises that.
    let samples = unsafe { slice::from_raw_parts(samples, count as usize) };
    if let Some(sound) = sound() {
        // There is always room for so few.
        let _ = sound.play(samples);
    }
}
