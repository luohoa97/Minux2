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
use rt::{
    gpu::{Area, News, Screen},
    names,
    pool::Account,
    shell, start,
};
use xkbcommon as _;

/// Where pictures for the screen are. Nothing else in a compositor uses addresses from here on.
const PICTURES: u64 = 0x50_0000_0000;

struct Shared(RefCell<Option<Screen>>);

// SAFETY: a compositor uses its screen from only one thread, as `open_screen` says.
unsafe impl Sync for Shared {}

static SCREEN: Shared = Shared(RefCell::new(None));

/// Takes the screen from its driver, which the program must be able to find as `gpu`. Pictures
/// come from its account in the pool, and page tables from `memory`. Only the thread that
/// called this may use wlroots.
pub fn open_screen(space: u64, memory: u64) -> Result<(), Error> {
    let driver = names::look_up("gpu").map_err(|_| Error::NoDevice)?;
    let pool = Account(start::capability(shell::POOL)?);
    let mut place = SCREEN.0.borrow_mut();
    if place.is_some() {
        return Err(Error::InUse);
    }
    // SAFETY: nothing else uses these addresses, and this only happens once.
    *place = Some(unsafe { Screen::open(driver, space, memory, pool, PICTURES) }?);
    Ok(())
}

fn with_screen<T: Default>(work: impl FnOnce(&mut Screen) -> T) -> T {
    SCREEN.0.borrow_mut().as_mut().map(work).unwrap_or_default()
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_width() -> c_int {
    with_screen(|screen| screen.size().0 as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn minux_screen_height() -> c_int {
    with_screen(|screen| screen.size().1 as c_int)
}

/// Copies a part of a frame to the picture for the screen.
///
/// # Safety
/// `frame` must have rows of `row` pixels, up to `bottom`, and `right` pixels in each.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_screen_copy(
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
            screen.write(left, y, part);
        }
    });
}

/// Shows what changed in the picture. Returns whether that worked.
///
/// # Safety
/// There must be `count` boxes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_screen_show(boxes: *const [i32; 4], count: c_int) -> bool {
    // SAFETY: as the caller says.
    let boxes = unsafe { slice::from_raw_parts(boxes, count as usize) };
    let areas = boxes.iter().map(|area| {
        // They are in the picture, so they fit.
        let [left, top, right, bottom] = area.map(|n| n as u16);
        Area {
            left,
            top,
            right,
            bottom,
        }
    });
    with_screen(|screen| screen.draw(areas))
}

/// Looks for news about the screen. Returns 1 if the driver needs a new picture, and 2 if it
/// should also have the size that this writes to `size`.
#[unsafe(no_mangle)]
extern "C" fn minux_screen_look(size: &mut [c_int; 2]) -> c_int {
    with_screen(|screen| match screen.look() {
        News::Nothing => 0,
        News::Lost => 1,
        News::Size(width, height) => {
            *size = [width as c_int, height as c_int];
            2
        }
    })
}

/// Makes a new picture, all black. If that fails, the old one stays.
#[unsafe(no_mangle)]
extern "C" fn minux_screen_replace(width: c_int, height: c_int) -> bool {
    with_screen(|screen| screen.replace(width as u32, height as u32).is_ok())
}
