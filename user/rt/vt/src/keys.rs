//! Keys, and the bytes that terminals turn them into.

/// A key that was pressed. Most are the ASCII character they type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(pub u64);

impl Key {
    pub const BACKSPACE: Self = Self(0x08);
    pub const TAB: Self = Self(0x09);
    pub const ENTER: Self = Self(0x0a);
    pub const ESCAPE: Self = Self(0x1b);
    pub const UP: Self = Self(0x100);
    pub const DOWN: Self = Self(0x101);
    pub const LEFT: Self = Self(0x102);
    pub const RIGHT: Self = Self(0x103);
    pub const HOME: Self = Self(0x104);
    pub const END: Self = Self(0x105);
    pub const DELETE: Self = Self(0x106);
    /// Not a key: someone clicked on the window's close button.
    pub const CLOSE: Self = Self(0x107);

    /// Control and C.
    pub const INTERRUPT: Self = Self::control(b'c');

    /// A letter together with the control key.
    pub const fn control(letter: u8) -> Self {
        Self((letter & 0x1f) as u64)
    }

    /// The character, if it's one that can be printed.
    pub fn character(self) -> Option<u8> {
        u8::try_from(self.0)
            .ok()
            .filter(|c| c.is_ascii_graphic() || *c == b' ')
    }

    /// What a terminal sends for this key. Programs can ask for other codes for the
    /// arrows, which is what `application` says.
    pub fn encode(self, application: bool) -> Encoded {
        let arrow = |letter| {
            let middle = if application { b'O' } else { b'[' };
            Encoded::new(&[0x1b, middle, letter])
        };
        match self {
            Self::BACKSPACE => Encoded::new(&[0x7f]),
            Self::ENTER => Encoded::new(b"\r"),
            Self::UP => arrow(b'A'),
            Self::DOWN => arrow(b'B'),
            Self::RIGHT => arrow(b'C'),
            Self::LEFT => arrow(b'D'),
            Self::HOME => arrow(b'H'),
            Self::END => arrow(b'F'),
            Self::DELETE => Encoded::new(b"\x1b[3~"),
            Self(byte @ 0..0x80) => Encoded::new(&[byte as u8]),
            _ => Encoded::new(b""),
        }
    }
}

/// The bytes for one key.
#[derive(Clone, Copy)]
pub struct Encoded {
    bytes: [u8; 4],
    length: usize,
}

impl Encoded {
    fn new(text: &[u8]) -> Self {
        let mut bytes = [0; 4];
        bytes[..text.len()].copy_from_slice(text);
        Self {
            bytes,
            length: text.len(),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// Turns bytes back into keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decoder(State);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Start,
    /// After an escape, which could also be the key.
    Escape,
    /// After an escape and `[` or `O`, with the first number so far.
    Code { number: u8, more: bool },
}

impl Decoder {
    /// Returns a key when a byte completes one. Codes for keys that [`Key`] doesn't
    /// have get lost, and so does everything outside ASCII.
    pub fn push(&mut self, byte: u8) -> Option<Key> {
        match (self.0, byte) {
            (_, 0x1b) => {
                let before = core::mem::replace(&mut self.0, State::Escape);
                (before == State::Escape).then_some(Key::ESCAPE)
            }
            (State::Escape, b'[' | b'O') => {
                self.0 = State::Code {
                    number: 0,
                    more: false,
                };
                None
            }
            // After an escape, this is a key together with alt, which counts as
            // the key alone.
            (State::Start | State::Escape, _) => {
                self.0 = State::Start;
                match byte {
                    b'\r' => Some(Key::ENTER),
                    0x7f => Some(Key::BACKSPACE),
                    0..0x80 => Some(Key(byte.into())),
                    _ => None,
                }
            }
            (State::Code { number, more }, b'0'..=b'9') => {
                let digit = byte - b'0';
                let next = number.saturating_mul(10).saturating_add(digit);
                let number = if more { number } else { next };
                self.0 = State::Code { number, more };
                None
            }
            // What comes after a semicolon says which other keys are down.
            (State::Code { number, .. }, 0x20..=0x3f) => {
                self.0 = State::Code { number, more: true };
                None
            }
            (State::Code { number, .. }, _) => {
                self.0 = State::Start;
                match (byte, number) {
                    (b'A', _) => Some(Key::UP),
                    (b'B', _) => Some(Key::DOWN),
                    (b'C', _) => Some(Key::RIGHT),
                    (b'D', _) => Some(Key::LEFT),
                    (b'H', _) | (b'~', 1 | 7) => Some(Key::HOME),
                    (b'F', _) | (b'~', 4 | 8) => Some(Key::END),
                    (b'~', 3) => Some(Key::DELETE),
                    _ => None,
                }
            }
        }
    }

    /// Whether an escape came that may be a key, or the start of a longer code.
    pub fn is_unsure(&self) -> bool {
        self.0 == State::Escape
    }

    /// Call this if nothing came for a while. Then the escape was a key.
    pub fn give_up(&mut self) -> Option<Key> {
        let was_unsure = self.is_unsure();
        self.0 = State::Start;
        was_unsure.then_some(Key::ESCAPE)
    }
}
