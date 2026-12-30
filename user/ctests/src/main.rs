//! Tests the C library and the C libraries on top of it. It runs instead of init,
//! or as a service if a test needs others.
//! The argument picks a test. Exit code 0 means that it passed.
//!
//! The tests are C code in `c/`, because C code passes some values in other
//! registers than Rust code here. It also builds on Linux, see `c/tests.h`.

#![no_std]
#![no_main]

use abi::init;
use cairo as _;
use core::{
    cell::RefCell,
    ffi::c_void,
    ptr::null_mut,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use fontconfig::use_fonts;
use fribidi as _;
use glib as _;
use harfbuzz as _;
use libwayland as _;
use libxml2 as _;
use mbedtls as _;
use minux_libc::{compositor::use_compositor, internet::use_network, threads};
use pango as _;
use pixman as _;
use rt::{
    Endpoint, Log, names::look_up, object::make_region, service::EXTRAS, shell, start::capability,
};

use zlib as _;

rt::entry!(main);

/// Memory for the C library, in frames.
const MEMORY: u64 = 4096;

unsafe extern "C" {
    safe fn test_library() -> i32;
    safe fn test_general() -> i32;
    safe fn test_trees() -> i32;
    safe fn test_pictures() -> i32;
    safe fn test_files() -> i32;
    safe fn test_fonts() -> i32;
    safe fn test_layout() -> i32;
    safe fn test_keyboard() -> i32;
    safe fn test_memory() -> i32;
    safe fn test_lazy() -> i32;
    safe fn test_guard() -> i32;
    safe fn test_own_guard() -> i32;
    safe fn test_trap() -> i32;
    safe fn test_code_guard() -> i32;
    safe fn test_file_service() -> i32;
    safe fn test_waiting() -> i32;
    safe fn test_internet() -> i32;
    safe fn test_wayland() -> i32;
    safe fn test_drawing() -> i32;
    safe fn test_unicode_and_dates() -> i32;
    safe fn test_threads() -> i32;
    safe fn test_programs() -> i32;
    safe fn test_desktop() -> i32;
    safe fn test_rights(rights: u32, hidden: u32) -> i32;
    safe fn test_buffers() -> i32;
}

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
    if unsafe { minux_libc::init(space, memory, print) }.is_err() {
        return 3;
    }
    let failed = match argument as u32 {
        1 => test_library(),
        2 => test_pictures(),
        3 => test_files(),
        4 => match xkbcommon::add_layouts() {
            Ok(()) => test_keyboard(),
            Err(_) => return 4,
        },
        5 => test_files() + test_file_service() + test_trees(),
        6 => test_waiting(),
        7 => test_wayland(),
        8 => test_unicode_and_dates(),
        12 => test_programs(),
        15 => test_desktop(),
        // What it should be able to do in labwc is on top.
        // In Weston, there is only the question about permissions to hide.
        rights @ 20..=28 => {
            let Ok(compositor) = look_up("compositor") else {
                return 7;
            };
            use_compositor(compositor);
            match rights {
                28 => test_rights(0, 1),
                _ => test_rights(rights - 20, 5) + test_buffers(),
            }
        }
        // The same with threads.
        11 | 13 | 30..=34 => {
            let test: extern "C" fn(_) -> _ = match argument as u32 {
                11 => run_threads,
                30 => run_lazy,
                31 => run_guard,
                32 => run_own_guard,
                33 => run_code_guard,
                34 => run_trap,
                _ => run_programs,
            };
            let why = threads::run(test, null_mut(), 64 << 10);
            let _ = Log(LOG.load(Relaxed)).line(format_args!("{why:?}"));
            return 6;
        }
        10 => test_drawing(),
        14 => test_general(),
        18 => {
            // After the log, the program's space and its memory.
            use_fonts(Endpoint(EXTRAS + 3), Endpoint(EXTRAS + 4));
            test_fonts() + test_layout()
        }
        19 => test_memory(),
        9 => {
            let Ok(grant) = capability(shell::NETWORK) else {
                return 5;
            };
            use_network(Endpoint(grant));
            test_internet()
        }
        _ => return 1,
    };
    if failed == 0 {
        print(b"all as expected\n");
    }
    failed as u64
}

extern "C" fn run_threads(_: *mut c_void) -> *mut c_void {
    end_with(test_threads())
}

extern "C" fn run_lazy(_: *mut c_void) -> *mut c_void {
    end_with(test_lazy())
}

extern "C" fn run_guard(_: *mut c_void) -> *mut c_void {
    end_with(test_guard())
}

extern "C" fn run_own_guard(_: *mut c_void) -> *mut c_void {
    end_with(test_own_guard())
}

extern "C" fn run_trap(_: *mut c_void) -> *mut c_void {
    end_with(test_trap())
}

extern "C" fn run_code_guard(_: *mut c_void) -> *mut c_void {
    end_with(test_code_guard())
}

extern "C" fn run_programs(_: *mut c_void) -> *mut c_void {
    end_with(test_programs())
}

fn end_with(failed: i32) -> ! {
    if failed == 0 {
        print(b"all as expected\n");
    }
    threads::end_program(failed as u64)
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
