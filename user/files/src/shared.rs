//! Pages of files in `/usr` that programs map instead of reading them, so that each shared
//! library is in memory only once.
//!
//! These files never change while the system runs, and the programs can only read the pages. They
//! stay until this service ends, because the next program probably wants the same.

use crate::{LOG, MEMORY, SPACE, disk::AnyDisk, memory::Heap};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::slice;
use files_core::server::Server;
use rt::{
    files::{Failure, SHARED_PAGES},
    loader::add_tables,
    object::{copy, delete, make, map, unmap_pages},
    pool::{Account, USABLE},
};

/// This many pieces of files at most, since each takes a handle. That's 252 MB.
const MOST: usize = 512;
/// Of all memory for programs, one part of this many at most.
const PART: u64 = 4;

/// Where a new piece is while this service fills it. Nothing else here uses addresses like
/// that.
const WINDOW: u64 = 0x4c_0000_0000;
const _: () = assert!(SHARED_PAGES <= USABLE && SHARED_PAGES * FRAME_SIZE <= 1 << 21);

#[derive(Clone, Copy)]
struct Piece {
    file: u32,
    /// Its first page.
    page: u64,
    region: u64,
}

pub struct Shared {
    /// Where the memory comes from. Without a line `pool` in the service list, it's nothing.
    account: Account,
    pieces: [Option<Piece>; MOST],
    has_tables: bool,
}

impl Shared {
    pub const fn new(account: Account) -> Self {
        Self {
            account,
            pieces: [None; MOST],
            has_tables: false,
        }
    }

    /// Returns a new handle for the memory with a piece of an open file, and how many pages
    /// that has.
    pub fn get(
        &mut self,
        server: &mut Server<Heap, AnyDisk>,
        client: usize,
        open: u64,
        page: u64,
    ) -> Result<(u64, u64), Failure> {
        let (file, size) = server.unchanging(client, open)?;
        let pages = size.div_ceil(FRAME_SIZE);
        if page >= pages || !page.is_multiple_of(SHARED_PAGES) {
            return Err(Failure::BadArgument);
        }
        let count = (pages - page).min(SHARED_PAGES);
        let mut pieces = self.pieces.iter().flatten();
        let found = pieces.find(|piece| (piece.file, piece.page) == (file, page));
        let region = match found {
            Some(piece) => piece.region,
            None => {
                let free = self.pieces.iter().position(Option::is_none);
                let free = free.ok_or(Failure::NoSpace)?;
                let region = self.take(free as u64 + 1)?;
                let read = |to: &mut [u8]| {
                    let offset = page * FRAME_SIZE;
                    server.read(client, open, offset, to.len(), |at, from| {
                        to[at..at + from.len()].copy_from_slice(from);
                    })
                };
                if let Err(failure) = fill(region, count, read) {
                    delete(region)?;
                    let _ = self.account.give_back(free as u64 + 1);
                    return Err(failure);
                }
                if self.pieces.iter().all(Option::is_none) {
                    // Without this, programs have their own copies, and nobody would notice.
                    let _ = LOG.line(format_args!("files: programs share libraries"));
                }
                self.pieces[free] = Some(Piece { file, page, region });
                region
            }
        };
        Ok((copy(region, rights::READ | rights::GRANT, 0)?, count))
    }

    fn take(&mut self, mark: u64) -> Result<u64, Failure> {
        let no_space = |_| Failure::NoSpace;
        if !self.has_tables {
            add_tables(MEMORY, SPACE, WINDOW).map_err(no_space)?;
            self.has_tables = true;
        }
        let usage = self.account.usage().map_err(no_space)?;
        if usage.own >= usage.total / PART {
            return Err(Failure::NoSpace);
        }
        self.account.take(mark).map_err(no_space)
    }
}

/// Makes the frames of a new piece, and has `read` fill them. What it doesn't fill is zeros.
fn fill(
    region: u64,
    count: u64,
    read: impl FnOnce(&mut [u8]) -> Result<usize, Failure>,
) -> Result<(), Failure> {
    let mut mapped = 0;
    let mut add = || {
        while mapped < count {
            let frame = make(region, kind::FRAME)?;
            let place = WINDOW + mapped * FRAME_SIZE;
            // SAFETY: only this function uses the window, and it leaves nothing there.
            let result = unsafe { map(SPACE, frame, place, access::READ_WRITE) };
            delete(frame)?;
            result?;
            mapped += 1;
        }
        Ok::<_, Error>(())
    };
    let result = match add() {
        Ok(()) => {
            let length = (count * FRAME_SIZE) as usize;
            // SAFETY: that's what was just mapped, and nobody else has it yet.
            read(unsafe { slice::from_raw_parts_mut(WINDOW as *mut u8, length) }).map(|_| ())
        }
        Err(_) => Err(Failure::NoSpace),
    };
    // SAFETY: the slice is gone.
    unsafe { unmap_pages(SPACE, WINDOW, mapped) }?;
    result
}
