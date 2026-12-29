//! Plays what `glue/sound.c` makes. Without a capability to play, or without a sound
//! card, Doom is silent.

use abi::{FRAME_SIZE, kind};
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

/// How many samples wait at a time: 167 milliseconds. Doom makes more with each picture, 35
/// times a second, but everybody hears a gap when one takes longer. `glue/sound.h` says the
/// same.
const AHEAD: usize = 8000;

/// The pages for the samples. Nothing else here uses addresses like these.
const BUFFERS: u64 = 0x5000_0000_0000;

/// Doom's code calls without saying for whom, so there is one of each for all.
struct Shared(UnsafeCell<Option<[Sound; 2]>>);

// SAFETY: there is only one thread.
unsafe impl Sync for Shared {}

static SOUND_CARD: Shared = Shared(UnsafeCell::new(None));

fn connect() -> Option<[Sound; 2]> {
    let may_play = Endpoint(capability(SOUND).ok()?);
    let (space, memory) = (capability(SPACE).ok()?, capability(MEMORY).ok()?);
    let news = Notification(make(memory, kind::NOTIFICATION).ok()?);
    let connect = |buffer| {
        // SAFETY: nothing else uses the addresses, and `minux_sound_start` stops calling
        // this once it worked.
        unsafe { Sound::connect(may_play, (news, 1), space, memory, buffer) }.ok()
    };
    Some([connect(BUFFERS)?, connect(BUFFERS + FRAME_SIZE)?])
}

fn sound() -> &'static mut Option<[Sound; 2]> {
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
extern "C" fn minux_sound_room(kind: c_int) -> c_int {
    let kind = kind as usize;
    let waiting = sound().as_mut().map(|sounds| sounds[kind].waiting());
    match waiting {
        Some(Ok(waiting)) => AHEAD.saturating_sub(waiting) as c_int,
        // The service is gone. The game goes on without it.
        _ => 0,
    }
}

/// Takes back what waits, except for the next `keep` samples. Returns how many that were.
#[unsafe(no_mangle)]
extern "C" fn minux_sound_take_back(kind: c_int, keep: c_int) -> c_int {
    let taken = sound()
        .as_mut()
        .map(|sounds| sounds[kind as usize].take_back(keep as usize));
    match taken {
        Some(Ok(taken)) => taken as c_int,
        _ => 0,
    }
}

/// # Safety
/// There must be as many samples as `count` says.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_sound_play(kind: c_int, samples: *const [c_short; 2], count: c_int) {
    // SAFETY: the caller promises that.
    let samples = unsafe { slice::from_raw_parts(samples, count as usize) };
    if let Some(sounds) = sound() {
        // There is always room for so few.
        let _ = sounds[kind as usize].play(samples);
    }
}
