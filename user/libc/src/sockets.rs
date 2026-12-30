//! Sockets. A pair made by `socketpair` has both ends in this program. For
//! those that lead to others, see [`crate::connections`].

use crate::{
    descriptors::{O_NONBLOCK, Open, What, add, add_new, close, fail, get},
    events::{ERROR, HANG_UP, IN, OUT, wait_until_ready},
    files::Failure,
    lock::hold,
    pipes::{Side, are_shared, make_pipe},
    posix::{EINVAL, set_errno},
};
use alloc::{collections::VecDeque, rc::Rc, vec::Vec};
use core::{cell::RefCell, ffi::c_void, ptr, slice};

/// How many bytes can wait at one end.
const ROOM: usize = 200 << 10;

/// One end of a pair.
pub struct Socket {
    incoming: Rc<RefCell<Queue>>,
    outgoing: Rc<RefCell<Queue>>,
}

/// What goes in one direction. Each end has it, until it's closed.
#[derive(Default)]
pub struct Queue {
    parts: VecDeque<Part>,
    length: usize,
    /// Nothing more goes in, see [`Socket::shut`].
    is_ended: bool,
}

/// What was sent together.
struct Part {
    bytes: Vec<u8>,
    /// How many are gone already.
    start: usize,
    /// These come with the first byte.
    open: Vec<Rc<Open>>,
}

impl Queue {
    pub fn length(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Adds something, which must not be empty.
    pub fn push(&mut self, bytes: Vec<u8>, open: Vec<Rc<Open>>) {
        self.length += bytes.len();
        self.parts.push_back(Part {
            bytes,
            start: 0,
            open,
        });
    }

    /// Copies what there is room for, and keeps it.
    fn peek(&self, to: &mut [u8]) -> usize {
        let waiting = self.parts.iter().flat_map(|part| &part.bytes[part.start..]);
        waiting.zip(to).map(|(from, to)| *to = *from).count()
    }

    /// Returns how many bytes there were room for, and what came with them.
    pub fn take(&mut self, to: &mut [&mut [u8]]) -> (usize, Vec<Rc<Open>>) {
        let mut came = Vec::new();
        let mut done = 0;
        let mut to = to.iter_mut().flat_map(|part| part.iter_mut()).peekable();
        while let Some(part) = self.parts.front_mut() {
            // What comes with another part must not come too early.
            if to.peek().is_none() || done > 0 && !part.open.is_empty() {
                break;
            }
            came.append(&mut part.open);
            let left = part.bytes[part.start..].iter();
            let count = left.zip(&mut to).map(|(from, to)| *to = *from).count();
            part.start += count;
            done += count;
            if part.start == part.bytes.len() {
                self.parts.pop_front();
            }
        }
        self.length -= done;
        (done, came)
    }
}

impl Socket {
    /// Two that lead to each other.
    pub fn pair() -> [Self; 2] {
        let queues: [Rc<RefCell<Queue>>; 2] = Default::default();
        let [there, back] = &queues;
        [(back, there), (there, back)].map(|(incoming, outgoing)| Self {
            incoming: incoming.clone(),
            outgoing: outgoing.clone(),
        })
    }

    /// One that only reads what someone in here adds to the queue.
    pub fn reading(incoming: Rc<RefCell<Queue>>) -> Self {
        // As if the other end were there.
        let outgoing = incoming.clone();
        Self { incoming, outgoing }
    }

    fn is_alone(&self) -> bool {
        Rc::strong_count(&self.outgoing) == 1
    }

    /// How many bytes can be read right away.
    pub fn waiting(&self) -> usize {
        self.incoming.borrow().length
    }

    /// Ends one direction or both, for both ends. Who waits for bytes gets the end then.
    pub fn shut(&self, reading: bool, writing: bool) {
        self.incoming.borrow_mut().is_ended |= reading;
        self.outgoing.borrow_mut().is_ended |= writing;
    }

    pub fn ready(&self) -> u32 {
        let is_read = self.incoming.borrow().is_ended;
        let is_written = self.outgoing.borrow().is_ended;
        if is_read && is_written && !self.is_alone() {
            return IN | OUT | HANG_UP;
        }
        let has_bytes = self.incoming.borrow().length > 0 || is_read;
        let has_room = self.outgoing.borrow().length < ROOM || is_written;
        match (self.is_alone(), has_bytes) {
            (true, _) => IN | OUT | HANG_UP | ERROR,
            (false, true) if has_room => IN | OUT,
            (false, true) => IN,
            (false, false) if has_room => OUT,
            (false, false) => 0,
        }
    }

    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        self.receive(open, &mut [to], false).map(|(count, _)| count)
    }

    pub fn write(&self, open: &Open, from: &[u8]) -> Result<usize, Failure> {
        self.send(open, &[from], Vec::new(), false)
    }

