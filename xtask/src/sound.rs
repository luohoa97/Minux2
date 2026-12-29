//! The virtual machine's sound card.

use crate::Result;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Ways for QEMU to play sound on Linux, the best first.
const BACKENDS: [&str; 4] = ["pipewire", "pa", "alsa", "sdl"];

/// How long to wait for each to say whether it works.
const PATIENCE: Duration = Duration::from_secs(2);

/// Adds a card. It has one stream, which plays. So QEMU never records anything.
fn add_card(qemu: &mut Command, backend: &str) {
    qemu.arg("-audiodev")
        .arg(format!("{backend},id=sound"))
        .args(["-device", "virtio-sound-pci,audiodev=sound,streams=1"]);
}

/// Connects a card to the speakers of this computer. Returns whether that works.
pub fn add_real(qemu: &mut Command) -> bool {
    let Some(backend) = BACKENDS.into_iter().find(|backend| works(backend)) else {
        return false;
    };
    add_card(qemu, backend);
    true
}

/// QEMU doesn't start at all with some backends that it can't use, and is silent with
/// others. So this tries it first.
fn works(backend: &str) -> bool {
    let mut qemu = Command::new("qemu-system-x86_64");
    qemu.args(["-machine", "q35", "-nodefaults", "-display", "none", "-S"])
        .args(["-monitor", "stdio"]);
    add_card(&mut qemu, backend);
    let qemu = qemu
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut qemu) = qemu else {
        return false;
    };
    if let Some(mut monitor) = qemu.stdin.take() {
        // If it ended already, its status says why.
        let _ = monitor.write_all(b"quit\n");
    }
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        if let Ok(Some(status)) = qemu.try_wait() {
            let mut complaints = String::new();
            let stderr = qemu.stderr.take();
            let is_read = stderr.is_some_and(|mut e| e.read_to_string(&mut complaints).is_ok());
            return status.success() && is_read && !complaints.contains("Could not");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let _ = qemu.kill();
    let _ = qemu.wait();
    false
}

/// Adds a card that plays into a file.
pub fn add_file(qemu: &mut Command, file: &Path) {
    // A comma in the path would end it otherwise.
    let path = file.display().to_string().replace(',', ",,");
    add_card(qemu, &format!("wav,path={path},out.frequency=48000"));
}

/// What such a file has: the left and the right side.
pub fn read(file: &Path) -> Result<Vec<[f64; 2]>> {
    /// Comes first. QEMU always writes the same one.
    const HEADER: usize = 44;
    let bytes = fs::read(file)?;
    let (samples, _) = bytes.get(HEADER..).unwrap_or_default().as_chunks();
    let number = |bytes| f64::from(i16::from_le_bytes(bytes));
    let samples = samples.iter();
    Ok(samples
        .map(|&[a, b, c, d]| [number([a, b]), number([c, d])])
        .collect())
}

/// How strong a tone is on one side: its largest amplitude in any tenth of a second.
fn strength(samples: &[[f64; 2]], side: usize, frequency: f64) -> f64 {
    let parts = samples.as_chunks::<4800>().0.iter().map(|part| {
        let (mut a, mut b) = (0.0, 0.0);
        for (i, sample) in part.iter().enumerate() {
            let angle = std::f64::consts::TAU * frequency * i as f64 / 48_000.0;
            a += sample[side] * angle.cos();
            b += sample[side] * angle.sin();
        }
        2.0 * a.hypot(b) / part.len() as f64
    });
    parts.fold(0.0, f64::max)
}

/// Checks that each side has its own tone, and not that of the other.
pub fn check_tones(file: &Path, tones: [f64; 2]) -> Result<()> {
    let samples = read(file)?;
    for side in 0..2 {
        let own = strength(&samples, side, tones[side]);
        let other = strength(&samples, side, tones[1 - side]);
        // A square wave of 8000 has a sine wave of 10186 in it.
        if !(9500.0..10_500.0).contains(&own) || other > own / 20.0 {
            return Err(format!(
                "side {side} has {own:.0} of its own tone and {other:.0} of the other, in {} samples",
                samples.len()
            )
            .into());
        }
    }
    Ok(())
}

/// How similar two parts are, whatever their volume: 1 means the same.
fn similarity(a: &[f64], b: &[f64]) -> f64 {
    let product = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let size = (product(a, a) * product(b, b)).sqrt();
    if size == 0.0 {
        0.0
    } else {
        product(a, b) / size
    }
}

fn steps(samples: &[f64]) -> Vec<f64> {
    samples.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// A sound from Doom's data, with 6000 samples in a second.
fn doom_sound(data: &[u8], name: &str) -> Option<Vec<f64>> {
    let number = |at: usize| Some(u32::from_le_bytes(*data.get(at..)?.first_chunk()?) as usize);
    let (count, directory) = (number(4)?, number(8)?);
    let mut entries = (0..count).map(|i| directory + 16 * i);
    let entry = entries.find(|at| {
        let own = data.get(at + 8..at + 16).unwrap_or_default();
        let length = own.iter().position(|b| *b == 0).unwrap_or(own.len());
        own[..length] == *name.as_bytes()
    })?;
    let (start, size) = (number(entry)?, number(entry + 4)?);
    let sound = data.get(start..start + size)?;
    let rate = f64::from(u16::from_le_bytes([sound[2], sound[3]]));
    // After the header, 16 samples aren't part of it.
    let samples = sound.get(8 + 16..size - 16)?;
    let length = samples.len() as f64 / rate * 6000.0;
    let part = rate / 6000.0;
    Some(
        (0..length as usize)
            .map(|i| {
                let from = (i as f64 * part) as usize;
                let to = ((i + 1) as f64 * part).ceil() as usize;
                let some = &samples[from..to.min(samples.len())];
                some.iter().map(|b| f64::from(*b) - 128.0).sum::<f64>() / some.len() as f64
            })
            .collect(),
    )
}

/// Checks that a sound from Doom's data is in a recording, with music all the time.
pub fn check_doom(file: &Path, data: &[u8], name: &str) -> Result<()> {
    let sound = doom_sound(data, name).ok_or("Doom's data doesn't have the sound")?;
    // The start is enough to tell sounds apart. On a busy computer, there can be gaps
    // later.
    let sound = &sound[..sound.len().min(480)];
    let samples = read(file)?;
    let (parts, _) = samples.as_chunks::<8>();
    let average = |part: &[[f64; 2]; 8]| part.iter().map(|[a, b]| a + b).sum::<f64>();
    let recording: Vec<f64> = parts.iter().map(average).collect();
    let tenths = recording.as_chunks::<600>().0;
    let loud = tenths
        .iter()
        .filter(|part| part.iter().any(|a| a.abs() > 1000.0));
    let loud = loud.count();
    if loud * 10 < tenths.len() * 9 || loud < 5 {
        return Err(format!(
            "only {loud} of {} tenths of a second have music",
            tenths.len()
        )
        .into());
    }
    // The music has lower tones, so it matters less in how one sample differs from the next.
    let (recording, sound) = (steps(&recording), steps(sound));
    let places = recording.windows(sound.len());
    let best = places
        .map(|place| similarity(place, &sound))
        .fold(0.0, f64::max);
    if best < 0.8 {
        return Err(format!(
            "the best match for {name} in {} samples is only {best:.2}",
            samples.len()
        )
        .into());
    }
    Ok(())
}
