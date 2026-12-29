//! wlroots 0.20.2, which many compositors for Wayland are made with, for C programs. Its
//! code is in `source/`, unchanged, without the parts for graphics cards, Linux and X11.
//! `LICENSE` has its license.
//!
//! `backend.c` gives it the screen, the keyboard and the mouse. A program first calls
//! [`open_screen`], and [`minux_libc::connections::allow`] for the input driver.
//!
//! `config/generated/` has what `wayland-scanner` 1.26.0 makes from the protocols of
//! wlroots and of wayland-protocols 1.50, with `server-header` and `private-code`, and
//! `enum-header` for `wayland-protocols/`. `other/` has headers for the few names that
//! wlroots uses from Linux and libdrm.

#![no_std]

use abi::Error;
use core::{cell::RefCell, ffi::c_int, slice};
use libwayland as _;
use minux_libc as _;
use pixman as _;
use rt::screen::{Flipper, Pixels};
use xkbcommon as _;

const PICTURES: u64 = 2;

struct Screen {
    pixels: Pixels,
    flipper: Flipper,
    width: c_int,
    height: c_int,
}

struct Shared(RefCell<Option<Screen>>);

// SAFETY: a compositor uses its screen from only one thread, as `open_screen` says.
unsafe impl Sync for Shared {}

static SCREEN: Shared = Shared(RefCell::new(None));

/// Takes the screen, with page tables from `memory`. `ports` is for [`Flipper::PORTS`].
/// Only the thread that called this may use wlroots.
pub fn open_screen(screen: u64, space: u64, memory: u64, ports: u64) -> Result<(), Error> {
    let size = rt::object::screen(screen)?;
    let number = |n: u64| c_int::try_from(n).map_err(|_| Error::NoDevice);
    let pixels = Pixels::map_pictures(screen, space, memory, PICTURES)?;
    SCREEN.0.replace(Some(Screen {
        flipper: Flipper::new(ports, &pixels)?,
        pixels,
        width: number(size.width)?,
        height: number(size.height)?,
    }));
    Ok(())
}

fn with_screen<T: Default>(work: impl FnOnce(&mut Screen) -> T) -> T {
    SCREEN.0.borrow_mut().as_mut().map(work).unwrap_or_default()
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_width() -> c_int {
    with_screen(|screen| screen.width)
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_height() -> c_int {
    with_screen(|screen| screen.height)
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_pictures() -> c_int {
    with_screen(|screen| screen.pixels.pictures() as c_int).max(1)
}

/// Copies a part of a frame to one of the screen's pictures.
///
/// # Safety
/// `frame` must have rows of `row` pixels, up to `bottom`, and `right` pixels in each.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_screen_copy(
    picture: c_int,
    frame: *const u32,
    row: c_int,
    left: c_int,
    top: c_int,
    right: c_int,
    bottom: c_int,
) {
    let (left, right) = (left as usize, right as usize);
    with_screen(|screen| {
        for y in top as usize..bottom as usize {
            // SAFETY: the caller guarantees that this part of the row is there.
            let part =
                unsafe { slice::from_raw_parts(frame.add(y * row as usize + left), right - left) };
            screen.pixels.write_to(picture as usize, left, y, part);
        }
    });
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_show(picture: c_int) {
    with_screen(|screen| {
        // It has the ports, so nothing can go wrong.
        let _ = screen.flipper.show(picture as usize);
    });
}
