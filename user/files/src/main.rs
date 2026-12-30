//! The file service. It keeps files in memory, and `/var` and changes to
//! `/etc` on the disk if there is one.
//! The first files come from an archive in the image, and those of `/usr` from another
//! disk, which is checked against a list in the image. What programs may do with
//! them is decided in `files-core`. This half moves names and contents between
//! that and the programs, as [`rt::files`] describes.
//!
//! The same program also has the encrypted home of a user, see [`home`]. That is another
//! process, which knows nothing of all this.
//!
//! It trusts nobody but init, which says who gets which directory. A capability
//! for this service that didn't come from here can do nothing.

#![no_std]
#![no_main]

mod disk;
mod home;
mod memory;
mod programs;
mod shared;

use abi::{Error, rights};
use core::{num::NonZeroU32, ops::RangeInclusive};
use disk::AnyDisk;
use files_core::{
    server::{Client, Grant, Server},
    tree::{MAX_NODES, Node},
};
use memory::Heap;
use programs::{MAX_PROGRAMS, Programs, is_connection};
use rt::{
    Extra, Log, Message, Received, clock, date_at_boot,
    files::{
        ADOPT, ADOPTED, BUFFER_SIZE, CLOSE, CONNECT, END, EXPECT, FRAME, Failure, GRANT, HOMES,
        LIST, LOCK, MAKE, MAKE_DIRECTORY, MAX_GRANT_PATH, MAX_PATH, OK, OPEN, PAGES, READ, REMOVE,
        RENAME, RESIZE, ROOM, ROOT, SAVE, SET_MODE, SHARE, STATUS, SYNC, WRITE, node,
    },
    loader::map_whole_file,
    object::{copy, delete},
    pool::Account,
    reply_with,
    service::{self, CALLS, EXTRAS},
};
use shared::Shared;

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make grants and connections from.
const ENDPOINT: u64 = EXTRAS + 3;
const IMAGE: u64 = EXTRAS + 4;
/// The list of what is in `/usr`.
const USR_LIST: u64 = EXTRAS + 5;
/// Where the memory for [`Shared`] comes from.
const POOL: Account = Account(EXTRAS + 6);

/// Where the image's files go. Nothing else here uses addresses like that.
const IMAGE_START: u64 = 0x40_0000_0000;
const USR_LIST_START: u64 = 0x48_0000_0000;

/// How often it looks for programs that are gone, in milliseconds.
const CHECK_EVERY: NonZeroU32 = NonZeroU32::new(500).unwrap();
/// How long changes to the disk wait until they are safe, in milliseconds. Programs can't
/// use files meanwhile, so if a disk is slow at this, they wait [`PAUSE`] times as long as
/// it took the last time, within these limits.
const SAVE_AFTER: RangeInclusive<u64> = 500..=5000;
const PAUSE: u64 = 10;

/// Marks the badge of a grant. Init's own badges are small numbers.
const IS_GRANT: u64 = 1 << 62;
const _: () = assert!(Grant::BITS < 62);

/// There are never this many new files in a millisecond.
const NUMBERS_PER_MILLISECOND: u64 = 1 << 10;

/// The argument for the service that has a user's encrypted home.
const HOME: usize = 1;

