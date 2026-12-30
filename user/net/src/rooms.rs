//! The memory for the data of streams. It comes from the pool when there are more streams,
//! and goes back when nobody needs it.

use crate::{MEMORY, POOL, SPACE};
use abi::{Error, FRAME_SIZE, access, kind};
use net_core::stack::{MAX_ROOMS, Room, Stack};
use rt::{
    loader::add_tables,
    object::{delete, make, map, unmap_pages},
    pool::USABLE,
};

/// Where it is. Nothing else in this program uses addresses from here on.
const START: u64 = 0x30_0000_0000;

/// How many frames a room takes. Each is one piece of the pool.
const FRAMES: u64 = (size_of::<Room>() as u64).div_ceil(FRAME_SIZE);
const _: () = assert!(FRAMES <= USABLE);

pub struct Rooms(());

impl Rooms {
    pub fn new() -> Result<Self, Error> {
        // The page tables stay when the frames go.
        let mut address = START;
        while address < place(MAX_ROOMS) {
            add_tables(MEMORY, SPACE, address)?;
            address += FRAME_SIZE * 512;
        }
        Ok(Self(()))
    }

    /// Adds room for more streams, if all are in use. Without memory for that, there are
    /// no more.
    pub fn add(&mut self, stack: &mut Stack) {
        let Some(room) = stack.needs_room() else {
            return;
        };
        if map_room(room).is_err() {
            // Whatever is there already goes again.
            let _ = free_room(room);
            return;
        }
        // SAFETY: all of it is mapped, and only the stack uses it, until `free` hears that
        // it's done with it. Any bytes are fine, and these are zeros.
        stack.add_room(room, unsafe { &mut *(place(room) as *mut Room) });
    }

    /// Gives back what nobody used for a while.
    pub fn free(&mut self, stack: &mut Stack) -> Result<(), Error> {
        while let Some(room) = stack.take_room() {
            free_room(room)?;
        }
        Ok(())
    }
}

fn place(room: usize) -> u64 {
    START + room as u64 * FRAMES * FRAME_SIZE
}

/// What the pool calls it. 0 is for memory that stays.
fn mark(room: usize) -> u64 {
    room as u64 + 1
}

fn map_room(room: usize) -> Result<(), Error> {
    let region = POOL.take(mark(room))?;
    let result = (0..FRAMES).try_for_each(|page| {
        let frame = make(region, kind::FRAME)?;
        let address = place(room) + page * FRAME_SIZE;
        // SAFETY: nothing uses this address, because the stack doesn't have this room.
        let result = unsafe { map(SPACE, frame, address, access::READ_WRITE) };
        delete(frame)?;
        result
    });
    delete(region)?;
    result
}

fn free_room(room: usize) -> Result<(), Error> {
    // If only a part of it was there, this ends with an error after that. If the rest still
    // is, the pool says so.
    // SAFETY: the stack doesn't have it, or not any more.
    let _ = unsafe { unmap_pages(SPACE, place(room), FRAMES) };
    POOL.give_back(mark(room))
}
