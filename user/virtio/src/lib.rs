//! Talks to the devices that virtual machines have, which are called virtio. This
//! is what all of them have in common, for their drivers and for init. It follows
//! version 1.2 of the specification, for devices on the PCI bus.
//!
//! These devices read and write memory by themselves, and can reach all of it. So
//! init and every driver of one are trusted with everything.

#![no_std]

mod ring;

pub use ring::{RING_ROOM, Ring, slots};

use abi::{Error, FRAME_SIZE, access, kind as object_kind};
use core::{
    fmt,
    sync::atomic::{Ordering, fence},
};
use rt::{
    loader::add_tables,
    object::{frame_address, make, map, map_registers},
};

/// What a device is.
pub mod kind {
    pub const NETWORK: u16 = 1;
    pub const DISK: u16 = 2;
    pub const GRAPHICS: u16 = 16;
    pub const SOUND: u16 = 25;
}

/// The environment variable where init puts the [`Location`].
pub const LOCATION: &str = "DEVICE";

/// Where the parts of a device's registers are. The physical addresses mean nothing
/// without a capability for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    /// The address of the first page.
    pub start: u64,
    pub pages: u64,
    /// Where each part is from the start.
    pub common: u64,
    pub notify: u64,
    pub device: u64,
    /// The distance between the places to notify each queue.
    pub multiplier: u64,
    /// Where the driver finds out why there was an interrupt.
    pub interrupt: u64,
}

/// More make no sense for the devices so far.
pub const MAX_PAGES: u64 = 16;

/// How large the part for all devices is.
const COMMON_SIZE: u64 = 56;

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            start,
            pages,
            common,
            notify,
            device,
            multiplier,
            interrupt,
        } = self;
        write!(
            f,
            "{start:x} {pages:x} {common:x} {notify:x} {device:x} {multiplier:x} {interrupt:x}"
        )
    }
}

impl Location {
    /// Reads what [`fmt::Display`] writes.
    pub fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split(' ').map(|n| u64::from_str_radix(n, 16).ok());
        let mut next = || numbers.next().flatten();
        Some(Self {
            start: next()?,
            pages: next()?,
            common: next()?,
            notify: next()?,
            device: next()?,
            multiplier: next()?,
            interrupt: next()?,
        })
    }

    /// Whether the registers lie within the pages.
    pub fn makes_sense(&self) -> bool {
        let size = self.pages * FRAME_SIZE;
        let fits = |start: u64, length| start.is_multiple_of(4) && start + length <= size;
        // This one is a single byte, at any place.
        let interrupt_fits = self.interrupt < size;
        self.start.is_multiple_of(FRAME_SIZE)
            && (1..=MAX_PAGES).contains(&self.pages)
            && fits(self.common, COMMON_SIZE)
            && fits(self.notify, 4)
            && fits(self.device, 8)
            && interrupt_fits
    }
}

/// Bits of the status.
mod status {
    pub const ACKNOWLEDGE: u8 = 1;
    pub const DRIVER: u8 = 2;
    pub const DRIVER_OK: u8 = 4;
    pub const FEATURES_OK: u8 = 8;
}

// The registers that all devices have.
const FEATURES_SELECT: u64 = 0;
const FEATURES: u64 = 4;
const DRIVER_FEATURES_SELECT: u64 = 8;
const DRIVER_FEATURES: u64 = 12;
const STATUS: u64 = 20;
const QUEUE_SELECT: u64 = 22;
const QUEUE_SIZE: u64 = 24;
const QUEUE_ENABLE: u64 = 28;
const QUEUE_NOTIFY: u64 = 30;
/// Three addresses of 8 bytes each, for the parts of a queue.
const QUEUE_PARTS: u64 = 32;

/// The device follows the specification since version 1.
const VERSION_1: u64 = 1 << 32;

/// The registers of a device, mapped in this program.
pub struct Device {
    location: Location,
    address: u64,
}

/// The device doesn't do what the specification says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Unsupported,
    Kernel(Error),
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self::Kernel(error)
    }
}

