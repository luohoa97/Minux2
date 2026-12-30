//! Finds out from the firmware's ACPI tables how to turn a computer off, how to restart
//! it, where its power button is, and where its TPM is. The tables also have programs for harder things,
//! which nothing here runs. This only reads numbers, and uses no hardware.

#![cfg_attr(not(test), no_std)]

#[cfg(test)]
mod tests;

/// The physical memory with the tables.
pub trait Memory {
    /// Fails if some of it isn't there.
    fn read(&mut self, address: u64, to: &mut [u8]) -> Option<()>;
}

/// No table is larger than this. The rest would be a mistake.
const MAX_TABLE: u32 = 1 << 20;
const HEADER: usize = 36;

/// Bits of a control register.
const ACPI_WORKS: u16 = 1;
const SLEEP_TYPE: u16 = 7 << 10;
const SLEEP_NOW: u16 = 1 << 13;
/// The power button, in the registers for events.
pub const BUTTON: u16 = 1 << 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    /// One or two control registers, 16 bits each.
    pub control: [Option<u16>; 2],
    /// What to write there for "off", one for each.
    kinds: [u8; 2],
    /// A port and a byte that make the firmware leave those to us, if that's needed.
    pub enable: Option<(u16, u8)>,
    /// The ports that say what happened, and those that choose what counts, if there is a
    /// simple power button.
    pub button: Option<(u16, u16)>,
    /// A port and a byte that restart the computer.
    pub reset: Option<(u16, u8)>,
}

impl Power {
    /// What to write to the control register `i` to turn the computer off.
    pub fn off(&self, i: usize, now: u16) -> u16 {
        now & !(SLEEP_TYPE | SLEEP_NOW) | u16::from(self.kinds[i] & 7) << 10 | SLEEP_NOW
    }

    /// Whether the firmware has left this register to us.
    pub fn works(control: u16) -> bool {
        control & ACPI_WORKS != 0
    }
}

/// Follows the tables from the address where they start to the one with this name. Returns where
/// that is, and its length.
fn follow(start: u64, name: &[u8; 4], memory: &mut impl Memory) -> Option<(u64, u32)> {
    let mut root = [0; 36];
    memory.read(start, &mut root[..20])?;
    if root[..8] != *b"RSD PTR " || sum(&root[..20]) != 0 {
        return None;
    }
    let is_new = root[15] >= 2 && memory.read(start, &mut root).is_some() && sum(&root) == 0;
    let new = if is_new { u64_at(&root, 24) } else { 0 };
    let (list, wide) = match new {
        0 => (u64::from(u32_at(&root, 16)), false),
        new => (new, true),
    };
    let length = table(list, if wide { b"XSDT" } else { b"RSDT" }, memory)?;
    let size = if wide { 8 } else { 4 };
    for at in (HEADER as u64..u64::from(length)).step_by(size) {
        let mut entry = [0; 8];
        memory.read(list + at, &mut entry[..size])?;
        let entry = u64::from_le_bytes(entry);
        if let Some(length) = table(entry, name, memory) {
            return Some((entry, length));
        }
    }
    None
}

/// Finds the registers of a TPM 2.0. Nothing if there is none, or one that works in another way
/// than with a buffer in the same page.
pub fn find_tpm(start: u64, memory: &mut impl Memory) -> Option<u64> {
    const HAS_BUFFER: u32 = 7;
    /// Where the part for commands is in the page. Before that is what decides who may use it.
    const COMMANDS: u64 = 0x40;
    let (address, length) = follow(start, b"TPM2", memory)?;
    let mut tpm = [0; 52];
    if (length as usize) < tpm.len() {
        return None;
    }
    memory.read(address, &mut tpm)?;
    let registers = u64_at(&tpm, 40).checked_sub(COMMANDS)?;
    let fits = u32_at(&tpm, 48) == HAS_BUFFER && registers.is_multiple_of(4096) && registers != 0;
    fits.then_some(registers)
}

