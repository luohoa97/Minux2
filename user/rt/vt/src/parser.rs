//! Takes the bytes apart. What they mean is up to [`crate::screen`].

const MAX_NUMBERS: usize = 16;

/// An escape code that starts with `ESC [`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Code {
    numbers: [u16; MAX_NUMBERS],
    count: usize,
    /// The `?`, `>` or `=` in front, or zero.
    pub private: u8,
    /// Whether something comes between the numbers and the letter, which makes it
    /// another code.
    pub unusual: bool,
}

impl Code {
    /// All numbers. There is always one, which is zero if it was left out.
    pub fn numbers(&self) -> &[u16] {
        &self.numbers[..=self.count.min(MAX_NUMBERS - 1)]
    }

    pub fn number(&self, i: usize) -> u16 {
        self.numbers().get(i).copied().unwrap_or(0)
    }

    /// For numbers that say how often or where, and are 1 if they were left out.
    pub fn at_least_one(&self, i: usize) -> usize {
        self.number(i).max(1).into()
    }

    fn push(&mut self, byte: u8) {
        match byte {
            b'0'..=b'9' => {
                if let Some(number) = self.numbers.get_mut(self.count) {
                    let digit = u16::from(byte - b'0');
                    *number = number.saturating_mul(10).saturating_add(digit);
                }
            }
            b';' | b':' => self.count += 1,
            b'<'..=b'?' => self.private = byte,
            _ => self.unusual = true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Print(char),
    /// A control character.
    Control(u8),
    /// `ESC` and one byte.
    Escape(u8),
    /// `ESC [`, numbers and a letter.
    Code(Code, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Text,
    Escape,
    /// One more byte belongs to an escape code that nobody here needs.
    Skip,
    Code(Code),
    /// Something longer, such as a title. It ends with a bell or `ESC \`.
    String,
    /// In a character outside ASCII: its bits so far, and how many bytes are left.
    Character {
        bits: u32,
        left: u8,
        /// Smaller ones have no business being this long.
        least: u32,
    },
}

pub struct Parser(State);

impl Parser {
    pub const fn new() -> Self {
        Self(State::Text)
    }

    pub fn push(&mut self, byte: u8) -> Option<Action> {
        if let State::Character { bits, left, least } = self.0 {
            if byte & 0xc0 == 0x80 {
                let (bits, left) = (bits << 6 | u32::from(byte & 0x3f), left - 1);
                self.0 = State::Character { bits, left, least };
                if left > 0 {
                    return None;
                }
                self.0 = State::Text;
                let character = char::from_u32(bits).filter(|_| bits >= least);
                return Some(Action::Print(
                    character.unwrap_or(char::REPLACEMENT_CHARACTER),
                ));
            }
            // It broke off, and this byte is something else.
            self.0 = State::Text;
        }
        match (self.0, byte) {
            (State::String, 0x07) => self.0 = State::Text,
            (_, 0x1b) => self.0 = State::Escape,
            (State::String, _) => {}
            // This ends any code.
            (_, 0x18 | 0x1a) => self.0 = State::Text,
            (_, 0..0x20) => return Some(Action::Control(byte)),
            (_, 0x7f) => {}
            (State::Text, _) => return self.text(byte),
            (State::Escape, b'[') => self.0 = State::Code(Code::default()),
            (State::Escape, b']' | b'P' | b'X' | b'^' | b'_') => self.0 = State::String,
            (State::Escape, 0x20..=0x2f) => self.0 = State::Skip,
            (State::Escape, _) => {
                self.0 = State::Text;
                return Some(Action::Escape(byte));
            }
            (State::Skip, _) => self.0 = State::Text,
            (State::Code(mut code), 0x20..=0x3f) => {
                code.push(byte);
                self.0 = State::Code(code);
            }
            (State::Code(code), _) => {
                self.0 = State::Text;
                return Some(Action::Code(code, byte));
            }
            (State::Character { .. }, _) => unreachable!("it was handled above"),
        }
        None
    }

    fn text(&mut self, byte: u8) -> Option<Action> {
        let (bits, left, least) = match byte {
            0..0x80 => return Some(Action::Print(byte.into())),
            0xc0..0xe0 => (byte & 0x1f, 1, 0x80),
            0xe0..0xf0 => (byte & 0x0f, 2, 0x800),
            0xf0..0xf8 => (byte & 0x07, 3, 0x1_0000),
            _ => return Some(Action::Print(char::REPLACEMENT_CHARACTER)),
        };
        self.0 = State::Character {
            bits: bits.into(),
            left,
            least,
        };
        None
    }
}
