//! `<minux/drops.h>`: hands files over when someone drags them from one window to another. Our
//! libwayland calls this, so programs don't have to know about it: they only say which paths
//! they drag, as on Linux, and after the drop the other program finds the files there.

use crate::{
    files::{self, Failure, Kind, Name},
    lock::hold,
    picker, processes, service,
};
use abi::rights::{READ, WRITE};
use alloc::vec::Vec;
use core::{ffi::c_char, slice};
use rt::{Endpoint, object::delete, picker::MAX_GIVEN};

/// How long a path can be, in bytes. Longer ones don't fit into a [`Name`].
const MAX_PATH: usize = 256;

/// How many characters a key has.
const KEY: usize = 64;

/// See `minux/drops.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_drops_work() -> bool {
    let _lock = hold();
    picker::get().is_ok()
}

/// See `minux/drops.h`.
///
/// # Safety
/// `list` must be valid for reads of `length` bytes, and `key` for writes of 64.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_drops_give(list: *const c_char, length: usize, key: *mut c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let list = unsafe { slice::from_raw_parts(list.cast(), length) };
    match give(list) {
        Ok(text) => {
            // SAFETY: the caller guarantees it.
            unsafe { key.copy_from_nonoverlapping(text.as_ptr().cast(), KEY) };
            0
        }
        Err(why) => crate::descriptors::fail(why),
    }
}

fn give(list: &[u8]) -> Result<[u8; KEY], Failure> {
    let picker = picker::get()?;
    for path in paths(list).take(MAX_GIVEN) {
        // Never asks the user for something that this program doesn't have.
        let found = Name::new(&path).and_then(|name| files::find_own(&name));
        if let Some(grant) = processes::share_found(found, READ | WRITE) {
            // The others may still work, and the program finds no file at this path.
            let _ = picker.give(&path, grant);
            let _ = delete(grant.0);
        }
    }
    let key = picker.finish()?;
    let digit = |i: usize| b"0123456789abcdef"[(key[i / 16] >> (4 * (i % 16))) as usize & 0xf];
    Ok(core::array::from_fn(digit))
}

/// See `minux/drops.h`.
///
/// # Safety
/// `key` must be valid for reads of `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_drops_receive(key: *const c_char, length: usize) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let key = unsafe { slice::from_raw_parts(key.cast(), length) };
    match receive(key) {
        Ok(()) => 0,
        Err(why) => crate::descriptors::fail(why),
    }
}

fn receive(text: &[u8]) -> Result<(), Failure> {
    if text.len() != KEY {
        return Err(Failure::BadArgument);
    }
    let mut key = [0; 4];
    for (i, digit) in text.iter().enumerate() {
        let digit = (*digit as char).to_digit(16).ok_or(Failure::BadArgument)?;
        key[i / 16] |= u64::from(digit) << (4 * (i % 16));
    }
    let picker = picker::get()?;
    for _ in 0..picker.receive(key)? {
        let mut path = [0; MAX_PATH];
        let (length, grant) = picker.next(&mut path)?;
        let _ = mount(&path[..length], grant);
        let _ = delete(grant.0);
    }
    Ok(())
}

/// Lets the program find a file at the path where the other one has it, until it ends. The picker
/// checked that it's really the one from there.
fn mount(path: &[u8], grant: Endpoint) -> Result<(), Failure> {
    let name = Name::new(path)?;
    // What the program has already stays as it is, such as all files of a file manager. But what
    // came from an earlier drop can be an old version that someone replaced.
    if let Some(Kind::Served(at, rest)) = files::find_own(&name)? {
        let old = service::with(|files| files.status(at, rest.get()));
        let is_inside = !rest.get().is_empty();
        if old.is_ok_and(|old| is_inside || is_same(grant, old.number)) {
            return Ok(());
        }
    }
    let path = str::from_utf8(path).map_err(|_| Failure::BadArgument)?;
    files::mount_again(path, grant)
}

fn is_same(grant: Endpoint, number: u64) -> bool {
    let Ok(open) = service::open_grant(grant) else {
        return false;
    };
    let status = service::with(|files| files.status(open, b""));
    service::close(open);
    status.is_ok_and(|status| status.number == number)
}

/// The paths in a `text/uri-list`: a line for each address, and comments.
fn paths(list: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let lines = list.split(|byte| matches!(byte, b'\r' | b'\n' | 0));
    lines.filter_map(|line| {
        let rest = line.strip_prefix(b"file://")?;
        let rest = rest.strip_prefix(b"localhost").unwrap_or(rest);
        let path = decode(rest.starts_with(b"/").then_some(rest)?)?;
        // A directory can have a slash at its end.
        let end = path.iter().rposition(|byte| *byte != b'/')?;
        Some(path[..=end].to_vec())
    })
}

/// Turns `%20` into a space and so on.
fn decode(text: &[u8]) -> Option<Vec<u8>> {
    let mut decoded = Vec::with_capacity(text.len());
    let mut bytes = text.iter();
    while let Some(byte) = bytes.next() {
        decoded.push(match byte {
            b'%' => {
                let mut digit = || (*bytes.next()? as char).to_digit(16);
                (digit()? << 4 | digit()?) as u8
            }
            byte => *byte,
        });
    }
    Some(decoded)
}
