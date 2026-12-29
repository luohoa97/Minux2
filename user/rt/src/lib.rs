//! What every Minux program needs: an entry point, syscalls and a panic
//! handler.

#![no_std]

use abi::Error;
use core::{arch::asm, panic::PanicInfo};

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
    match result {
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

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(PANIC_EXIT_CODE)
}
