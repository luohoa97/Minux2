//! Turns the codes of a PS/2 keyboard (set 1) into keys.

use rt::keyboard::Key;

/// The keys by their code. Zero means that a key does nothing on its own.
const PLAIN: &[u8; 58] =
    b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] =
    b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

const RELEASED: u8 = 0x80;
const EXTENDED: u8 = 0xe0;

const CONTROL: u8 = 0x1d;
const LEFT_SHIFT: u8 = 0x2a;
const RIGHT_SHIFT: u8 = 0x36;
const CAPS_LOCK: u8 = 0x3a;

#[derive(Default)]
pub struct Decoder {
    /// The last byte was [`EXTENDED`].
    extended: bool,
    left_shift: bool,
    right_shift: bool,
    control: bool,
    caps_lock: bool,
}

impl Decoder {
    /// Takes the next byte, and returns the key if it completes one.
    pub fn decode(&mut self, byte: u8) -> Option<Key> {
        if byte == EXTENDED {
            self.extended = true;
            return None;
        }
        let (code, pressed) = (byte & !RELEASED, byte & RELEASED == 0);
        if core::mem::take(&mut self.extended) {
            return self.decode_extended(code, pressed);
        }
        match code {
            CONTROL => self.control = pressed,
            LEFT_SHIFT => self.left_shift = pressed,
            RIGHT_SHIFT => self.right_shift = pressed,
            CAPS_LOCK if pressed => self.caps_lock = !self.caps_lock,
            _ if pressed => return self.character(code),
            _ => {}
        }
        None
    }

    fn character(&self, code: u8) -> Option<Key> {
        let plain = *PLAIN.get(usize::from(code)).filter(|c| **c != 0)?;
        if self.control && plain.is_ascii_lowercase() {
            return Some(Key::control(plain));
        }
        let shift = self.left_shift || self.right_shift;
        let caps = self.caps_lock && plain.is_ascii_lowercase();
        let keys = if shift != caps { SHIFTED } else { PLAIN };
        Some(Key(keys[usize::from(code)].into()))
    }

    /// Keys that older keyboards didn't have. They also send shift codes here
    /// that nobody pressed, which must not count.
    fn decode_extended(&mut self, code: u8, pressed: bool) -> Option<Key> {
        let key = match code {
            CONTROL => {
                self.control = pressed;
                return None;
            }
            0x1c => Key::ENTER,
            0x35 => Key(b'/'.into()),
            0x47 => Key::HOME,
            0x48 => Key::UP,
            0x4b => Key::LEFT,
            0x4d => Key::RIGHT,
            0x4f => Key::END,
            0x50 => Key::DOWN,
            0x53 => Key::DELETE,
            _ => return None,
        };
        pressed.then_some(key)
    }
}
