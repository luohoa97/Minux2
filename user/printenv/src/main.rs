//! Prints the environment variables, or only the values of those that the arguments
//! name.

#![no_std]
#![no_main]

use commands::Printenv;
use core::ffi::CStr;
use minux_libc::text;
use rt::start;

rt::entry!(main);

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((mut results, mut problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    let page = start::page();
    let words = page.arguments().skip(1).map(CStr::to_bytes);
    let names = match commands::read(words, &mut results, &mut problems) {
        Ok(Printenv { names }) => names,
        Err(code) => return code,
    };
    // It has nothing to do if nobody reads that.
    let print = |text: &[u8]| {
        let _ = results.print(text).and_then(|()| results.print(b"\n"));
    };
    if names.is_empty() {
        page.environment().for_each(|v| print(v.to_bytes()));
        return 0;
    }
    let mut missing = 0;
    for name in names.iter() {
        match str::from_utf8(name).ok().and_then(start::variable) {
            Some(value) => print(value.as_bytes()),
            None => missing = 1,
        }
    }
    missing
}
