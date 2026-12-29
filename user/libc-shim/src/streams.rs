//! What one program writes for another through a compositor, such as something that
//! someone copied.
//!
//! On Linux, the reader makes a pipe and sends the end for writing. Here, that end stays
//! in the program. The compositor has a stream in its place, with a number, and passes
//! it on as if it were the file. Both programs only ever move bytes between their own
//! file and the stream, so none of them has to trust the memory of another.

use crate::{
    compositor::Pages,
    descriptors::{Open, What, write_to},
    events::{ERROR, HANG_UP, IN, OUT, ready},
    files::Failure,
    sockets::Socket,
};
use abi::FRAME_SIZE;
use alloc::{rc::Rc, vec::Vec};
use core::{
    cell::{Cell, OnceCell, RefCell},
    mem,
};
use rt::compositor::{CLOSE, READ, WRITE};

/// How many bytes one call moves. A pipe that is ready has room for as many.
pub const PART: usize = FRAME_SIZE as usize;
/// How many parts to move before something else gets a turn.
const PARTS_AT_ONCE: usize = 16;
/// How many streams each program can have at once.
const MAX_STREAMS: usize = 16;

/// Two ends that never wait. What one of them gets, the other has.
fn pair() -> [Rc<Open>; 2] {
    Socket::pair().map(|end| {
        let open = Open::new(What::Socket(end), true, true);
        open.is_impatient.set(true);
        Rc::new(open)
    })
}

fn read(open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
    match &open.what {
        What::Socket(socket) => socket.read(open, to),
        _ => Err(Failure::NotSocket),
    }
}

/// The compositor's part, for one program.
#[derive(Default)]
pub struct Served {
    all: RefCell<Vec<ServedStream>>,
    made: Cell<u64>,
}

struct ServedStream {
    number: u64,
    open: Rc<Open>,
    /// Whether the program writes to it, or reads.
    writes: bool,
    /// Whether the program knows that it can go on.
    is_told: Cell<bool>,
}

/// What [`READ`] and [`WRITE`] reply: how many bytes, and whether that was the end.
pub type Moved = (u64, bool);

impl Served {
    /// Returns 0 if there are too many. For the program, a stream that isn't there is at
    /// its end.
    fn add(&self, open: Rc<Open>, writes: bool) -> u64 {
        let mut all = self.all.borrow_mut();
        if all.len() == MAX_STREAMS {
            return 0;
        }
        self.made.update(|made| made + 1);
        all.push(ServedStream {
            number: self.made.get(),
            open,
            writes,
            is_told: Cell::new(true),
        });
        self.made.get()
    }

    /// The program writes to something that C code sent.
    pub fn send(&self, open: Rc<Open>) -> u64 {
        self.add(open, true)
    }

    /// The program reads what someone writes to the file that this returns.
    pub fn receive(&self) -> (u64, Rc<Open>) {
        let [here, there] = pair();
        (self.add(there, false), here)
    }

    fn find(&self, number: u64, writes: bool) -> Option<Rc<Open>> {
        let all = self.all.borrow();
        let stream = all
            .iter()
            .find(|s| (s.number, s.writes) == (number, writes))?;
        // If there is nothing to do, it wants to know when that changes.
        stream.is_told.set(false);
        Some(stream.open.clone())
    }

    pub fn read(&self, number: u64, to: &mut [u8]) -> Moved {
        let Some(open) = self.find(number, false) else {
            return (0, true);
        };
        match read(&open, to) {
            Ok(count) => (count as u64, count == 0),
            Err(Failure::TryAgain) => (0, false),
            Err(_) => (0, true),
        }
    }

    pub fn write(&self, number: u64, from: &[u8]) -> Moved {
        let Some(open) = self.find(number, true) else {
            return (0, true);
        };
        match put(&open, from) {
            Some(count) => (count as u64, false),
            None => (0, true),
        }
    }

    pub fn close(&self, number: u64) {
        let gone = {
            let mut all = self.all.borrow_mut();
            let place = all.iter().position(|stream| stream.number == number);
            place.map(|place| all.swap_remove(place))
        };
        drop(gone);
    }

    /// Whether the program should look again.
    pub fn has_news(&self) -> bool {
        let mut any = false;
        for stream in &*self.all.borrow() {
            let events = match stream.writes {
                true => OUT | ERROR,
                false => IN | HANG_UP,
            };
            if !stream.is_told.get() && ready(&stream.open) & events != 0 {
                stream.is_told.set(true);
                any = true;
            }
        }
        any
    }
}

