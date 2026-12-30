//! A queue with many requests at a time, which the device finishes in any order. Each
//! has the same number of parts, such as a header and data.

use crate::{
    DEVICE_WRITES, Device, INDIRECT, NEXT, NO_INTERRUPT, Part, Problem, get, map_for_device, put,
};
use abi::FRAME_SIZE;
use core::sync::atomic::{Ordering, fence};

/// How many descriptors there usually are. Each part of a request takes one.
const USUAL_SIZE: usize = 64;

/// How many requests with this many parts there can be in a ring of the usual size.
pub const fn slots(parts: usize) -> usize {
    USUAL_SIZE / parts
}

/// With the usual size, the rest of the page is for the driver, from here on. A larger ring
/// needs all of it.
pub const RING_ROOM: usize = 2048;

/// `SIZE` is the number of descriptors, a power of two up to 128.
pub struct Ring<const PARTS: usize, const SIZE: usize = USUAL_SIZE> {
    number: u16,
    notify: u64,
    address: u64,
    physical: u64,
    /// How many requests there were, and how many of them are done. They wrap around.
    sent: u16,
    done: u16,
    /// A bit for each slot that the device has.
    busy: u128,
}

impl Device {
    /// Makes a queue with many slots out of a new frame.
    ///
    /// # Safety
    /// As for [`Self::queue`].
    pub unsafe fn ring<const PARTS: usize, const SIZE: usize>(
        &self,
        number: u16,
        interrupts: bool,
        space: u64,
        memory: u64,
        dma: u64,
        address: u64,
    ) -> Result<Ring<PARTS, SIZE>, Problem> {
        // There is a bit for each slot.
        const {
            assert!(PARTS >= 1 && PARTS <= SIZE && SIZE / PARTS <= 128 && SIZE.is_power_of_two());
            let end = Ring::<PARTS, SIZE>::USED + 6 + 8 * SIZE;
            assert!(
                end <= if SIZE <= USUAL_SIZE {
                    RING_ROOM
                } else {
                    FRAME_SIZE as usize
                }
            );
        };
        let notify = self.check_queue(number, SIZE as u16)?;
        // SAFETY: passed on to the caller.
        let physical = unsafe { map_for_device(space, memory, dma, address) }?.0;
        let parts = [0, Ring::<PARTS, SIZE>::AVAILABLE, Ring::<PARTS, SIZE>::USED]
            .map(|part| physical + part as u64);
        self.enable_queue(SIZE as u16, parts);
        let ring = Ring {
            number,
            notify,
            address,
            physical,
            sent: 0,
            done: 0,
            busy: 0,
        };
        if !interrupts {
            ring.set_interrupts(false);
        }
        Ok(ring)
    }
}

impl<const PARTS: usize, const SIZE: usize> Ring<PARTS, SIZE> {
    const SLOTS: usize = SIZE / PARTS;
    /// Where the parts are in the page. The descriptors come first.
    const AVAILABLE: usize = 16 * SIZE;
    const USED: usize = (Self::AVAILABLE + 6 + 2 * SIZE).next_multiple_of(4);

    fn put<T>(&self, at: usize, value: T) {
        // SAFETY: the page is mapped and only for this queue.
        unsafe { put(self.address, at, value) }
    }

    fn get<T: Copy>(&self, at: usize) -> T {
        // SAFETY: as above. Callers only read numbers.
        unsafe { get(self.address, at) }
    }

    /// The physical address of a place in the driver's part of the page.
    pub fn physical(&self, at: usize) -> u64 {
        assert!(SIZE <= USUAL_SIZE && (RING_ROOM..FRAME_SIZE as usize).contains(&at));
        self.physical + at as u64
    }

    /// Writes to the driver's part of the page.
    pub fn put_word(&self, at: usize, value: u32) {
        assert!(SIZE <= USUAL_SIZE && at >= RING_ROOM && at.is_multiple_of(4));
        self.put(at, value);
    }

    /// Reads from there. The device can write to it.
    pub fn word(&self, at: usize) -> u32 {
        assert!(SIZE <= USUAL_SIZE && at >= RING_ROOM && at.is_multiple_of(4));
        self.get(at)
    }

    /// Which slots the device has, as bits.
    pub fn busy(&self) -> u128 {
        self.busy
    }