/// Finds out how the computer turns off, from the address where the tables start.
pub fn find(start: u64, memory: &mut impl Memory) -> Option<Power> {
    let (address, length) = follow(start, b"FACP", memory)?;
    // Old versions are shorter, and what they miss is zero.
    let mut fixed = [0; 148];
    let length = fixed.len().min(length as usize);
    memory.read(address, &mut fixed[..length])?;

    let port = |at| u16::try_from(u32_at(&fixed, at)).ok().filter(|p| *p != 0);
    let flags = u32_at(&fixed, 112);
    const BUTTON_IS_COMPLEX: u32 = 1 << 4;
    const HAS_RESET: u32 = 1 << 10;
    const IS_PORT: u8 = 1;
    let more = match u64_at(&fixed, 140) {
        0 => u64::from(u32_at(&fixed, 40)),
        more => more,
    };
    let events = port(56).filter(|_| flags & BUTTON_IS_COMPLEX == 0);
    let reset = (flags & HAS_RESET != 0 && fixed[116] == IS_PORT)
        .then(|| u16::try_from(u64_at(&fixed, 120)).ok())
        .flatten();
    Some(Power {
        control: [port(64), port(68)],
        kinds: kinds(more, memory)?,
        enable: port(48).zip(Some(fixed[52]).filter(|value| *value != 0)),
        button: events.and_then(|port| Some((port, port.checked_add(u16::from(fixed[88] / 2))?))),
        reset: reset.zip(Some(fixed[128])),
    })
    .filter(|power| power.control[0].is_some())
}

/// Checks that a table is there, and returns its length.
fn table(address: u64, name: &[u8; 4], memory: &mut impl Memory) -> Option<u32> {
    let mut head = [0; 8];
    memory.read(address, &mut head)?;
    let length = u32_at(&head, 4);
    if head[..4] != *name || !(HEADER as u32..=MAX_TABLE).contains(&length) {
        return None;
    }
    let mut total = 0u8;
    let mut part = [0; 64];
    for at in (0..length).step_by(part.len()) {
        let part = &mut part[..64.min((length - at) as usize)];
        memory.read(address + u64::from(at), part)?;
        total = total.wrapping_add(sum(part));
    }
    (total == 0).then_some(length)
}

/// Finds the two numbers for "off" in the large table. They're in a package with a fixed
/// name, so nothing needs to run for that.
fn kinds(address: u64, memory: &mut impl Memory) -> Option<[u8; 2]> {
    /// The most that belongs to the package here, name included.
    const PACKAGE: usize = 16;
    const STEP: usize = 112;
    let length = table(address, b"DSDT", memory)?;
    for at in (HEADER as u32..length).step_by(STEP) {
        // The end of each part is in the next one too.
        let mut part = [0; STEP + PACKAGE];
        let there = part.len().min((length - at) as usize);
        memory.read(address + u64::from(at), &mut part[..there])?;
        let mut places = part[..there].windows(4).take(STEP).enumerate();
        while let Some((i, _)) = places.find(|(_, name)| *name == b"_S5_") {
            if let Some(kinds) = package(&part[i + 4..there]) {
                return Some(kinds);
            }
        }
    }
    None
}

/// The first two numbers of a package. All are small.
fn package(bytes: &[u8]) -> Option<[u8; 2]> {
    const IS_PACKAGE: u8 = 0x12;
    const IS_BYTE: u8 = 0x0a;
    let mut bytes = bytes.iter().copied();
    if bytes.next()? != IS_PACKAGE {
        return None;
    }
    // The upper bits say how many more bytes the length has.
    for _ in 0..bytes.next()? >> 6 {
        bytes.next()?;
    }
    let count = bytes.next()?;
    let mut number = || match bytes.next()? {
        small @ (0 | 1) => Some(small),
        IS_BYTE => bytes.next(),
        _ => None,
    };
    let first = number()?;
    // With just one, it's for both.
    Some([first, if count > 1 { number()? } else { first }])
}

fn sum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |sum, byte| sum.wrapping_add(*byte))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(core::array::from_fn(|i| bytes[at + i]))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(core::array::from_fn(|i| bytes[at + i]))
}
