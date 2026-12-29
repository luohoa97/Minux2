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
use homes::{Container, ENDING, Failure, KEY, Key, Storage};
use linked_list_allocator::LockedHeap;
use rt::{
    Endpoint, clock, date_at_boot,
    files::{self, Files, Open, flags},
    home,
    names::look_up,
    random,
    service::EXTRAS,
};

/// The directory with the containers. It's where the image is for the main service.
const CONTAINERS: Endpoint = Endpoint(EXTRAS + 4);

/// The role of the service that checked the password.
const ACCOUNTS: &str = "accounts";

/// Where the buffer goes that this shares with the main service. Nothing else in this program
/// uses these addresses.
const BUFFER: u64 = 0x51_0000_0000;

/// Only reading the header of the container needs more than a little of this.
const ROOM: usize = 256 * 1024;

#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

/// A number for this file service that others don't have. It only keeps programs from mixing
/// up two of them by mistake.
pub fn number() -> Result<u64, Error> {
    let mut bytes = [0; 8];
    random::fill(&mut bytes).map_err(|_| Error::NoDevice)?;
    Ok(1 + u64::from_le_bytes(bytes) % (crate::programs::MAX_SERVICE - 1))
}

/// The file with the container.
pub struct Outer {
    files: Files,
    file: Open,
}

fn why(failure: files::Failure) -> Failure {
    match failure {
        files::Failure::NoSpace => Failure::Full,
        _ => Failure::Broken,
    }
}

impl Storage for Outer {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        match self.files.read(self.file, at, to).map_err(why)? {
            count if count == to.len() => Ok(()),
            _ => Err(Failure::Broken),
        }
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        match self.files.write(self.file, at, from).map_err(why)? {
            (count, _) if count == from.len() => Ok(()),
            _ => Err(Failure::Full),
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.files.save(self.file).map_err(why)
    }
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

    let accounts = look_up(ACCOUNTS).map_err(|error| failed(&error))?;
    let mut key = Key::new([0; KEY]);
    let (user, length) = home::ask(accounts, &mut key)?;
    let user = str::from_utf8(&user[..length]).map_err(|_| Error::BadArgument)?;
    // SAFETY: nothing else uses these addresses, and this runs once.
    let connected = unsafe { Files::connect(CONTAINERS, SPACE, MEMORY, BUFFER) };
    let (mut files, directory) = connected.map_err(|error| failed(&error))?;
    let mut path = [0; 32];
    let path = join(&mut path, user, ENDING).ok_or(Error::TooLong)?;
    let rights = flags::READ | flags::WRITE;
    let opened = files.open(directory, path, rights);
    let file = opened.map_err(|error| failed(&error))?;
    let size = files
        .status(file, b"")
        .map_err(|error| failed(&error))?
        .size;
    let container = Container::open(Outer { files, file }, size, &key);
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
