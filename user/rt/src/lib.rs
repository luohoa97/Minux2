//! What every Minux program needs: an entry point, syscalls and a panic
//! handler.

#![no_std]

pub mod accounts;
pub mod bus;
pub mod compositor;
pub mod console;
pub mod disk;
pub mod display;
pub mod files;
pub mod gpu;
pub mod gpu3d;
pub mod greeter;
pub mod keyboard;
pub mod launcher;
pub mod layout;
pub mod line;
pub mod loader;
pub mod names;
pub mod netcard;
pub mod network;
pub mod object;
pub mod permissions;
pub mod picker;
pub mod pool;
pub mod random;
pub mod screen;
pub mod service;
pub mod services;
pub mod shell;
pub mod sound;
pub mod soundcard;
pub mod start;
pub mod terminal;
pub mod text;
pub mod tpm;

use abi::Error;
use core::{arch::asm, fmt, num::NonZeroU32, panic::PanicInfo};

/// Exit code of a program that panicked.
pub const PANIC_EXIT_CODE: u64 = 101;

/// Makes `fn main(argument: usize) -> u64` the program's entry point. The
/// return value becomes the exit code.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        extern "C" fn _start(argument: usize) -> ! {
            let main: fn(usize) -> u64 = $main;
            $crate::exit(main(argument))
        }
    };
}

/// Makes a syscall. See [`abi`] for the numbers and arguments. Returns what the
/// kernel left in `rdi`, `rsi`, `rdx` and `r10`.
///
/// # Safety
/// The syscall must not break this program's memory safety.
pub unsafe fn syscall(number: u64, arguments: [u64; 6]) -> Result<[u64; 4], Error> {
    let [mut a, mut b, mut c, mut d, e, f] = arguments;
    let result: u64;
    // SAFETY: the kernel changes only these registers. None of the IPC syscalls
    // that change more go through here.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            inlateout("rdi") a,
            inlateout("rsi") b,
            inlateout("rdx") c,
            inlateout("r10") d,
            in("r8") e,
            in("r9") f,
            out("rcx") _,
            out("r11") _,
        );
    }
    to_result(result).map(|()| [a, b, c, d])
}

fn to_result(code: u64) -> Result<(), Error> {
    match code {
        0 => Ok(()),
        code => Err(Error::from_code(code).expect("the kernel returned an unknown error")),
    }
}

pub fn exit(code: u64) -> ! {
    // SAFETY: the program ends here.
    let _ = unsafe { syscall(abi::EXIT, [code, 0, 0, 0, 0, 0]) };
    unreachable!("exit returned")
}

pub fn yield_now() {
    // SAFETY: changes nothing in this program. It can't fail.
    let _ = unsafe { syscall(abi::YIELD, [0; 6]) };
}

/// Overwrites what earlier calls left on the stack, such as copies of a key. The compiler makes
/// those wherever it likes, so wiping a variable isn't enough. Only for a program's first
/// thread, from where it does nothing with a secret.
pub fn wipe_stack() {
    // SAFETY: nothing uses the stack below its pointer. Compilers may do that in functions that
    // call no others, but not for this target.
    unsafe {
        asm!(
            "mov rcx, rsp",
            "sub rcx, rdi",
            "rep stosb",
            inout("rdi") loader::STACK_START => _,
            out("rcx") _,
            in("al") 0u8,
            options(nostack),
        );
    }
}

/// Milliseconds since boot, in steps of [`abi::CLOCK_STEP`].
pub fn clock() -> u64 {
    object::value(abi::CLOCK, [0; 4]).expect("reading the clock can't fail")
}

/// When the computer started, in seconds since 1970, or 0 if it doesn't know the date.
pub fn date_at_boot() -> u64 {
    // SAFETY: changes nothing in this program.
    let [_, date, ..] =
        unsafe { syscall(abi::CLOCK, [0; 6]) }.expect("reading the clock can't fail");
    date
}

/// Milliseconds since 1970. Unlike [`clock`], this isn't for measuring time: it can be
/// wrong, and it's the same as that one if the computer doesn't know the date.
pub fn now() -> u64 {
    date_at_boot() * 1000 + clock()
}