    /// Whether the device should say when it's done with something. It can still do that a
    /// last time after this turned it off. After turning it on, look with
    /// [`Self::has_done`] if something came in between.
    pub fn set_interrupts(&self, on: bool) {
        self.put(Self::AVAILABLE, if on { 0 } else { NO_INTERRUPT });
        // The device must see that before anyone looks what it did.
        fence(Ordering::SeqCst);
    }

    /// Whether [`Self::take_done`] would return something.
    pub fn has_done(&self) -> bool {
        self.get::<u16>(Self::USED + 2) != self.done
    }

    /// Gives the device a request in a free slot. It may only look after
    /// [`Self::notify`].
    ///
    /// # Safety
    /// The device will use the memory of all parts. It must be from
    /// [`map_for_device`], or in the driver's part of this page.
    pub unsafe fn send(&mut self, slot: usize, parts: [Part; PARTS]) {
        assert!(slot < Self::SLOTS && self.busy & 1 << slot == 0);
        for (i, part) in parts.into_iter().enumerate() {
            let descriptor = PARTS * slot + i;
            let at = 16 * descriptor;
            let is_last = i + 1 == PARTS;
            let flags = if is_last { 0 } else { NEXT };
            let writes = if part.device_writes { DEVICE_WRITES } else { 0 };
            self.put(at, part.address);
            self.put(at + 8, part.length);
            self.put(at + 12, flags | writes);
            self.put(at + 14, if is_last { 0 } else { descriptor as u16 + 1 });
        }
        self.add(slot);
    }

    /// The same for a request with any number of parts. They are in a table of
    /// [`Self::table_entry`]s at this physical address, one after another. The device must
    /// have the feature [`TABLES`](crate::TABLES).
    ///
    /// # Safety
    /// As for [`Self::send`]. The table must be in such memory too, and stay as it is until
    /// the device is done.
    pub unsafe fn send_table(&mut self, slot: usize, table: u64, parts: usize) {
        assert!(slot < Self::SLOTS && self.busy & 1 << slot == 0 && parts > 0);
        let at = 16 * PARTS * slot;
        self.put(at, table);
        self.put(at + 8, 16 * parts as u32);
        self.put(at + 12, INDIRECT);
        self.put(at + 14, 0u16);
        self.add(slot);
    }

    /// Entry `i` of a table, as 32-bit words.
    pub fn table_entry(i: usize, part: Part, is_last: bool) -> [u32; 4] {
        let next = if is_last { 0 } else { i as u32 + 1 };
        let flags = if is_last { 0 } else { NEXT };
        let writes = if part.device_writes { DEVICE_WRITES } else { 0 };
        [
            part.address as u32,
            (part.address >> 32) as u32,
            part.length,
            u32::from(flags | writes) | next << 16,
        ]
    }

    /// Tells the device about the request in a slot.
    fn add(&mut self, slot: usize) {
        self.busy |= 1 << slot;
        let place = usize::from(self.sent) % SIZE;
        self.put(Self::AVAILABLE + 4 + 2 * place, (PARTS * slot) as u16);
        self.sent = self.sent.wrapping_add(1);
        // The device must see all of that before the new count.
        fence(Ordering::SeqCst);
        self.put(Self::AVAILABLE + 2, self.sent);
    }

    /// Tells the device to look for new requests.
    pub fn notify(&self) {
        fence(Ordering::SeqCst);
        // SAFETY: `check_queue` checked that this is one of the mapped registers.
        unsafe { (self.notify as *mut u16).write_volatile(self.number) };
    }

    /// Takes back a slot that the device is done with. Returns it, and how many bytes
    /// the device wrote.
    pub fn take_done(&mut self) -> Option<(usize, usize)> {
        if !self.has_done() {
            return None;
        }
        // What the device wrote before that is there, too.
        fence(Ordering::SeqCst);
        let at = Self::USED + 4 + 8 * (usize::from(self.done) % SIZE);
        let (first, written) = (self.get::<u32>(at), self.get::<u32>(at + 4));
        self.done = self.done.wrapping_add(1);
        let slot = first as usize / PARTS;
        assert!(slot < Self::SLOTS && self.busy & 1 << slot != 0);
        self.busy &= !(1 << slot);
        Some((slot, written as usize))
    }
}