impl Device {
    /// Maps the registers, with page tables from `memory`.
    ///
    /// # Safety
    /// Nothing else in this program may use the [`MAX_PAGES`] pages from `address`
    /// on, as long as this exists.
    pub unsafe fn map(
        registers: u64,
        space: u64,
        memory: u64,
        address: u64,
        location: Location,
    ) -> Result<Self, Problem> {
        if !location.makes_sense() {
            return Err(Problem::Unsupported);
        }
        for page in 0..location.pages {
            let to = address + page * FRAME_SIZE;
            let frame = location.start / FRAME_SIZE + page;
            // SAFETY: the caller promises that nothing uses it.
            let map = || unsafe { map_registers(space, registers, to, frame) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(memory, space, to)?;
                    map()?;
                }
                result => result?,
            }
        }
        Ok(Self { location, address })
    }

    /// For registers that are already mapped.
    ///
    /// # Safety
    /// The location must make sense, and all its pages must be mapped at `address`, as
    /// long as this exists.
    pub unsafe fn at(address: u64, location: Location) -> Self {
        Self { location, address }
    }

    fn read<T>(&self, register: u64) -> T {
        // SAFETY: `makes_sense` checked that it's in a page that `map` mapped. Reading
        // a register can't break anything here.
        unsafe { ((self.address + register) as *const T).read_volatile() }
    }

    fn write<T>(&self, register: u64, value: T) {
        // SAFETY: as above. What the device does with the memory that it's told about
        // is up to `Queue`.
        unsafe { ((self.address + register) as *mut T).write_volatile(value) }
    }

    fn common(&self, register: u64) -> u64 {
        self.location.common + register
    }

    /// Makes the device forget everything, and waits until it has let go of all
    /// memory. `wait` runs in between, and says whether to go on. Returns whether it
    /// worked.
    ///
    /// Leaves a device alone that nobody used since its last reset. A reset of the graphics
    /// card can hang QEMU: it waits for QEMU's window, which can wait for this CPU.
    pub fn reset(&self, mut wait: impl FnMut() -> bool) -> bool {
        if self.read::<u8>(self.common(STATUS)) == 0 {
            return true;
        }
        self.write(self.common(STATUS), 0u8);
        while self.read::<u8>(self.common(STATUS)) != 0 {
            if !wait() {
                return false;
            }
        }
        true
    }

    /// Starts to set up a device after a reset. Returns those of the `wanted` features
    /// that it has.
    pub fn negotiate(&self, wanted: u64) -> Result<u64, Problem> {
        let mut state = status::ACKNOWLEDGE;
        self.write(self.common(STATUS), state);
        state |= status::DRIVER;
        self.write(self.common(STATUS), state);
        let mut features = 0;
        for half in 0..2u32 {
            self.write(self.common(FEATURES_SELECT), half);
            let some: u32 = self.read(self.common(FEATURES));
            features |= u64::from(some) << (32 * half);
        }
        if features & VERSION_1 == 0 {
            return Err(Problem::Unsupported);
        }
        features &= wanted | VERSION_1;
        for half in 0..2u32 {
            self.write(self.common(DRIVER_FEATURES_SELECT), half);
            let some = (features >> (32 * half)) as u32;
            self.write(self.common(DRIVER_FEATURES), some);
        }
        state |= status::FEATURES_OK;
        self.write(self.common(STATUS), state);
        // It can refuse, for example if there is one that it can't do without.
        if self.read::<u8>(self.common(STATUS)) & status::FEATURES_OK == 0 {
            return Err(Problem::Unsupported);
        }
        Ok(features)
    }

    /// Selects a queue, and returns the address to notify it.
    fn check_queue(&self, number: u16, size: u16) -> Result<u64, Problem> {
        self.write(self.common(QUEUE_SELECT), number);
        if self.read::<u16>(self.common(QUEUE_SIZE)) < size {
            return Err(Problem::Unsupported);
        }
        let notify: u16 = self.read(self.common(QUEUE_NOTIFY));
        let notify = self.location.notify + u64::from(notify) * self.location.multiplier;
        if notify + 2 > self.location.pages * FRAME_SIZE || !notify.is_multiple_of(2) {
            return Err(Problem::Unsupported);
        }
        Ok(self.address + notify)
    }

    /// Tells the device where the parts of the selected queue are.
    fn enable_queue(&self, size: u16, parts: [u64; 3]) {
        self.write(self.common(QUEUE_SIZE), size);
        for (i, part) in parts.into_iter().enumerate() {
            let place = self.common(QUEUE_PARTS) + 8 * i as u64;
            self.write(place, part as u32);
            self.write(place + 4, (part >> 32) as u32);
        }
        self.write(self.common(QUEUE_ENABLE), 1u16);
    }

    /// Makes a queue out of a new frame. `address` is where to map that, and `dma`
    /// allows asking where it is.
    ///
    /// # Safety
    /// As for [`Self::map`], for one page. It must stay mapped, and init must reset the
    /// device before it frees the memory.
    pub unsafe fn queue(
        &self,
        number: u16,
        space: u64,
        memory: u64,
        dma: u64,
        address: u64,
    ) -> Result<Queue, Problem> {
        let notify = self.check_queue(number, SIZE)?;
        // SAFETY: passed on to the caller.
        let physical = unsafe { map_for_device(space, memory, dma, address) }?.0;
        self.enable_queue(
            SIZE,
            [0, AVAILABLE, USED].map(|part| physical + part as u64),
        );
        let queue = Queue {
            number,
            notify,
            address,
            physical,
            sent: 0,
        };
        queue.put(AVAILABLE, NO_INTERRUPT);
        Ok(queue)
    }

    /// Ends the setup.
    pub fn start(&self) {
        let state: u8 = self.read(self.common(STATUS));
        self.write(self.common(STATUS), state | status::DRIVER_OK);
    }

    /// Lets the device stop its interrupt. Call this before the kernel turns the line
    /// on again.
    pub fn take_interrupt(&self) {
        let _: u8 = self.read(self.location.interrupt);
    }

    /// Reads a register that only this kind of device has. There are at least 8 bytes.
    pub fn read_own(&self, register: u64) -> u32 {
        assert!(register.is_multiple_of(4) && register <= 4);
        self.read(self.location.device + register)
    }

    /// Writes to such a register.
    pub fn write_own(&self, register: u64, value: u32) {
        assert!(register.is_multiple_of(4) && register <= 4);
        self.write(self.location.device + register, value);
    }
}

