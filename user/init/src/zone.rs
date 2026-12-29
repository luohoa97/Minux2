//! The time zone of the computer that runs the virtual machine. `cargo xtask run` gives it
//! to QEMU, which passes it on through its "fw_cfg" device.

use abi::{Error, init};
use rt::object::{port_read, port_write_16};

/// Selects what to read.
const SELECT: u16 = 0x510;
/// Each read returns the next byte.
const DATA: u16 = 0x511;
const SIGNATURE: u16 = 0;
const DIRECTORY: u16 = 0x19;
const NAME: &[u8] = b"opt/minux/time-zone";
/// More than QEMU ever has. Without this, a broken device could keep init busy forever.
const MAX_ENTRIES: u32 = 256;

/// Room for the zone.
pub type Buffer = [u8; 64];

/// The zone as in the variable `TZ`, such as `AEST-10AEDT,M10.1.0,M4.1.0/3`. Nothing if
/// this isn't QEMU, or if nobody told it.
pub fn find(buffer: &mut Buffer) -> Option<&str> {
    let length = read(buffer).ok()??;
    let zone = &buffer[..length];
    let is_plain = |byte: &u8| byte.is_ascii_graphic();
    if zone.is_empty() || !zone.iter().all(is_plain) {
        return None;
    }
    str::from_utf8(zone).ok()
}

fn read(buffer: &mut Buffer) -> Result<Option<usize>, Error> {
    select(SIGNATURE)?;
    if next::<4>()? != *b"QEMU" {
        return Ok(None);
    }
    select(DIRECTORY)?;
    let count = u32::from_be_bytes(next()?);
    for _ in 0..count.min(MAX_ENTRIES) {
        let size = u32::from_be_bytes(next()?) as usize;
        let selector = u16::from_be_bytes(next()?);
        let _reserved = next::<2>()?;
        let name = next::<56>()?;
        if name.split(|byte| *byte == 0).next() != Some(NAME) {
            continue;
        }
        let Some(zone) = buffer.get_mut(..size) else {
            return Ok(None);
        };
        select(selector)?;
        for byte in zone {
            *byte = port_read(init::PORTS, DATA)?;
        }
        return Ok(Some(size));
    }
    Ok(None)
}

fn select(what: u16) -> Result<(), Error> {
    port_write_16(init::PORTS, SELECT, what)
}

fn next<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    for byte in &mut bytes {
        *byte = port_read(init::PORTS, DATA)?;
    }
    Ok(bytes)
}
