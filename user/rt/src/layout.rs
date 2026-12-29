//! The US keyboard layout. Keys have their Linux numbers, which Wayland uses
//! too.

use crate::keyboard::Key;
use wayland::protocol::modifier::{CAPS_LOCK, CONTROL, SHIFT};

/// The keys by their number. Zero means that a key does nothing on its own.
const PLAIN: &[u8; 58] =
    b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] =
    b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

/// What a key means, together with the [`wayland::protocol::modifier`]s that
/// are on.
pub fn key(number: u8, modifiers: u32) -> Option<Key> {
    let Some(plain) = PLAIN.get(usize::from(number)) else {
        return match number {
            96 => Some(Key::ENTER),
            98 => Some(Key(b'/'.into())),
            102 => Some(Key::HOME),
            103 => Some(Key::UP),
            105 => Some(Key::LEFT),
            106 => Some(Key::RIGHT),
            107 => Some(Key::END),
            108 => Some(Key::DOWN),
            111 => Some(Key::DELETE),
            _ => None,
        };
    };
    if *plain == 0 {
        return None;
    }
    if modifiers & CONTROL != 0 && plain.is_ascii_lowercase() {
        return Some(Key::control(*plain));
    }
    let shift = modifiers & SHIFT != 0;
    let caps = modifiers & CAPS_LOCK != 0 && plain.is_ascii_lowercase();
    let keys = if shift != caps { SHIFTED } else { PLAIN };
    Some(Key(keys[usize::from(number)].into()))
}

/// Follows which keys are down, for programs that nobody tells about modifiers.
#[derive(Default)]
pub struct Modifiers {
    left_shift: bool,
    right_shift: bool,
    left_control: bool,
    right_control: bool,
    caps_lock: bool,
}

impl Modifiers {
    pub fn update(&mut self, number: u8, down: bool) {
        match number {
            42 => self.left_shift = down,
            54 => self.right_shift = down,
            29 => self.left_control = down,
            97 => self.right_control = down,
            58 if down => self.caps_lock = !self.caps_lock,
            _ => {}
        }
    }

    pub fn bits(&self) -> u32 {
        let bit = |on, bit| if on { bit } else { 0 };
        bit(self.left_shift || self.right_shift, SHIFT)
            | bit(self.left_control || self.right_control, CONTROL)
            | bit(self.caps_lock, CAPS_LOCK)
    }
}