    /// Returns how many bytes there were, and what came with them.
    fn receive(
        &self,
        open: &Open,
        to: &mut [&mut [u8]],
        is_impatient: bool,
    ) -> Result<(usize, Vec<Rc<Open>>), Failure> {
        self.wait_for_bytes(open, is_impatient)?;
        Ok(self.incoming.borrow_mut().take(to))
    }

    /// Like [`Self::read`], but the next one gets the same bytes again.
    fn peek(&self, open: &Open, to: &mut [u8], waits: bool) -> Result<usize, Failure> {
        self.wait_for_bytes(open, !waits)?;
        Ok(self.incoming.borrow().peek(to))
    }

    /// There are none if the other end is gone, or this direction ended.
    fn wait_for_bytes(&self, open: &Open, is_impatient: bool) -> Result<(), Failure> {
        let has_answer = {
            let incoming = self.incoming.borrow();
            incoming.length > 0 || incoming.is_ended
        };
        if has_answer || self.is_alone() {
            return Ok(());
        }
        if is_impatient {
            return Err(Failure::TryAgain);
        }
        wait_until_ready(open, IN)
    }

    fn send(
        &self,
        open: &Open,
        from: &[&[u8]],
        with: Vec<Rc<Open>>,
        is_impatient: bool,
    ) -> Result<usize, Failure> {
        let is_over = || self.is_alone() || self.outgoing.borrow().is_ended;
        if is_over() {
            return Err(Failure::Disconnected);
        }
        if self.outgoing.borrow().length >= ROOM {
            if is_impatient {
                return Err(Failure::TryAgain);
            }
            wait_until_ready(open, OUT)?;
            if is_over() {
                return Err(Failure::Disconnected);
            }
        }
        let mut queue = self.outgoing.borrow_mut();
        let mut bytes = from.concat();
        bytes.truncate(ROOM - queue.length);
        let count = bytes.len();
        if count > 0 {
            queue.push(bytes, with);
        }
        Ok(count)
    }
}

const AF_UNIX: i32 = 1;
const SOCK_STREAM: i32 = 1;

/// # Safety
/// `result` must have room for two numbers.
#[unsafe(no_mangle)]
unsafe extern "C" fn socketpair(
    family: i32,
    kind: i32,
    _protocol: i32,
    result: *mut [i32; 2],
) -> i32 {
    let _lock = hold();
    if family != AF_UNIX || kind & 0xf != SOCK_STREAM {
        return set_errno(EINVAL);
    }
    let [one, other] = Socket::pair().map(|end| add_new(What::Socket(end), kind & O_NONBLOCK));
    if one < 0 || other < 0 {
        if one >= 0 {
            close(one);
        }
        return fail(Failure::TooManyOpen);
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write([one, other]) };
    0
}

/// In programs that start no others, both ends can do both, but nobody has to know.
///
/// # Safety
/// As for [`socketpair`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pipe2(result: *mut [i32; 2], flags: i32) -> i32 {
    let _lock = hold();
    if !are_shared() {
        // SAFETY: passed on to the caller.
        return unsafe { socketpair(AF_UNIX, SOCK_STREAM | flags & O_NONBLOCK, 0, result) };
    }
    let [read, write] = match make_pipe() {
        Ok(ends) => ends.map(|end| {
            let reads = end.side == Side::Read;
            let open = Open::new(What::Pipe(end), reads, !reads);
            open.is_impatient.set(flags & O_NONBLOCK != 0);
            Rc::new(open)
        }),
        Err(why) => return fail(why),
    };
    let read = match add(read) {
        Ok(read) => read,
        Err(why) => return fail(why),
    };
    match add(write) {
        Ok(write) => {
            // SAFETY: the caller guarantees it.
            unsafe { result.write([read, write]) };
            0
        }
        Err(why) => {
            close(read);
            fail(why)
        }
    }
}

/// # Safety
/// As for [`socketpair`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pipe(result: *mut [i32; 2]) -> i32 {
    let _lock = hold();
    // SAFETY: passed on to the caller.
    unsafe { pipe2(result, 0) }
}

/// `struct iovec`.
#[repr(C)]
struct Piece {
    start: *mut u8,
    length: usize,
}

/// `struct msghdr`.
#[repr(C)]
struct Envelope {
    name: *mut c_void,
    name_length: u32,
    pieces: *const Piece,
    count: usize,
    control: *mut u8,
    control_length: usize,
    flags: i32,
}

/// `struct cmsghdr`. What it's about follows.
#[derive(Clone, Copy)]
#[repr(C)]
struct Control {
    length: usize,
    level: i32,
    kind: i32,
}

