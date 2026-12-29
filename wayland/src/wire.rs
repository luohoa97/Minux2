//! The format of messages. A message is a number of 32-bit words: the object it
//! is for, its length in bytes and what it does, and then the arguments.

/// No message is longer than this, in words.
pub const MAX_MESSAGE: usize = 1024;

/// The words before the arguments.
pub const HEADER: usize = 2;

/// A message to send. Every one that this crate sends is short.
pub struct Writer {
    words: [u32; Self::ROOM],
    length: usize,
}

impl Writer {
    const ROOM: usize = 64;

    pub fn new(object: u32, opcode: u16) -> Self {
        let mut words = [0; Self::ROOM];
        words[0] = object;
        words[1] = opcode.into();
        Self {
            words,
            length: HEADER,
        }
    }

    pub fn uint(mut self, value: u32) -> Self {
        self.words[self.length] = value;
        self.length += 1;
        self
    }

    pub fn int(self, value: i32) -> Self {
        self.uint(value.cast_unsigned())
    }

    pub fn string(self, text: &str) -> Self {
        // It ends with a zero, which counts.
        let mut writer = self.uint(text.len() as u32 + 1);
        for word in 0..(text.len() + 1).div_ceil(4) {
            let byte = |i: usize| text.as_bytes().get(word * 4 + i).copied().unwrap_or(0);
            writer = writer.uint(u32::from_le_bytes(core::array::from_fn(byte)));
        }
        writer
    }

    pub fn array(self, items: impl ExactSizeIterator<Item = u32>) -> Self {
        let writer = self.uint(items.len() as u32 * 4);
        items.fold(writer, Self::uint)
    }

    pub fn finish(&mut self) -> &[u32] {
        let opcode = self.words[1] & 0xffff;
        self.words[1] = (self.length as u32 * 4) << 16 | opcode;
        &self.words[..self.length]
    }
}

/// The start of a message that was received.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub object: u32,
    pub opcode: u16,
    /// Of the whole message, in words.
    pub length: usize,
}

impl Header {
    /// Returns nothing if no message can start like this.
    pub fn read([object, second]: [u32; HEADER]) -> Option<Self> {
        let bytes = (second >> 16) as usize;
        let length = bytes / 4;
        let valid = bytes.is_multiple_of(4) && (HEADER..=MAX_MESSAGE).contains(&length);
        valid.then_some(Self {
            object,
            opcode: second as u16,
            length,
        })
    }
}

/// The arguments of a message that was received. Each function takes the next
/// one, and returns nothing if it isn't there.
pub struct Reader<'a>(pub &'a [u32]);

impl<'a> Reader<'a> {
    pub fn uint(&mut self) -> Option<u32> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    pub fn int(&mut self) -> Option<i32> {
        self.uint().map(u32::cast_signed)
    }

    pub fn array(&mut self) -> Option<&'a [u32]> {
        let bytes = self.uint()? as usize;
        let (array, rest) = self.0.split_at_checked(bytes.div_ceil(4))?;
        self.0 = rest;
        Some(array)
    }

    pub fn string(&mut self) -> Option<Text<'a>> {
        let length = (*self.0.first()? as usize).checked_sub(1)?;
        let words = self.array()?;
        let text = Text { words, length };
        (text.byte(length) == 0).then_some(text)
    }
}

/// A string in a message. It may not be UTF-8.
#[derive(Clone, Copy)]
pub struct Text<'a> {
    words: &'a [u32],
    length: usize,
}

impl Text<'_> {
    fn byte(&self, i: usize) -> u8 {
        self.words[i / 4].to_le_bytes()[i % 4]
    }

    pub fn is(&self, text: &str) -> bool {
        self.length == text.len() && text.bytes().enumerate().all(|(i, b)| self.byte(i) == b)
    }
}

/// Fixed-point numbers have 8 bits after the point.
pub fn to_fixed(value: i32) -> i32 {
    value.wrapping_mul(256)
}

pub fn from_fixed(value: i32) -> i32 {
    value >> 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        let mut writer = Writer::new(7, 3)
            .uint(1)
            .int(-2)
            .string("abcd")
            .string("")
            .array([5, 6].into_iter());
        let words = writer.finish();
        let header = Header::read([words[0], words[1]]).unwrap();
        assert_eq!((header.object, header.opcode), (7, 3));
        assert_eq!(header.length, words.len());
        let mut reader = Reader(&words[HEADER..]);
        assert_eq!(reader.uint(), Some(1));
        assert_eq!(reader.int(), Some(-2));
        assert!(reader.string().unwrap().is("abcd"));
        assert!(reader.string().unwrap().is(""));
        assert_eq!(reader.array(), Some(&[5, 6][..]));
        assert_eq!(reader.uint(), None);
    }

    #[test]
    fn refuses_nonsense() {
        assert_eq!(Header::read([1, 4 << 16]), None);
        assert_eq!(Header::read([1, 9 << 16]), None);
        assert_eq!(Header::read([1, 0xfffc << 16]), None);
        // Longer than the message, too short, and without a zero at the end.
        assert!(Reader(&[100, 0]).string().is_none());
        assert!(Reader(&[u32::MAX, 0]).string().is_none());
        assert!(Reader(&[0]).string().is_none());
        assert!(Reader(&[4, 0x6161_6161]).string().is_none());
    }
}