/// Writes as much as there is room for, or returns `None` if nobody reads it any more.
fn put(open: &Open, bytes: &[u8]) -> Option<usize> {
    let events = ready(open);
    if events & ERROR != 0 {
        return None;
    }
    if events & OUT == 0 {
        return Some(0);
    }
    match write_to(open, bytes) {
        Ok(count) => Some(count),
        Err(Failure::TryAgain) => Some(0),
        Err(_) => None,
    }
}

/// The program's part, for one connection.
#[derive(Default)]
pub struct Streams {
    all: RefCell<Vec<Stream>>,
    /// Memory that the compositor has too, for one part.
    part: OnceCell<*mut u8>,
}

struct Stream {
    number: u64,
    open: Rc<Open>,
    /// Whether the bytes go to the compositor, or come from there.
    writes: bool,
    /// What is on its way.
    rest: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Moved,
    /// Nothing to do before something else happens.
    Waits,
    Over,
}

/// Calls the compositor, which returns two words.
pub type Call<'a> = &'a dyn Fn(u64, [u64; 3]) -> Result<[u64; 2], Failure>;

impl Streams {
    /// What comes from the compositor goes to this file.
    pub fn read_to(&self, number: u64, open: Rc<Open>) {
        self.add(number, open, false);
    }

    /// What someone writes to the file that this returns goes to the compositor.
    pub fn writer(&self, number: u64) -> Rc<Open> {
        let [here, there] = Socket::pair();
        let there = Open::new(What::Socket(there), true, true);
        there.is_impatient.set(true);
        self.add(number, Rc::new(there), true);
        Rc::new(Open::new(What::Socket(here), false, true))
    }

    fn add(&self, number: u64, open: Rc<Open>, writes: bool) {
        self.all.borrow_mut().push(Stream {
            number,
            open,
            writes,
            rest: Vec::new(),
        });
    }

    /// Whether some bytes wait for room, about which nobody may tell this program.
    pub fn is_stuck(&self) -> bool {
        self.all
            .borrow()
            .iter()
            .any(|stream| !stream.rest.is_empty())
    }

    /// Moves what it can without waiting, and returns whether that was anything.
    pub fn pump(&self, pages: &Pages, call: Call) -> bool {
        let mut all = mem::take(&mut *self.all.borrow_mut());
        if all.is_empty() {
            return false;
        }
        let part = match self.part.get() {
            Some(part) => *part,
            // It stays for later streams.
            None => match pages.allocate(PART) {
                Some(part) => *self.part.get_or_init(|| part),
                None => {
                    *self.all.borrow_mut() = all;
                    return false;
                }
            },
        };
        let mut any = false;
        all.retain_mut(|stream| {
            for _ in 0..PARTS_AT_ONCE {
                match stream.step(pages, part, call) {
                    Ok(Step::Moved) => any = true,
                    Ok(Step::Waits) => return true,
                    Ok(Step::Over) => {
                        any = true;
                        let _ = call(CLOSE, [stream.number, 0, 0]);
                        return false;
                    }
                    // The compositor is gone.
                    Err(_) => return false,
                }
            }
            true
        });
        self.all.borrow_mut().append(&mut all);
        any
    }
}

impl Stream {
    fn step(&mut self, pages: &Pages, part: *mut u8, call: Call) -> Result<Step, Failure> {
        let page = pages.page(part);
        if self.rest.is_empty() {
            let mut bytes = alloc::vec![0; PART];
            let (count, is_over) = if self.writes {
                match read(&self.open, &mut bytes) {
                    Ok(count) => (count, count == 0),
                    Err(Failure::TryAgain) => (0, false),
                    Err(_) => (0, true),
                }
            } else {
                let [count, is_over] = call(READ, [self.number, page, 0])?;
                let count = (count as usize).min(PART);
                // SAFETY: the part is that long, and only used here. The compositor can
                // write to it, so this copies it without a reference.
                unsafe { part.copy_to_nonoverlapping(bytes.as_mut_ptr(), count) };
                (count, is_over != 0)
            };
            if is_over {
                return Ok(Step::Over);
            }
            if count == 0 {
                return Ok(Step::Waits);
            }
            bytes.truncate(count);
            self.rest = bytes;
        }
        let count = if self.writes {
            // SAFETY: as above, and no more than a part is ever left.
            unsafe { part.copy_from_nonoverlapping(self.rest.as_ptr(), self.rest.len()) };
            match call(WRITE, [self.number, page, self.rest.len() as u64])? {
                [count, 0] => Some((count as usize).min(self.rest.len())),
                _ => None,
            }
        } else {
            put(&self.open, &self.rest)
        };
        match count {
            Some(0) => Ok(Step::Waits),
            Some(count) => {
                self.rest.drain(..count);
                Ok(Step::Moved)
            }
            None => Ok(Step::Over),
        }
    }
}
