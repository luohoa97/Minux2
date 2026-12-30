//! The only program that may change which versions of the system there are. The command
//! `system` asks it to, see `system_core::protocol`.
//!
//! Everything that comes from outside stays out of here: this never talks to the internet, and
//! reads no archives. It gets files, puts them where nothing uses them yet, and then looks at
//! what it has on the disk. That only becomes a version if the key that this disk trusts signed
//! exactly that. So whoever may ask this service can't get anything else in.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::cell::RefCell;
use ext2::{Block, Broken, Slot};
use rt::{
    Extra, Log, Message, disk,
    loader::{add_tables, map_whole_file},
    names::look_up,
    object::{make, map},
    reply_with,
    service::{self, CALLS, EXTRAS},
};
use store::fill::Filling;
use system_core::{
    Hex,
    machine::{Machine, Memory, Text, is_system},
    protocol::{ADD, BEGIN, CHOOSE, COMMIT, END, HAS, PAGE, PAGES, PART, Problem, SHARED, STATUS},
};

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// The ID of the version that runs. Only disks that can be updated have it.
const RUNNING: u64 = EXTRAS + 3;

/// Nothing else here uses addresses like these.
const RUNNING_START: u64 = 0x40_0000_0000;
const SHARED_START: u64 = 0x48_0000_0000;
const BUFFERS: u64 = 0x50_0000_0000;

/// Where to find the drivers. One of them has the disk that Minux started from.
const ROLES: [&str; 2] = ["disk", "disk-2"];
/// How many blocks of the store to keep in memory. That's 1 MB.
const SLOTS: usize = 256;

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

struct Driver(disk::Disk);

impl ext2::Disk for Driver {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        self.0.read(block.into(), data).map_err(|_| Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        self.0.write(block.into(), data).map_err(|_| Broken)
    }

    fn flush(&mut self) -> Result<(), Broken> {
        self.0.flush().map_err(|_| Broken)
    }
}

fn run() -> Result<(), Error> {
    // Too large for the stack.
    static mut STATE: Memory = Memory::EMPTY;
    static mut FILLING: Option<Filling> = None;
    static mut CACHE: [Slot; SLOTS] = [Slot::EMPTY; SLOTS];
    static mut TEXT: Text<{ 8 << 10 }> = Text::EMPTY;
    static mut COPY: [u8; SHARED] = [0; SHARED];
    let state = (&raw mut STATE, &raw mut CACHE, &raw mut TEXT, &raw mut COPY);
    let filling = &raw mut FILLING;
    // SAFETY: this function runs once, and nothing else uses them.
    let (state, cache, text, copy, filling) = unsafe {
        (
            &mut *state.0,
            &mut *state.1,
            &mut *state.2,
            &mut *state.3,
            &mut *filling,
        )
    };

    let shared = Shared::new()?;
    // SAFETY: nothing else uses these addresses.
    let running = unsafe { map_whole_file(RUNNING, SPACE, MEMORY, RUNNING_START) };
    let running = str::from_utf8(running.unwrap_or_default()).unwrap_or_default();
    let mut service = Service {
        shared,
        copy,
        text,
        session: 0,
    };
    service::ready()?;

    // The file service looks at the disk when the system starts, and finishes what was going on
    // when it stopped. So this only touches the disk when someone asks for something.
    let first = CALLS.recv()?;
    let disk = find_disk().map(RefCell::new);
    let mut machine = match &disk {
        Some(disk) => Machine::open(disk, cache, state, filling, running),
        None => Err(Problem::NoDisk),
    };
    if let Err(problem) = &machine {
        let _ = LOG.line(format_args!("updates: {problem}"));
    }
    let mut request = first;
    loop {
        let result = service.answer(&mut machine, request.message);
        let (label, answer) = match result {
            Ok(answer) => (0, answer),
            Err(problem) => (problem as u64, Answer::default()),
        };
        let message = Message {
            label,
            words: answer.words,
        };
        let extra = Extra {
            send: answer.page.map(|page| (page, rights::READ | rights::WRITE)),
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(message, extra);
        request = CALLS.recv()?;
    }
}

fn find_disk() -> Option<Driver> {
    let mut places = ROLES.into_iter().zip((BUFFERS..).step_by(1 << 21));
    places.find_map(|(role, address)| {
        let driver = look_up(role).ok()?;
        // SAFETY: each has its own address, and this runs only once.
        let disk = unsafe { disk::Disk::connect(driver, SPACE, MEMORY, address) };
        let mut disk = Driver(disk.ok()??);
        is_system(&mut disk).then_some(disk)
    })
}

/// The pages that others write to.
struct Shared([u64; PAGES]);

impl Shared {
    fn new() -> Result<Self, Error> {
        let mut frames = [0; PAGES];
        for (frame, i) in frames.iter_mut().zip(0..) {
            *frame = make(MEMORY, kind::FRAME)?;
            let address = SHARED_START + i * FRAME_SIZE;
            // SAFETY: nothing else uses this address.
            let map = || unsafe { map(SPACE, *frame, address, access::READ_WRITE) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(MEMORY, SPACE, address)?;
                    map()?;
                }
                result => result?,
            }
        }
        Ok(Self(frames))
    }

    /// Copies the start of what is in there. Others can change it meanwhile, but not the copy.
    fn read<'a>(&self, to: &'a mut [u8], length: u64) -> Result<&'a [u8], Problem> {
        let length = usize::try_from(length).map_err(|_| Problem::Nonsense)?;
        let to = to.get_mut(..length).ok_or(Problem::Nonsense)?;
        for (at, byte) in to.iter_mut().enumerate() {
            // SAFETY: `to` is at most as long as the pages, which are mapped. They can have any
            // value.
            *byte = unsafe { (SHARED_START as *const u8).add(at).read_volatile() };
        }
        Ok(to)
    }

    fn write(&self, data: &[u8]) {
        for (at, byte) in data.iter().take(SHARED).enumerate() {
            // SAFETY: as above.
            unsafe { (SHARED_START as *mut u8).add(at).write_volatile(*byte) };
        }
    }
}

