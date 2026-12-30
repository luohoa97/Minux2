//! Finds devices on the PCI bus, for the drivers that init starts. Only init can use
//! the bus. A driver gets the registers of its own device, and nothing else.

use abi::{Error, FRAME_SIZE, init};
use rt::{
    loader::WINDOW,
    object::{map_registers, port_read_32, port_write_32, unmap},
    sleep,
};
use virtio::{Device, Location, MAX_PAGES};

/// Where to say which register of which device, and where to use it.
const ADDRESS: u16 = 0xcf8;
const DATA: u16 = 0xcfc;

const COMMAND: u8 = 0x04;
const BARS: u8 = 0x10;
const SUBSYSTEM: u8 = 0x2c;
const CAPABILITIES: u8 = 0x34;
const INTERRUPT: u8 = 0x3c;

/// Bits of the command register.
const MEMORY: u32 = 1 << 1;
/// Whether the device may use memory by itself.
const BUS_MASTER: u32 = 1 << 2;
const NO_INTERRUPTS: u32 = 1 << 10;
/// The number that virtio gives to graphics cards.
const GRAPHICS_CARD: u16 = 16;
/// Whether there is a list of capabilities, in the status after the command.
const HAS_CAPABILITIES: u32 = 1 << 20;

const VIRTIO: u32 = 0x1af4;
/// The first number of devices that only follow the new specification. Those before
/// can also do the old one, and say elsewhere what they are.
const MODERN: u32 = 0x1040;
/// The capability that says where the registers are.
const VENDOR: u32 = 9;

/// How often to look whether a device has stopped, with a pause in between.
const TRIES: u32 = 1000;

/// A virtio device.
#[derive(Clone, Copy)]
pub struct Found {
    slot: u32,
    kind: u16,
    pub location: Location,
    /// The interrupt line that the firmware chose, if there is one.
    pub line: Option<u16>,
}

fn select(slot: u32, register: u8) -> Result<(), Error> {
    let address = 1 << 31 | slot << 11 | u32::from(register & !3);
    port_write_32(init::PORTS, ADDRESS, address)
}

fn read(slot: u32, register: u8) -> Result<u32, Error> {
    select(slot, register)?;
    port_read_32(init::PORTS, DATA)
}

/// Sets the command register. The status shares its 32 bits, and zeros change nothing
/// there.
fn command(slot: u32, value: u32) -> Result<(), Error> {
    select(slot, COMMAND)?;
    port_write_32(init::PORTS, DATA, value)
}

/// Finds a device of a kind, after skipping some. Only looks at the first bus, where QEMU puts them.
pub fn find(kind: u16, mut skip: u8) -> Result<Option<Found>, Error> {
    for slot in 0..32 {
        let id = read(slot, 0)?;
        let number = id >> 16;
        if id & 0xffff != VIRTIO || !(0x1000..0x1080).contains(&number) {
            continue;
        }
        let this = match number.checked_sub(MODERN) {
            Some(kind) => kind,
            None => read(slot, SUBSYSTEM)? >> 16,
        };
        if this == u32::from(kind)
            && let Some(location) = locate(slot)?
        {
            let line = read(slot, INTERRUPT)? as u8;
            let found = Found {
                slot,
                kind,
                location,
                line: (1..16).contains(&line).then_some(line.into()),
            };
            match skip.checked_sub(1) {
                Some(left) => skip = left,
                None => return Ok(Some(found)),
            }
        }
    }
    Ok(None)
}

