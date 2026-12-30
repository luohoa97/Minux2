//! The encrypted home of the user who is logged in.
//!
//! It's in a container, which is a file of the main file service. Only this process has the
//! key for that, and the main service never sees what is in there. The service for accounts
//! gives the key to this one after it checked the password, and then forgets it. When the user
//! logs out, init ends this process and wipes all its memory.

use crate::{
    LOG, MEMORY, NUMBERS_PER_MILLISECOND, SPACE,
    disk::{self, AnyDisk},
    memory::Heap,
};
use abi::Error;
use ext2::Ext2;
use files_core::{
    server::{Client, Server},
    tree::{NUMBER_BITS, Node},
};
use homes::{BLOCKS, Container, ENDING, KEY, Key, SIZE, file::File};
use linked_list_allocator::LockedHeap;
use rt::{
    Endpoint, accounts, clock, date_at_boot,
    files::{Files, flags},
    random,
    service::EXTRAS,
};

/// The directory with the containers. It's where the image is for the main service.
const CONTAINERS: Endpoint = Endpoint(EXTRAS + 4);

/// The service that checked the password. It only gives the key to this one.
const ACCOUNTS: Endpoint = Endpoint(EXTRAS + 5);

/// Where the buffer goes that this shares with the main service. Nothing else in this program
/// uses these addresses.
const BUFFER: u64 = 0x51_0000_0000;

/// Only reading the header of the container needs more than a little of this.
const ROOM: usize = 256 * 1024;

/// How long a home from an older version may take to get larger at a login, in milliseconds. Init
/// waits for ten seconds before it thinks that this is stuck.
const GROW_WITHIN: u64 = 4000;

#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

/// A number for this file service that others don't have. It only keeps programs from mixing
/// up two of them by mistake.
pub fn number() -> Result<u64, Error> {
    let mut bytes = [0; 8];
    random::fill(&mut bytes).map_err(|_| Error::NoDevice)?;
    Ok(1 + u64::from_le_bytes(bytes) % (crate::programs::MAX_SERVICE - 1))
}

/// Opens the home. Call this only once.
pub fn open(
    nodes: &'static mut [Node],
    clients: &'static mut [Client],
    memory: Heap,
) -> Result<Server<'static, Heap, AnyDisk>, Error> {
    static mut ARENA: [u8; ROOM] = [0; ROOM];
    // SAFETY: this runs only once, and nothing else uses that.
    unsafe { ALLOCATOR.lock().init((&raw mut ARENA).cast(), ROOM) };
    let failed = |what: &dyn core::fmt::Debug| {
        let _ = LOG.line(format_args!("home: can't open it: {what:?}"));
        Error::NoDevice
    };

    let mut key = Key::new([0; KEY]);
    let user = accounts::home_key(ACCOUNTS, &mut key).map_err(|error| failed(&error))?;
    let user = user.as_str();
    // SAFETY: nothing else uses these addresses, and this runs once.
    let connected = unsafe { Files::connect(CONTAINERS, SPACE, MEMORY, BUFFER) };
    let (mut files, directory) = connected.map_err(|error| failed(&error))?;
    let mut path = [0; 32];
    let path = join(&mut path, user, ENDING).ok_or(Error::TooLong)?;
    let rights = flags::READ | flags::WRITE;
    let opened = files.open(directory, path, rights);
    let file = opened.map_err(|error| failed(&error))?;
    let mut size = files
        .status(file, b"")
        .map_err(|error| failed(&error))?
        .size;
    // Zeros at the end take no room. A home that already had this size once stays as it is.
    if size < SIZE && files.resize(file, SIZE).is_ok() {
        size = SIZE;
    }
    let container = Container::open(File { files, open: file }, size, &key);
    let container = container.map_err(|error| failed(&error))?;
    drop(key);

    let blocks = container.blocks();
    // SAFETY: a process opens either the disks or a home, and only once.
    let slots = unsafe { disk::slots() };
    let disk = Ext2::open(AnyDisk::Home(container), blocks, slots);
    let mut disk = disk.map_err(|error| failed(&error))?;
    disk.set_start_time(date_at_boot().try_into().unwrap_or(u32::MAX));
    if disk.was_repeated() {
        let _ = LOG.line(format_args!("home: finished what was in the journal"));
    }
    let (start, before) = (clock(), disk.blocks());
    let grown = homes::grow(&mut disk, blocks.min(BLOCKS), || {
        clock() - start < GROW_WITHIN
    });
    if let Err(why) = grown {
        // It's as good as before.
        let _ = LOG.line(format_args!("home: it can't get larger now: {why:?}"));
    }
    if disk.blocks() != before {
        let size = disk.blocks() / 256;
        let _ = LOG.line(format_args!("home: it has room for {size} MB now"));
    }
    // The upper half of all numbers, so that no file here has the same as one of the main
    // service.
    let first_number = 1 << (NUMBER_BITS - 1) | clock() * NUMBERS_PER_MILLISECOND;
    let mut server = Server::new(nodes, clients, memory, &[], first_number);
    let mounted = server.mount_home(user.as_bytes(), disk, |_, why| {
        // The log isn't encrypted, and lasts longer than this.
        let _ = LOG.line(format_args!("home: left out something: {why:?}"));
    });
    mounted.map_err(|error| failed(&error))?;
    let _ = LOG.line(format_args!("home: opened the one of {user}"));
    Ok(server)
}

fn join<'a>(room: &'a mut [u8], first: &str, second: &str) -> Option<&'a [u8]> {
    let length = first.len() + second.len();
    let place = room.get_mut(..length)?;
    place[..first.len()].copy_from_slice(first.as_bytes());
    place[first.len()..].copy_from_slice(second.as_bytes());
    Some(place)
}