fn main(argument: usize) -> u64 {
    match run(argument == HOME) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

/// What a call gets back, unless it failed.
#[derive(Default)]
struct Answer {
    words: [u64; 4],
    /// A new capability for the caller, and the rights to pass on.
    send: Option<(u64, u8)>,
}

impl From<[u64; 2]> for Answer {
    fn from([a, b]: [u64; 2]) -> Self {
        Self {
            words: [a, b, 0, 0],
            send: None,
        }
    }
}

struct Service {
    server: Server<'static, Heap, AnyDisk>,
    programs: Programs,
    shared: &'static mut Shared,
    /// Copies of paths, because programs can change what they share at any time.
    paths: &'static mut [u8; 2 * MAX_PATH],
    /// Whether the computer is about to turn off.
    closed: bool,
}

fn run(is_home: bool) -> Result<(), Error> {
    // Too large for the stack.
    static mut NODES: [Node; MAX_NODES] = [Node::FREE; MAX_NODES];
    static mut CLIENTS: [Client; MAX_PROGRAMS] = [Client::NEW; MAX_PROGRAMS];
    static mut PATHS: [u8; 2 * MAX_PATH] = [0; 2 * MAX_PATH];
    static mut SHARED: Shared = Shared::new(POOL);
    let (nodes, clients, paths) = (&raw mut NODES, &raw mut CLIENTS, &raw mut PATHS);
    // SAFETY: this function runs once, and nothing else uses them.
    let (nodes, clients, paths) = unsafe { (&mut *nodes, &mut *clients, &mut *paths) };
    let shared = &raw mut SHARED;
    // SAFETY: as above.
    let shared = unsafe { &mut *shared };

    // Those that `Heap` leaves are for files.
    let programs = Programs::new(if is_home { home::number()? } else { 0 })?;
    let memory = Heap::new();
    let server = match is_home {
        true => home::open(nodes, clients, memory)?,
        false => open_system(nodes, clients, memory),
    };
    let mut disk_works = true;
    let mut service = Service {
        server,
        programs,
        shared,
        paths,
        closed: false,
    };
    service::ready()?;

    let (mut next_check, mut next_save) = (0, 0);
    loop {
        if clock() >= next_check {
            service.programs.free_dead(&mut service.server)?;
            next_check = clock() + u64::from(CHECK_EVERY.get());
        }
        let start = clock();
        if start >= next_save {
            if let Err(problem) = service.server.keep_safe(clock())
                && core::mem::take(&mut disk_works)
            {
                let _ = LOG.line(format_args!("files: the disk failed: {problem:?}"));
            }
            let now = clock();
            let pause = PAUSE * (now - start);
            next_save = now + pause.clamp(*SAVE_AFTER.start(), *SAVE_AFTER.end());
        }
        match CALLS.recv_for(true, CHECK_EVERY) {
            Ok(request) => {
                service.answer(&request)?;
            }
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

/// Everything but encrypted homes.
fn open_system(
    nodes: &'static mut [Node],
    clients: &'static mut [Client],
    memory: Heap,
) -> Server<'static, Heap, AnyDisk> {
    // SAFETY: nothing else uses these addresses.
    let image = unsafe { map_whole_file(IMAGE, SPACE, MEMORY, IMAGE_START) };
    let image = image.unwrap_or_else(|_| {
        let _ = LOG.line(format_args!("files: the image has none"));
        &[]
    });
    // Numbers from before a crash must not come back, because grants outlive it.
    let first_number = clock() * NUMBERS_PER_MILLISECOND;
    let mut server = Server::new(nodes, clients, memory, image, first_number);
    server.load(|name, problem| {
        let name = name.utf8_chunks().next().map_or("", |chunk| chunk.valid());
        let _ = LOG.line(format_args!("files: left out {name:?}: {problem:?}"));
    });
    let disks = disk::open();
    // SAFETY: nothing else uses these addresses.
    let list = unsafe { map_whole_file(USR_LIST, SPACE, MEMORY, USR_LIST_START) };
    match (disks.usr, list) {
        (Some(store), Ok(list)) => server.add_store(store, list, |name, problem| {
            let name = name.utf8_chunks().next().map_or("", |chunk| chunk.valid());
            let _ = LOG.line(format_args!("files: left out /usr/{name}: {problem:?}"));
        }),
        (None, Ok(_)) => {
            let _ = LOG.line(format_args!("files: there is no disk with /usr"));
        }
        (_, Err(_)) => {
            let _ = LOG.line(format_args!("files: the image has no list of /usr"));
        }
    }
    if let Some(disk) = disks.var {
        let report = |name: &[u8], why| {
            let name = name.utf8_chunks().next().map_or("", |chunk| chunk.valid());
            let _ = LOG.line(format_args!(
                "files: left out {name:?} on the disk: {why:?}"
            ));
        };
        let _ = match server.mount(disk, report) {
            Ok(()) => {
                let _ = LOG.line(format_args!("files: /var is on the disk"));
                match server.mount_settings(report) {
                    Ok(()) => LOG.line(format_args!("files: changes to /etc go there too")),
                    Err(problem) => LOG.line(format_args!(
                        "files: changes to /etc won't last: {problem:?}"
                    )),
                }
            }
            Err(problem) => LOG.line(format_args!(
                "files: can't use the disk, so /var won't last: {problem:?}"
            )),
        };
    }
    server
}

impl Service {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let Received {
            badge,
            message,
            capability: mut unused,
        } = *request;
        let result = if self.closed {
            Err(Failure::NotAllowed)
        } else if badge == ROOT && message.label == SYNC {
            self.closed = true;
            match self.server.settle(clock()) {
                Ok(()) => Ok(Answer::default()),
                Err(_) => Err(Failure::Broken),
            }
        } else if badge == ROOT {
            self.grant(message)
        } else if is_connection(badge) {
            self.on_connection(badge, message)
        } else if badge & IS_GRANT != 0 {
            self.on_grant(Grant::unpack(badge), message, &mut unused)
        } else {
            Err(Failure::NotAllowed)
        };
        if let Some(handle) = unused {
            delete(handle)?;
        }
        // Before the answer, so that it's in the log even if the caller ends right away.
        if let Some(name) = self.server.take_damaged() {
            let name = name.utf8_chunks().next().map_or("", |chunk| chunk.valid());
            let _ = LOG.line(format_args!("files: {name:?} in /usr is damaged"));
        }
        let (label, Answer { words, send }) = match result {
            Ok(answer) => (OK, answer),
            Err(failure) => (failure as u64, Answer::default()),
        };
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(Message { label, words }, extra);
        match send {
            Some((handle, _)) => delete(handle),
            None => Ok(()),
        }
    }

    fn grant(&mut self, message: Message) -> Result<Answer, Failure> {
        let rights = (message.label >> 32) as u8;
        if message.label as u32 as u64 != GRANT {
            return Err(Failure::BadArgument);
        }
        let makes = message.label & MAKE != 0;
        let mut short = [0; MAX_GRANT_PATH];
        for (bytes, word) in short.chunks_mut(8).zip(message.words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let length = short.iter().position(|b| *b == 0).unwrap_or(short.len());
        let mut long = [0; HOMES.len() + MAX_GRANT_PATH];
        let path = match short[..length].strip_prefix(b"~") {
            Some(rest) => {
                let end = HOMES.len() + 1 + rest.len();
                long[..HOMES.len()].copy_from_slice(HOMES.as_bytes());
                long[HOMES.len()] = b'/';
                long[HOMES.len() + 1..end].copy_from_slice(rest);
                &long[..end]
            }
            None => &short[..length],
        };
        if makes {
            self.server.make_path(path, clock())?;
            // A login. It has to work on a full disk too.
            if let Some(rest) = short[..length].strip_prefix(b"~") {
                let name = rest.iter().position(|byte| *byte == b'/');
                let name = name.unwrap_or(rest.len());
                let _ = self
                    .server
                    .furnish(&path[..HOMES.len() + 1 + name], clock());
            }
        }
        send_grant(self.server.grant(path, rights)?)
    }

    fn on_grant(
        &mut self,
        grant: Grant,
        message: Message,
        capability: &mut Option<u64>,
    ) -> Result<Answer, Failure> {
        match message.label {
            CONNECT => {
                let notification = capability.take().ok_or(Failure::BadArgument)?;
                let new = self.programs.connect(&mut self.server, notification)?;
                let open = match self.server.adopt(new.client, grant) {
                    Ok(open) => open,
                    Err(failure) => {
                        self.programs.disconnect(&mut self.server, new.client);
                        delete(new.connection)?;
                        return Err(failure);
                    }
                };
                Ok(Answer {
                    words: [new.number, open, 0, 0],
                    send: Some((new.connection, rights::SEND)),
                })
            }
            ADOPT if !self.programs.is_own(message.words[0]) => Err(Failure::Elsewhere),
            ADOPT => {
                let client = self.programs.take_invitation(message.words[0]);
                let client = client.ok_or(Failure::NotAllowed)?;
                let open = self.server.adopt(client, grant)?;
                self.programs.set_adopted(client, open);
                Ok([open, 0].into())
            }
            _ => Err(Failure::BadArgument),
        }
    }

    fn on_connection(&mut self, badge: u64, message: Message) -> Result<Answer, Failure> {
        let Message { label, words } = message;
        let client = self.programs.find(badge).ok_or(Failure::Unreachable)?;
        if label == FRAME {
            let frame = self.programs.add_frame(client)?;
            return Ok(Answer {
                send: Some((frame, rights::READ | rights::WRITE)),
                ..Answer::default()
            });
        }
        let Self {
            server,
            programs,
            shared,
            paths,
            ..
        } = self;
        let mut buffer = programs.buffer(client).ok_or(Failure::BadArgument)?;
        // Copies a path. A second one follows the first in the buffer.
        let mut path = |at: usize, length: u64| {
            let length = usize::try_from(length).ok().filter(|l| *l <= MAX_PATH);
            let length = length.ok_or(Failure::NameTooLong)?;
            buffer.read(at, &mut paths[at..at + length]);
            Ok::<_, Failure>(length)
        };
        let now = clock();
        let [open, a, b, c] = words;
        let done = match label {
            EXPECT => {
                programs.invite(client);
                [0; 2]
            }
            ADOPTED => [programs.adopted(client).map_or(0, |open| open + 1), 0],
            OPEN => {
                let length = path(0, a)?;
                [server.open(client, open, &paths[..length], b, now)?, 0]
            }
            CLOSE => {
                server.close(client, open)?;
                [0; 2]
            }
            READ => {
                let length = size(b)?;
                let copy = |at, from: &[u8]| buffer.write(at, from);
                [server.read(client, open, a, length, copy)? as u64, 0]
            }
            PAGES => {
                let (region, count) = shared.get(server, client, open, a)?;
                return Ok(Answer {
                    words: [count, 0, 0, 0],
                    send: Some((region, rights::READ)),
                });
            }
            WRITE => {
                let offset = (a != END).then_some(a);
                let copy = |at, to: &mut [u8]| buffer.read(at, to);
                let (count, end) = server.write(client, open, offset, size(b)?, now, copy)?;
                [count as u64, end]
            }
            STATUS => {
                let length = path(0, a)?;
                let status = server.status(client, open, &paths[..length])?;
                let kind =
                    status.kind | u64::from(status.rights) << 8 | u64::from(status.mode) << 16;
                let modified = match status.modified {
                    0 => u64::from(status.old_date) * 1000,
                    time => date_at_boot() * 1000 + time,
                };
                return Ok(Answer {
                    words: [status.size, kind, status.number, modified],
                    send: None,
                });
            }
            LIST => {
                let room = size(b)?;
                let copy = |at, entry: &[u8]| buffer.write(at, entry);
                [server.list(client, open, a, room, copy)? as u64, 0]
            }
            MAKE_DIRECTORY => {
                let length = path(0, a)?;
                server.make_directory(client, open, &paths[..length], now)?;
                [0; 2]
            }
            REMOVE => {
                let length = path(0, a)?;
                if b == node::UNUSED_DIRECTORY {
                    // The one that used it may have just ended.
                    programs.free_dead(server)?;
                }
                server.remove(client, open, &paths[..length], b, now)?;
                [0; 2]
            }
            RENAME => {
                let first = path(0, a)?;
                let second = path(first, c)?;
                let (old, rest) = paths.split_at(first);
                server.rename(client, (open, old), (b, &rest[..second]), now)?;
                [0; 2]
            }
            RESIZE => {
                server.resize(client, open, a, now)?;
                [0; 2]
            }
            SET_MODE => {
                let length = path(0, a)?;
                server.set_mode(client, open, &paths[..length], b as u16, now)?;
                [0; 2]
            }
            LOCK => {
                let mut stopped = server.lock(client, open, (a, b), c)?;
                if stopped.is_some() {
                    // The one that has it may have just ended.
                    programs.free_dead(server)?;
                    stopped = server.lock(client, open, (a, b), c)?;
                }
                [stopped.unwrap_or(0), 0]
            }
            SAVE => {
                server.save(client, open)?;
                [0; 2]
            }
            ROOM => {
                return Ok(Answer {
                    words: server.room(client, open)?,
                    send: None,
                });
            }
            SHARE => return send_grant(server.share(client, open, a as u8)?),
            _ => return Err(Failure::BadArgument),
        };
        Ok(done.into())
    }
}

/// How much of the buffer to use.
fn size(length: u64) -> Result<usize, Failure> {
    let length = usize::try_from(length).ok().filter(|l| *l <= BUFFER_SIZE);
    length.ok_or(Failure::BadArgument)
}

/// A program may always pass on what it has. It could also do the work for others
/// itself.
fn send_grant(grant: Grant) -> Result<Answer, Failure> {
    let keep = rights::SEND | rights::GRANT;
    let capability = copy(ENDPOINT, keep, IS_GRANT | grant.pack())?;
    Ok(Answer {
        send: Some((capability, keep)),
        ..Answer::default()
    })
}
