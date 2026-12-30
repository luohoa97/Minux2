//! Turns what a PS/2 keyboard (set 1) and mouse send into keys, by their Linux
//! numbers, and movements.

const RELEASED: u8 = 0x80;
const EXTENDED: u8 = 0xe0;

#[derive(Default)]
pub struct Decoder {
    /// The last byte was [`EXTENDED`].
    extended: bool,
}

impl Decoder {
    /// Takes the next byte. Returns a key and whether it's down, if the byte
    /// completes one. A key that is held down comes again and again.
    pub fn decode(&mut self, byte: u8) -> Option<(u8, bool)> {
        if byte == EXTENDED {
            self.extended = true;
            return None;
        }
        let (code, down) = (byte & !RELEASED, byte & RELEASED == 0);
        let number = if core::mem::take(&mut self.extended) {
            // Keys that older keyboards didn't have. They also send shift codes
            // here that nobody pressed, which must not count.
            match code {
                0x1c => 96,
                0x1d => 97,
                // Mute, quieter and louder.
                0x20 => 113,
                0x2e => 114,
                0x30 => 115,
                0x35 => 98,
                0x38 => 100,
                0x47 => 102,
                0x48 => 103,
                0x4b => 105,
                0x4d => 106,
                0x4f => 107,
                0x50 => 108,
                0x53 => 111,
                // The Super keys.
                0x5b => 125,
                0x5c => 126,
                _ => return None,
            }
        } else {
            // Linux took its numbers from this set. F12 is the last.
            match code {
                1..=0x58 => code,
                _ => return None,
            }
        };
        Some((number, down))
    }
}

/// Which keys are down, as bits by their numbers.
#[derive(Default)]
pub struct Held(u128);

impl Held {
    /// Returns whether this changes anything. A key that is held down comes again and again,
    /// but on Linux compositors never see that. They repeat keys themselves, after a while.
    /// If one came again before that, the wait would start anew each time.
    pub fn change(&mut self, number: u8, down: bool) -> bool {
        let bit = 1_u128.checked_shl(number.into()).unwrap_or(0);
        let old = self.0;
        self.0 = if down { old | bit } else { old & !bit };
        self.0 != old
    }
}

/// What the mouse did since its last packet.
#[derive(Clone, Copy)]
pub struct Movement {
    pub right: i32,
    pub down: i32,
    /// The left, right and middle button, as bits.
    pub buttons: u8,
    /// How many clicks the wheel turned towards the user.
    pub wheel: i32,
}

pub struct Packets {
    bytes: [u8; 4],
    length: usize,
    /// How long a packet is.
    size: usize,
}

impl Packets {
    /// A mouse with a wheel has another byte for it.
    pub fn new(wheel: bool) -> Self {
        Self {
            bytes: [0; 4],
            length: 0,
            size: if wheel { 4 } else { 3 },
        }
    }

    /// Takes the next byte, and returns the movement if it completes one.
    pub fn decode(&mut self, byte: u8) -> Option<Movement> {
        const ALWAYS_SET: u8 = 1 << 3;
        const LEFT: u8 = 1 << 4;
        const DOWN: u8 = 1 << 5;
        const TOO_FAR: u8 = 1 << 6 | 1 << 7;
        if self.length == 0 && byte & ALWAYS_SET == 0 {
            // It's in the middle of a packet whose start got lost.
            return None;
        }
        self.bytes[self.length] = byte;
        self.length = (self.length + 1) % self.size;
        if self.length != 0 {
            return None;
        }
        // Without a wheel, the last one stays 0.
        let [flags, x, y, wheel] = self.bytes;
        let distance = |low: u8, negative: u8| match flags {
            _ if flags & TOO_FAR != 0 => 0,
            _ if flags & negative != 0 => i32::from(low) - 256,
            _ => i32::from(low),
        };
        Some(Movement {
            right: distance(x, LEFT),
            down: -distance(y, DOWN),
            buttons: flags & 0b111,
            wheel: wheel.cast_signed().into(),
        })
    }
}