const CONTROL: usize = size_of::<Control>();
const SOL_SOCKET: i32 = 1;
const SCM_RIGHTS: i32 = 1;
const MSG_PEEK: i32 = 2;
const MSG_DONTWAIT: i32 = 0x40;
const MSG_CTRUNC: i32 = 8;
/// There are no signals anyway.
const MSG_NOSIGNAL: i32 = 0x4000;

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn sendmsg(number: i32, message: *const Envelope, flags: i32) -> isize {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let result = unsafe { send_message(number, &*message, flags) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

/// # Safety
/// The message must be as in C.
unsafe fn send_message(number: i32, message: &Envelope, flags: i32) -> Result<usize, Failure> {
    let open = get(number)?;
    let mut with = Vec::new();
    let mut at = 0;
    while !message.control.is_null() && at + CONTROL <= message.control_length {
        // SAFETY: that much is inside of the control data.
        let start = unsafe { message.control.add(at) };
        // SAFETY: as above.
        let control = unsafe { start.cast::<Control>().read_unaligned() };
        if control.length < CONTROL || control.length > message.control_length - at {
            return Err(Failure::BadArgument);
        }
        if (control.level, control.kind) != (SOL_SOCKET, SCM_RIGHTS) {
            return Err(Failure::BadArgument);
        }
        for i in 0..(control.length - CONTROL) / 4 {
            // SAFETY: as above.
            let number = unsafe { start.add(CONTROL).cast::<i32>().add(i).read_unaligned() };
            with.push(get(number)?);
        }
        at += control.length.next_multiple_of(8);
    }
    // SAFETY: the caller guarantees it.
    let pieces = unsafe { pieces(message) };
    let from: Vec<&[u8]> = pieces
        // SAFETY: as above.
        .map(|piece| unsafe { slice::from_raw_parts(piece.start, piece.length) })
        .collect();
    match &open.what {
        What::Socket(socket) => socket.send(&open, &from, with, flags & MSG_DONTWAIT != 0),
        What::Program(program) => program.send(&from, &with),
        What::Client(client) => client.send(&open, &from, &with, flags & MSG_DONTWAIT != 0),
        What::Stream(stream) => stream.write(&open, &from.concat(), flags & MSG_DONTWAIT == 0),
        _ => Err(Failure::NotSocket),
    }
}

/// The pieces that aren't empty.
///
/// # Safety
/// The message must be as in C.
unsafe fn pieces(message: &Envelope) -> impl Iterator<Item = &Piece> {
    let pieces = match message.count {
        0 => &[],
        // SAFETY: the caller guarantees it.
        count => unsafe { slice::from_raw_parts(message.pieces, count) },
    };
    pieces.iter().filter(|piece| piece.length > 0)
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn recvmsg(number: i32, message: *mut Envelope, flags: i32) -> isize {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let result = unsafe { receive_message(number, &mut *message, flags) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

/// # Safety
/// The message must be as in C.
unsafe fn receive_message(
    number: i32,
    message: &mut Envelope,
    flags: i32,
) -> Result<usize, Failure> {
    let open = get(number)?;
    if flags & MSG_PEEK != 0 {
        // It would take what the program wants to leave there.
        return Err(Failure::BadArgument);
    }
    // SAFETY: the caller guarantees it.
    let pieces = unsafe { pieces(message) };
    let mut to: Vec<&mut [u8]> = pieces
        // SAFETY: as above, and they are separate.
        .map(|piece| unsafe { slice::from_raw_parts_mut(piece.start, piece.length) })
        .collect();
    let (count, came) = match &open.what {
        What::Socket(socket) => socket.receive(&open, &mut to, flags & MSG_DONTWAIT != 0)?,
        What::Program(program) => program.receive(&mut to)?,
        What::Client(client) => client.receive(&open, &mut to, flags & MSG_DONTWAIT != 0)?,
        What::Stream(stream) => {
            let waits = flags & MSG_DONTWAIT == 0;
            // The others may stay empty.
            let first = to.first_mut().map_or(&mut [][..], |piece| piece);
            (stream.read(&open, first, waits)?, Vec::new())
        }
        _ => return Err(Failure::NotSocket),
    };
    let room = match message.control.is_null() {
        true => 0,
        false => message.control_length.saturating_sub(CONTROL) / 4,
    };
    message.flags = 0;
    let mut given = 0;
    for open in came {
        // What nobody has room for closes here, as on Linux.
        let number = if given < room { add(open).ok() } else { None };
        let Some(number) = number else {
            message.flags = MSG_CTRUNC;
            continue;
        };
        // SAFETY: there is room for one more.
        unsafe {
            let numbers = message.control.add(CONTROL).cast::<i32>();
            numbers.add(given).write_unaligned(number);
        }
        given += 1;
    }
    message.control_length = 0;
    if given > 0 {
        let control = Control {
            length: CONTROL + given * 4,
            level: SOL_SOCKET,
            kind: SCM_RIGHTS,
        };
        // SAFETY: the numbers are right behind this.
        unsafe { message.control.cast::<Control>().write_unaligned(control) };
        message.control_length = control.length;
    }
    Ok(count)
}

/// Sends or receives a single piece.
fn envelope(piece: &Piece) -> Envelope {
    Envelope {
        name: ptr::null_mut(),
        name_length: 0,
        pieces: piece,
        count: 1,
        control: ptr::null_mut(),
        control_length: 0,
        flags: 0,
    }
}

/// # Safety
/// `from` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn send(number: i32, from: *mut u8, length: usize, flags: i32) -> isize {
    let _lock = hold();
    if flags & !(MSG_DONTWAIT | MSG_NOSIGNAL) != 0 {
        return set_errno(EINVAL) as isize;
    }
    let piece = Piece {
        start: from,
        length,
    };
    // SAFETY: the caller guarantees it.
    unsafe { sendmsg(number, &envelope(&piece), flags) }
}

/// # Safety
/// `to` must have room for `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn recv(number: i32, to: *mut u8, length: usize, flags: i32) -> isize {
    let _lock = hold();
    if flags & !(MSG_DONTWAIT | MSG_PEEK) != 0 {
        return set_errno(EINVAL) as isize;
    }
    if flags & MSG_PEEK != 0 && length > 0 {
        // SAFETY: the caller guarantees it.
        let to = unsafe { slice::from_raw_parts_mut(to, length) };
        let waits = flags & MSG_DONTWAIT == 0;
        let result = get(number).and_then(|open| match &open.what {
            What::Socket(socket) => socket.peek(&open, to, waits),
            What::Stream(stream) => stream.peek(&open, to, waits),
            What::Program(_) | What::Client(_) => Err(Failure::BadArgument),
            _ => Err(Failure::NotSocket),
        });
        return result.map_or_else(|why| fail(why) as isize, |count| count as isize);
    }
    let piece = Piece { start: to, length };
    // SAFETY: the caller guarantees it.
    unsafe { recvmsg(number, &mut envelope(&piece), flags) }
}

/// Connected sockets ignore the address, and there are no others.
///
/// # Safety
/// As for [`send`].
#[unsafe(no_mangle)]
unsafe extern "C" fn sendto(
    number: i32,
    from: *mut u8,
    length: usize,
    flags: i32,
    _address: *const c_void,
    _address_length: u32,
) -> isize {
    // SAFETY: the caller guarantees it.
    unsafe { send(number, from, length, flags) }
}

/// # Safety
/// As for [`recv`], and `address_length` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn recvfrom(
    number: i32,
    to: *mut u8,
    length: usize,
    flags: i32,
    _address: *mut c_void,
    address_length: *mut u32,
) -> isize {
    // SAFETY: the caller guarantees it.
    unsafe {
        if let Some(length) = address_length.as_mut() {
            *length = 0;
        }
        recv(number, to, length, flags)
    }
}

/// Says who is at the other end, which never has a user.
///
/// # Safety
/// `result` must have room for as many bytes as `length` says.
#[unsafe(no_mangle)]
unsafe extern "C" fn getsockopt(
    number: i32,
    level: i32,
    option: i32,
    result: *mut u8,
    length: *mut u32,
) -> i32 {
    let _lock = hold();
    const SO_TYPE: i32 = 3;
    const SO_ERROR: i32 = 4;
    const SO_PEERCRED: i32 = 17;
    let error = match get(number) {
        Ok(open)
            if matches!(
                open.what,
                What::Socket(_) | What::Program(_) | What::Client(_)
            ) =>
        {
            0
        }
        Ok(open) => match &open.what {
            What::Stream(stream) if option == SO_ERROR => stream.error(),
            What::Stream(_) if option == SO_TYPE => 0,
            What::Stream(_) => return set_errno(EINVAL),
            _ => return fail(Failure::NotSocket),
        },
        Err(why) => return fail(why),
    };
    // The process, the user and the group.
    let answer: &[i32] = match (level, option) {
        // All of them are streams.
        (SOL_SOCKET, SO_TYPE) => &[1],
        (SOL_SOCKET, SO_ERROR) => &[error],
        (SOL_SOCKET, SO_PEERCRED) => &[1, 0, 0],
        _ => return set_errno(EINVAL),
    };
    // SAFETY: the caller guarantees it.
    unsafe {
        let room = (length.read() as usize).min(size_of_val(answer));
        ptr::copy_nonoverlapping(answer.as_ptr().cast(), result, room);
        length.write(room as u32);
    }
    0
}

/// How many bytes `setsockopt` asks for makes no difference.
#[unsafe(no_mangle)]
extern "C" fn setsockopt(
    number: i32,
    _level: i32,
    _option: i32,
    _value: *const c_void,
    _length: u32,
) -> i32 {
    let _lock = hold();
    get(number).map_or_else(fail, |_| 0)
}