/// Does nothing for at least this many milliseconds.
pub fn sleep(milliseconds: u64) {
    object::simple(abi::SLEEP, [milliseconds, 0, 0]).expect("sleeping can't fail");
}

/// The time limit of IPC that has none.
const FOREVER: u32 = 0;

/// A handle to the kernel log.
#[derive(Clone, Copy)]
pub struct Log(pub u64);

impl Log {
    /// Writes text of up to [`abi::MAX_LOG`] bytes.
    pub fn write(self, text: &str) -> Result<(), Error> {
        let (address, length) = (text.as_ptr() as u64, text.len() as u64);
        // SAFETY: the kernel only reads the text.
        unsafe { syscall(abi::LOG, [self.0, address, length, 0, 0, 0]) }.map(|_| ())
    }
}

impl Log {
    /// Writes a line in one go, so that other programs can't print in the middle
    /// of it. Cuts off what doesn't fit in [`abi::MAX_LOG`] bytes.
    pub fn line(self, text: fmt::Arguments) -> Result<(), Error> {
        let mut line = Line {
            bytes: [0; abi::MAX_LOG],
            length: 0,
        };
        // Fails when the line is full, and then the start of it will do.
        let _ = fmt::write(&mut line, text);
        line.bytes[line.length] = b'\n';
        let bytes = &line.bytes[..=line.length];
        self.write(str::from_utf8(bytes).expect("only whole characters were added"))
    }
}

struct Line {
    bytes: [u8; abi::MAX_LOG],
    length: usize,
}

impl fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for character in text.chars() {
            let end = self.length + character.len_utf8();
            // Leaves room for the end of the line.
            if end >= self.bytes.len() {
                return Err(fmt::Error);
            }
            character.encode_utf8(&mut self.bytes[self.length..end]);
            self.length = end;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub label: u64,
    pub words: [u64; 4],
}

/// What goes along with a message.
#[derive(Clone, Copy, Default)]
pub struct Extra {
    /// A capability to send, by handle, and the [`abi::rights`] to pass on.
    pub send: Option<(u64, u8)>,
    /// Whether to take a capability that comes with the answer.
    pub accept: bool,
}

/// A message from another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Received {
    /// Tells a server who called. Means nothing in a reply.
    pub badge: u64,
    pub message: Message,
    /// The handle of a capability that came along.
    pub capability: Option<u64>,
}

/// What a server gets that also waits for a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Call(Received),
    /// These bits were set.
    Bits(u64),
}

/// Makes an IPC syscall. The time limit is in milliseconds, or [`FOREVER`].
fn ipc(
    number: u64,
    handle: u64,
    message: Message,
    extra: Extra,
    limit: u32,
) -> Result<Received, Error> {
    let (result, received) = raw_ipc(number, handle, message, extra, limit);
    result.map(|()| received)
}

/// Also returns what is in the registers after an error.
fn raw_ipc(
    number: u64,
    handle: u64,
    message: Message,
    extra: Extra,
    limit: u32,
) -> (Result<(), Error>, Received) {
    let Message { mut label, words } = message;
    let [mut a, mut b, mut c, mut d] = words;
    let mut badge = handle;
    let (mut capability, keep) = extra.send.unwrap_or((abi::NO_CAPABILITY, 0));
    let accept = if extra.accept {
        abi::ACCEPT_CAPABILITY
    } else {
        0
    };
    let result: u64;
    // SAFETY: the kernel changes only these registers.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            inlateout("rdi") badge,
            inlateout("rsi") label,
            inlateout("rdx") a,
            inlateout("r10") b,
            inlateout("r8") c,
            inlateout("r9") d,
            inlateout("r12") capability,
            in("r13") u64::from(limit) << 32 | accept | u64::from(keep),
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    let words = [a, b, c, d];
    let received = Received {
        badge,
        message: Message { label, words },
        capability: (capability != abi::NO_CAPABILITY).then_some(capability),
    };
    (to_result(result), received)
}