/// Makes a frame of zeros that a device can use, and maps it. Returns its physical
/// address and its handle.
///
/// # Safety
/// Nothing in this program may use the page at `address`. The device must be reset
/// before the memory is freed.
pub unsafe fn map_for_device(
    space: u64,
    memory: u64,
    dma: u64,
    address: u64,
) -> Result<(u64, u64), Error> {
    let frame = make(memory, object_kind::FRAME)?;
    // SAFETY: passed on to the caller.
    let physical = unsafe { share_with_device(space, memory, dma, frame, address) }?;
    Ok((physical, frame))
}

/// Maps a frame that another program shares, so that a device can use it. Returns its
/// physical address. The memory can't be freed as long as it's mapped.
///
/// # Safety
/// As for [`map_for_device`]. It must stay mapped until the device is reset.
pub unsafe fn share_with_device(
    space: u64,
    memory: u64,
    dma: u64,
    frame: u64,
    address: u64,
) -> Result<u64, Error> {
    // SAFETY: passed on to the caller.
    let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
    match map() {
        Err(Error::NoPageTable) => {
            add_tables(memory, space, address)?;
            map()?;
        }
        result => result?,
    }
    frame_address(dma, frame)
}

/// How many parts a request can have.
const SIZE: u16 = 8;
/// Where the parts of a queue are in its page. The descriptors come first.
const AVAILABLE: usize = 16 * SIZE as usize;
const USED: usize = 192;
const _: () = assert!(AVAILABLE + 6 + 2 * SIZE as usize <= USED);
const _: () = assert!(USED + 6 + 8 * SIZE as usize <= QUEUE_ROOM);

/// The rest of a queue's page is for the driver, from here on.
pub const QUEUE_ROOM: usize = 512;

