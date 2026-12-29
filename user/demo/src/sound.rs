//! Clients of the sound service.

use crate::{LOG, MEMORY, SPACE};
use abi::kind;
use core::num::NonZeroU32;
use rt::{
    Endpoint, Notification, clock,
    names::look_up,
    object::make,
    service::EXTRAS,
    sleep,
    sound::{Failure, RATE, Sample, Sound},
};

/// What init's service list grants.
const MAY_PLAY: Endpoint = Endpoint(EXTRAS + 3);

/// Nothing else here uses an address like this.
const BUFFER: u64 = 0x10_0000_0000;

/// How long to play, in samples.
const LENGTH: u32 = 2 * RATE;
const VOLUME: i16 = 8000;

/// How long it can wait for room, in milliseconds.
const PATIENCE: NonZeroU32 = NonZeroU32::new(5000).unwrap();

fn connect() -> Option<(Result<Sound, Failure>, Notification)> {
    let news = Notification(make(MEMORY, kind::NOTIFICATION).ok()?);
    // SAFETY: nothing else uses the address.
    let sound = unsafe { Sound::connect(MAY_PLAY, (news, 1), SPACE, MEMORY, BUFFER) };
    Some((sound, news))
}

/// Plays a tone on one side for two seconds. This many samples make one wave.
pub fn play(side: usize, wave: u32) -> Option<()> {
    let (sound, news) = connect()?;
    play_for(&mut sound.ok()?, news, side, wave, LENGTH)?;
    LOG.line(format_args!("demo: played a tone")).ok()
}

/// Plays for a second after the card was turned off, because nothing played.
pub fn play_after_rest(side: usize, wave: u32) -> Option<()> {
    let (sound, news) = connect()?;
    let mut sound = sound.ok()?;
    play_for(&mut sound, news, side, wave, LENGTH)?;
    LOG.line(format_args!("demo: played a tone")).ok()?;
    sleep(3500);
    play_for(&mut sound, news, side, wave, RATE)?;
    LOG.line(format_args!("demo: played again")).ok()
}

fn play_for(
    sound: &mut Sound,
    news: Notification,
    side: usize,
    wave: u32,
    length: u32,
) -> Option<()> {
    let start = clock();
    let mut at = 0;
    while at < length {
        let mut samples: [Sample; 512] = [[0; 2]; 512];
        for (i, sample) in (at..).zip(&mut samples) {
            let is_up = i % wave < wave / 2;
            sample[side] = if is_up { VOLUME } else { -VOLUME };
        }
        let taken = sound.play(&samples).ok()?;
        at += taken as u32;
        if taken < samples.len() {
            news.wait_for(PATIENCE).ok()?;
        }
    }
    // The card takes as long as a person hears it. Some of it still waits.
    let least = u64::from(length) * 1000 / u64::from(RATE) - 400;
    (clock() - start >= least).then_some(())
}

/// For a computer without a sound card.
pub fn find_no_card() -> Option<()> {
    let (sound, _) = connect()?;
    if !matches!(sound, Err(Failure::NoCard)) {
        return None;
    }
    LOG.line(format_args!("demo: there is no sound")).ok()
}

/// Knowing the sound service isn't enough. This program has no capability to play.
pub fn is_not_allowed() -> Option<()> {
    let news = Notification(make(MEMORY, kind::NOTIFICATION).ok()?);
    let service = look_up("sound").ok()?;
    // SAFETY: nothing else uses the address.
    let sound = unsafe { Sound::connect(service, (news, 1), SPACE, MEMORY, BUFFER) };
    if !matches!(sound, Err(Failure::Refused)) {
        return None;
    }
    LOG.line(format_args!("demo: may not play")).ok()
}
