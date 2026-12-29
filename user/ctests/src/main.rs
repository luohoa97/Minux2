//! Tests the C library and the C libraries on top of it. It runs instead of init,
//! or as a service if a test needs others.
//! The argument picks a test. Exit code 0 means that it passed.
//!
//! The tests are C code in `c/`, because C code passes some values in other
//! registers than Rust code here. It also builds on Linux, see `c/tests.h`.

#![no_std]
#![no_main]

use abi::init;
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use libc_shim::files::{self, Failure};
use libwayland as _;
use pixman as _;
use rt::{Log, object::make_region, service::EXTRAS, shell, start::capability};
use xkbcommon as _;

rt::entry!(main);

/// Memory for the C library, in frames.
const MEMORY: u64 = 4096;

unsafe extern "C" {
    safe fn test_library() -> i32;
    safe fn test_pictures() -> i32;
    safe fn test_files() -> i32;
    safe fn test_keyboard() -> i32;
    safe fn test_file_service() -> i32;
    safe fn test_waiting() -> i32;
    safe fn test_wayland() -> i32;
    safe fn test_unicode_and_dates() -> i32;
}

/// Keyboard layouts, as names and contents.
const DATA: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/data.rs"));

fn main(argument: usize) -> u64 {
    let given = (capability(shell::SPACE), capability(shell::MEMORY));
    let (space, memory) = if let (Ok(space), Ok(memory)) = given {
        // The first extra.
        LOG.store(EXTRAS, Relaxed);
        (space, memory)
    } else {
        let regions = argument as u64 >> 32 & 0xffff;
        let mut handles = init::FIRST_REGION..init::FIRST_REGION + regions;
        let Some(memory) = handles.find_map(|region| make_region(region, MEMORY).ok()) else {
            return 2;
        };
        (init::SPACE, memory)
    };
    // SAFETY: nothing called a C function yet, and there is one thread.
    if unsafe { libc_shim::init(space, memory, print) }.is_err() {
        return 3;
    }
    let failed = match argument as u32 {
        1 => test_library(),
        2 => test_pictures(),
        3 => test_files(),
        4 => match add_data() {
            Ok(()) => test_keyboard(),
            Err(_) => return 4,
        },
        5 => test_files() + test_file_service(),
        6 => test_waiting(),
        7 => test_wayland(),
        8 => test_unicode_and_dates(),
        _ => return 1,
    };
    if failed == 0 {
        print(b"all as expected\n");
    }
    failed as u64
}

/// Puts the layouts where libxkbcommon looks for them.
fn add_data() -> Result<(), Failure> {
    for (name, data) in DATA {
        let mut path = [0; 64];
        let parts = ["/usr/share/xkb/", name];
        let mut length = 0;
        for part in parts {
            path[length..length + part.len()].copy_from_slice(part.as_bytes());
            length += part.len();
        }
        files::add(str::from_utf8(&path[..length]).unwrap_or(name), data)?;
    }
    Ok(())
}

/// The handle of the kernel's log.
static LOG: AtomicU64 = AtomicU64::new(init::LOG);

struct Line {
    text: [u8; 200],
    length: usize,
}

struct Shared(RefCell<Line>);

// SAFETY: there is only one thread.
unsafe impl Sync for Shared {}

static LINE: Shared = Shared(RefCell::new(Line {
    text: [0; 200],
    length: 0,
}));

/// Logs whole lines. What is too long goes on in the next one.
fn print(text: &[u8]) {
    let mut line = LINE.0.borrow_mut();
    for byte in text {
        if *byte != b'\n' {
            let end = line.length;
            line.text[end] = *byte;
            line.length += 1;
        }
        if *byte == b'\n' || line.length == line.text.len() {
            let text = str::from_utf8(&line.text[..line.length]);
            let _ = Log(LOG.load(Relaxed)).line(format_args!("{}", text.unwrap_or("not UTF-8")));
            line.length = 0;
        }
    }
}