/// Looks where the registers are. There can be several ways to reach them, and the
/// first that works is the best.
fn locate(slot: u32) -> Result<Option<Location>, Error> {
    if read(slot, COMMAND)? & HAS_CAPABILITIES == 0 {
        return Ok(None);
    }
    // The common ones, those to notify, those of this kind, and the reason of an
    // interrupt, in memory.
    let (mut parts, mut multiplier) = ([None; 4], 0);
    let mut at = read(slot, CAPABILITIES)? as u8 & !3;
    // More don't fit, unless they go in circles.
    for _ in 0..48 {
        // The last one could still end outside.
        if !(0x40..=0xec).contains(&at) {
            break;
        }
        let head = read(slot, at)?;
        let i = match head >> 24 {
            1 => Some(0),
            2 => Some(1),
            4 => Some(2),
            3 => Some(3),
            _ => None,
        };
        if head & 0xff == VENDOR
            && let Some(i) = i
            && parts[i].is_none()
        {
            let bar = read(slot, at + 4)? as u8;
            let start = u64::from(read(slot, at + 8)?);
            let length = u64::from(read(slot, at + 12)?);
            if let Some(base) = base(slot, bar)? {
                parts[i] = Some((base + start, length));
                if i == 1 {
                    multiplier = u64::from(read(slot, at + 16)?);
                }
            }
        }
        at = (head >> 8) as u8 & !3;
    }
    let [Some(common), Some(notify), Some(device), Some(interrupt)] = parts else {
        return Ok(None);
    };
    let all = [common, notify, device, interrupt];
    let start = all.iter().map(|(start, _)| *start).min().unwrap_or(0) & !(FRAME_SIZE - 1);
    let end = all.iter().map(|(start, length)| start + length).max();
    let pages = (end.unwrap_or(0) - start).div_ceil(FRAME_SIZE);
    let location = Location {
        start,
        // The rest would only be for queues that no driver uses.
        pages: pages.min(MAX_PAGES),
        common: common.0 - start,
        notify: notify.0 - start,
        device: device.0 - start,
        multiplier,
        interrupt: interrupt.0 - start,
    };
    Ok(location.makes_sense().then_some(location))
}

/// Where the firmware put a part of a device's memory.
fn base(slot: u32, bar: u8) -> Result<Option<u64>, Error> {
    const IS_PORTS: u32 = 1;
    const IS_64_BIT: u32 = 4;
    if bar > 5 {
        return Ok(None);
    }
    let low = read(slot, BARS + 4 * bar)?;
    let high = match low & IS_64_BIT {
        0 => 0,
        _ if bar == 5 => return Ok(None),
        _ => read(slot, BARS + 4 * bar + 4)?,
    };
    let base = u64::from(high) << 32 | u64::from(low & !0xf);
    Ok((low & IS_PORTS == 0 && base != 0).then_some(base))
}

impl Found {
    /// Whether to leave this device to the reset of the whole computer, and only [`mute`] it
    /// before that.
    ///
    /// When a CPU resets a card that draws in 3D, QEMU uses OpenGL from the thread of that CPU,
    /// but its window belongs to another one. That one can lose OpenGL then, and QEMU crashes
    /// the next time that a driver starts. The reset of the whole computer uses the right
    /// thread. Seen with QEMU 11.1, and windows from GTK and SDL.
    ///
    /// [`mute`]: Self::mute
    pub fn waits_for_restart(&self) -> bool {
        self.kind == GRAPHICS_CARD
    }

    /// Keeps the device from using memory or taking commands, without a reset. It can still
    /// finish what it's in the middle of.
    pub fn mute(&self) -> Result<(), Error> {
        command(self.slot, MEMORY | NO_INTERRUPTS)
    }

    /// Makes the device let go of all memory, and keeps it from using any. Returns
    /// whether that worked. If not, the memory of its driver must never be used again.
    pub fn stop(&self) -> Result<bool, Error> {
        command(self.slot, MEMORY | BUS_MASTER | NO_INTERRUPTS)?;
        let Location { start, common, .. } = self.location;
        let page = common / FRAME_SIZE;
        // Only the page with the common registers.
        let location = Location {
            start: start + page * FRAME_SIZE,
            pages: 1,
            common: common % FRAME_SIZE,
            notify: 0,
            device: 0,
            multiplier: 0,
            interrupt: 0,
        };
        if !location.makes_sense() {
            return Ok(false);
        }
        let frame = location.start / FRAME_SIZE;
        // SAFETY: init loads no program right now, so nothing uses the window. It has
        // page tables, and nothing uses the device after it's unmapped.
        let stopped = unsafe {
            map_registers(init::SPACE, init::REGISTERS, WINDOW, frame)?;
            let device = Device::at(WINDOW, location);
            let mut tries = 0;
            let stopped = device.reset(|| {
                sleep(1);
                tries += 1;
                tries < TRIES
            });
            unmap(init::SPACE, WINDOW)?;
            stopped
        };
        command(self.slot, MEMORY | NO_INTERRUPTS)?;
        Ok(stopped)
    }

    /// Lets the device use memory again, for a driver that is about to start, and maybe
    /// interrupts.
    pub fn allow(&self, interrupts: bool) -> Result<(), Error> {
        let without = if interrupts { 0 } else { NO_INTERRUPTS };
        command(self.slot, MEMORY | BUS_MASTER | without)
    }
}