#[derive(Default)]
struct Answer {
    words: [u64; 4],
    page: Option<u64>,
}

impl From<u64> for Answer {
    fn from(word: u64) -> Self {
        Self {
            words: [word, 0, 0, 0],
            page: None,
        }
    }
}

struct Service<'a> {
    shared: Shared,
    copy: &'a mut [u8; SHARED],
    text: &'a mut Text<{ 8 << 10 }>,
    /// The number of the last [`BEGIN`]. The upper half counts texts.
    session: u64,
}

impl Service<'_> {
    fn answer(
        &mut self,
        machine: &mut Result<Machine<Driver>, Problem>,
        Message { label, words }: Message,
    ) -> Result<Answer, Problem> {
        if label == PAGE {
            let page = usize::try_from(words[0]).ok();
            let page = page.and_then(|page| self.shared.0.get(page));
            return Ok(Answer {
                page: Some(*page.ok_or(Problem::Nonsense)?),
                ..Answer::default()
            });
        }
        let machine = machine.as_mut().map_err(|problem| *problem)?;
        if matches!(label, HAS | ADD | PART | END | COMMIT)
            && words[0] != self.session as u32 as u64
        {
            return Err(Problem::Replaced);
        }
        let [_, length, ..] = words;
        match label {
            STATUS => return self.status(machine, words[0]),
            BEGIN => {
                self.session = self.session & !0xffff_ffff | u64::from(self.session as u32 + 1);
                machine.begin();
                return Ok((self.session & 0xffff_ffff).into());
            }
            HAS => {
                let hash = self.shared.read(self.copy, 32)?;
                let hash = hash.try_into().map_err(|_| Problem::Nonsense)?;
                return Ok(u64::from(machine.has(hash)?).into());
            }
            ADD => machine.add(length)?,
            PART => machine.part(self.shared.read(self.copy, length)?)?,
            END => self.shared.write(&machine.end()?.hash),
            COMMIT => {
                let recipe = self.shared.read(self.copy, length)?;
                machine.commit(str::from_utf8(recipe).map_err(|_| Problem::Nonsense)?)?;
                let _ = LOG.line(format_args!("updates: the next start has a new version"));
            }
            CHOOSE => {
                let mut wanted = Text::<16>::EMPTY;
                let _ = core::fmt::write(
                    &mut wanted,
                    format_args!("{}", Hex(&words[0].to_be_bytes())),
                );
                let wanted = (words[0] != 0).then_some(wanted.as_str());
                let id = machine.choose(wanted)?;
                let id = str::from_utf8(&id).ok();
                let id = id.and_then(|id| u64::from_str_radix(id, 16).ok());
                return Ok(id.ok_or(Problem::Damaged)?.into());
            }
            _ => return Err(Problem::Nonsense),
        }
        Ok(Answer::default())
    }

    fn status(&mut self, machine: &mut Machine<Driver>, at: u64) -> Result<Answer, Problem> {
        if at == 0 {
            self.session = self.session.wrapping_add(1 << 32);
            self.text.clear();
            machine.status(self.text)?;
        }
        let text = self.text.as_str().as_bytes();
        let part = usize::try_from(at).ok().and_then(|at| text.get(at..));
        let part = part.ok_or(Problem::Nonsense)?;
        let mut words = [text.len() as u64 | self.session >> 32 << 32, 0, 0, 0];
        for (word, bytes) in words[1..].iter_mut().zip(part.chunks(8)) {
            let mut all = [0; 8];
            all[..bytes.len()].copy_from_slice(bytes);
            *word = u64::from_le_bytes(all);
        }
        Ok(Answer { words, page: None })
    }
}
