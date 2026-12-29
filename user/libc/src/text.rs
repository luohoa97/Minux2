//! For small programs in Rust that only print. The shell may have sent their text to a
//! pipe or a file, and only this library knows about those.

use crate::{descriptors::print, files::keep_none, terminal::use_terminal};
use abi::Error;
use core::fmt;
use rt::{
    Endpoint,
    shell::{CONSOLE, MEMORY, SPACE},
    start::capability,
};

/// Where a program prints. The number is that of the file.
#[derive(Clone, Copy)]
pub struct Text(i32);

impl Text {
    pub fn print(self, text: &[u8]) -> Result<(), fmt::Error> {
        print(self.0, text).map_err(|_| fmt::Error)
    }
}

impl fmt::Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.print(text.as_bytes())
    }
}

/// Returns where results go, and where problems go. The program needs `console` and
/// `memory`.
///
/// # Safety
/// Call this once, before anything else in this library, and from the only thread.
pub unsafe fn start() -> Result<(Text, Text), Error> {
    // SAFETY: passed on to the caller.
    unsafe { crate::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    // Its files can all lead somewhere else.
    if let Ok(console) = capability(CONSOLE) {
        use_terminal(Endpoint(console))?;
    }
    keep_none();
    Ok((Text(1), Text(2)))
}