/// Flag of the available ring: the driver looks by itself.
const NO_INTERRUPT: u16 = 1;

const NEXT: u16 = 1;
const DEVICE_WRITES: u16 = 2;
const INDIRECT: u16 = 4;

/// The device can read the parts of a request from a table elsewhere. See
/// [`Ring::send_table`].
pub const TABLES: u64 = 1 << 28;

/// A part of a request.
#[derive(Clone, Copy)]
pub struct Part {
    /// The physical address.
    pub address: u64,
    pub length: u32,
    /// Whether the device writes there. Otherwise it reads. Those must come last.
    pub device_writes: bool,
}

/// Writes to a page that a device can use at the same time, so there can be no
/// references to it.
///
/// # Safety
/// The page must be mapped, and only for a queue.
unsafe fn put<T>(page: u64, at: usize, value: T) {
    assert!(at + size_of::<T>() <= FRAME_SIZE as usize);
    // SAFETY: it's inside the page.
    unsafe { ((page + at as u64) as *mut T).write_volatile(value) }
}

/// Reads from such a page.
///
/// # Safety
/// As for [`put`], and any bytes there must make a `T`.
unsafe fn get<T: Copy>(page: u64, at: usize) -> T {
    assert!(at + size_of::<T>() <= FRAME_SIZE as usize);
    // SAFETY: it's inside the page.
    unsafe { ((page + at as u64) as *const T).read_volatile() }
}

/// Requests for a device, one at a time.
pub struct Queue {
    number: u16,
    notify: u64,
    address: u64,
    physical: u64,
    /// How many requests there were. It wraps around, as the device's count does.
    sent: u16,
}

impl Queue {
    fn put<T>(&self, at: usize, value: T) {
        // SAFETY: the page is mapped and only for this queue.
        unsafe { put(self.address, at, value) }
    }

    fn get<T: Copy>(&self, at: usize) -> T {
        // SAFETY: as above. Callers only read numbers.
        unsafe { get(self.address, at) }
    }

    /// Writes to the driver's part of the page, which starts at [`QUEUE_ROOM`].
    pub fn put_byte(&self, at: usize, value: u8) {
        assert!(at >= QUEUE_ROOM);
        self.put(at, value);
    }

    pub fn get_byte(&self, at: usize) -> u8 {
        self.get(at)
    }

    /// The physical address of a place in the page.
    pub fn physical(&self, at: usize) -> u64 {
        self.physical + at as u64
    }

    /// Gives the device a request. The last one must be done.
    ///
    /// # Safety
    /// The device will use the memory of all parts. It must be from
    /// [`map_for_device`] or [`share_with_device`], or in the driver's part of this page.
    pub unsafe fn send(&mut self, parts: &[Part]) {
        assert!(self.is_done() && (1..=usize::from(SIZE)).contains(&parts.len()));
        for (i, part) in parts.iter().enumerate() {
            let at = 16 * i;
            let is_last = i + 1 == parts.len();
            let flags = if is_last { 0 } else { NEXT };
            let writes = if part.device_writes { DEVICE_WRITES } else { 0 };
            self.put(at, part.address);
            self.put(at + 8, part.length);
            self.put(at + 12, flags | writes);
            self.put(at + 14, if is_last { 0 } else { i as u16 + 1 });
        }
        // Every request starts with the first descriptor.
        self.put(AVAILABLE + 4 + 2 * usize::from(self.sent % SIZE), 0u16);
        self.sent = self.sent.wrapping_add(1);
        // The device must see all of that before the new count.
        fence(Ordering::SeqCst);
        self.put(AVAILABLE + 2, self.sent);
        fence(Ordering::SeqCst);
        // SAFETY: `Device::queue` checked that this is one of the mapped registers.
        unsafe { (self.notify as *mut u16).write_volatile(self.number) };
    }

    /// Whether the device is done with the last request.
    pub fn is_done(&self) -> bool {
        let done = self.get::<u16>(USED + 2) == self.sent;
        // What the device wrote before that is there, too.
        fence(Ordering::SeqCst);
        done
    }
}