/// A handle to an endpoint.
#[derive(Clone, Copy)]
pub struct Endpoint(pub u64);

impl Endpoint {
    /// Sends a message and waits for the reply.
    pub fn call(self, message: Message) -> Result<Message, Error> {
        self.call_with(message, Extra::default())
            .map(|reply| reply.message)
    }

    pub fn call_with(self, message: Message, extra: Extra) -> Result<Received, Error> {
        ipc(abi::CALL, self.0, message, extra, FOREVER)
    }

    /// Gives up with [`Error::TimedOut`] after a number of milliseconds, which
    /// can't be zero. The server may have done what the message asks even then.
    pub fn call_for(self, message: Message, limit: NonZeroU32) -> Result<Message, Error> {
        ipc(abi::CALL, self.0, message, Extra::default(), limit.get()).map(|reply| reply.message)
    }

    /// Both of the above.
    pub fn call_with_for(
        self,
        message: Message,
        extra: Extra,
        limit: NonZeroU32,
    ) -> Result<Received, Error> {
        ipc(abi::CALL, self.0, message, extra, limit.get())
    }

    /// Waits for a call.
    pub fn recv(self) -> Result<Received, Error> {
        self.recv_with(false)
    }

    pub fn recv_with(self, accept: bool) -> Result<Received, Error> {
        let extra = Extra { send: None, accept };
        ipc(abi::RECV, self.0, Message::default(), extra, FOREVER)
    }

    /// Like [`Self::recv_with`], but gives up like [`Self::call_for`].
    pub fn recv_for(self, accept: bool, limit: NonZeroU32) -> Result<Received, Error> {
        let extra = Extra { send: None, accept };
        ipc(abi::RECV, self.0, Message::default(), extra, limit.get())
    }

    /// Waits for a call or for bits of a notification. Bits come first. Gives up
    /// like [`Self::call_for`] if there is a limit.
    pub fn recv_or_wait(
        self,
        accept: bool,
        notification: Notification,
        limit: Option<NonZeroU32>,
    ) -> Result<Event, Error> {
        let message = Message {
            label: notification.0,
            ..Message::default()
        };
        let extra = Extra { send: None, accept };
        let limit = limit.map_or(FOREVER, NonZeroU32::get);
        let (result, received) = raw_ipc(abi::RECV_OR_WAIT, self.0, message, extra, limit);
        match result {
            Ok(()) => Ok(Event::Call(received)),
            Err(Error::Notified) => Ok(Event::Bits(received.badge)),
            Err(error) => Err(error),
        }
    }

    /// Answers the current caller, if any, and waits for the next.
    pub fn reply_recv(self, reply: Message) -> Result<Received, Error> {
        self.reply_recv_with(reply, Extra::default())
    }

    pub fn reply_recv_with(self, reply: Message, extra: Extra) -> Result<Received, Error> {
        ipc(abi::REPLY_RECV, self.0, reply, extra, FOREVER)
    }
}

/// Answers the current caller.
pub fn reply(message: Message) -> Result<(), Error> {
    reply_with(message, Extra::default())
}

pub fn reply_with(message: Message, extra: Extra) -> Result<(), Error> {
    ipc(abi::REPLY, 0, message, extra, FOREVER).map(|_| ())
}

/// A handle to a notification.
#[derive(Clone, Copy)]
pub struct Notification(pub u64);

impl Notification {
    pub fn notify(self) -> Result<(), Error> {
        object::simple(abi::NOTIFY, [self.0, 0, 0])
    }

    /// Waits until some bits are set, and takes them.
    pub fn wait(self) -> Result<u64, Error> {
        self.wait_with(FOREVER)
    }

    /// Like [`Self::wait`], but gives up like [`Endpoint::call_for`].
    pub fn wait_for(self, limit: NonZeroU32) -> Result<u64, Error> {
        self.wait_with(limit.get())
    }

    fn wait_with(self, limit: u32) -> Result<u64, Error> {
        let nothing = Message::default();
        ipc(abi::WAIT, self.0, nothing, Extra::default(), limit).map(|received| received.badge)
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(PANIC_EXIT_CODE)
}
