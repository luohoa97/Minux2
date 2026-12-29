//! What every Minux program needs: an entry point, syscalls and a panic
//! handler.

#![no_std]

use abi::Error;
use core::{arch::asm, fmt, panic::PanicInfo};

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

/// Makes a syscall. See [`abi`] for the numbers and arguments.
///
/// # Safety
/// The syscall must not break this program's memory safety.
pub unsafe fn syscall(number: u64, arguments: [u64; 3]) -> Result<(), Error> {
    let result: u64;
    // SAFETY: the kernel changes only rax, rcx and r11.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            in("rdi") arguments[0],
            in("rsi") arguments[1],
            in("rdx") arguments[2],
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    to_result(result)
}

fn to_result(code: u64) -> Result<(), Error> {
    match code {
        0 => Ok(()),
        code => Err(Error::from_code(code).expect("the kernel returned an unknown error")),
    }
}

pub fn exit(code: u64) -> ! {
    // SAFETY: the program ends here.
    let _ = unsafe { syscall(abi::EXIT, [code, 0, 0]) };
    unreachable!("exit returned")
}

pub fn yield_now() {
    // SAFETY: changes nothing in this program. It can't fail.
    let _ = unsafe { syscall(abi::YIELD, [0; 3]) };
}

/// A handle to the kernel log.
#[derive(Clone, Copy)]
pub struct Log(pub u64);

impl Log {
    /// Writes text of up to [`abi::MAX_LOG`] bytes.
    pub fn write(self, text: &str) -> Result<(), Error> {
        let (address, length) = (text.as_ptr() as u64, text.len() as u64);
        // SAFETY: the kernel only reads the text.
        unsafe { syscall(abi::LOG, [self.0, address, length]) }
    }
}

impl fmt::Write for Log {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        (*self).write(text).map_err(|_| fmt::Error)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub label: u64,
    pub words: [u64; 4],
}

/// Makes an IPC syscall. Returns what the kernel left in `rdi`, and the message.
fn ipc(number: u64, handle: u64, message: Message) -> Result<(u64, Message), Error> {
    let Message { mut label, words } = message;
    let [mut a, mut b, mut c, mut d] = words;
    let mut value = handle;
    let result: u64;
    // SAFETY: the kernel changes only these registers.
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number => result,
            inlateout("rdi") value,
            inlateout("rsi") label,
            inlateout("rdx") a,
            inlateout("r10") b,
            inlateout("r8") c,
            inlateout("r9") d,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    let words = [a, b, c, d];
    to_result(result).map(|()| (value, Message { label, words }))
}

/// A handle to an endpoint.
#[derive(Clone, Copy)]
pub struct Endpoint(pub u64);

impl Endpoint {
    /// Sends a message and waits for the reply.
    pub fn call(self, message: Message) -> Result<Message, Error> {
        ipc(abi::CALL, self.0, message).map(|(_, reply)| reply)
    }

    /// Waits for a call. Returns the caller's badge and message.
    pub fn recv(self) -> Result<(u64, Message), Error> {
        ipc(abi::RECV, self.0, Message::default())
    }

    /// Answers the current caller, if any, and waits for the next.
    pub fn reply_recv(self, reply: Message) -> Result<(u64, Message), Error> {
        ipc(abi::REPLY_RECV, self.0, reply)
    }
}

/// Answers the current caller.
pub fn reply(message: Message) -> Result<(), Error> {
    ipc(abi::REPLY, 0, message).map(|_| ())
}

/// A handle to a notification.
#[derive(Clone, Copy)]
pub struct Notification(pub u64);

impl Notification {
    pub fn notify(self) -> Result<(), Error> {
        ipc(abi::NOTIFY, self.0, Message::default()).map(|_| ())
    }

    /// Waits until some bits are set, and takes them.
    pub fn wait(self) -> Result<u64, Error> {
        ipc(abi::WAIT, self.0, Message::default()).map(|(bits, _)| bits)
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(PANIC_EXIT_CODE)
}
