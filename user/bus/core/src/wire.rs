//! D-Bus messages as bytes. Everything here comes from programs that nobody has to trust, and
//! what one sends goes on to others, so nothing leaves that isn't valid.

use alloc::{string::String, vec::Vec};

/// The longest message. The specification allows 128 MB, but nobody needs that.
pub const MAX_MESSAGE: usize = 4 << 20;
/// How deep arrays, structures and variants can be in each other.
const MAX_DEPTH: usize = 32;
const MAX_NAME: usize = 255;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

type Result<T> = core::result::Result<T, Invalid>;

fn check(is_valid: bool) -> Result<()> {
    is_valid.then_some(()).ok_or(Invalid)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Call = 1,
    Return,
    Error,
    Signal,
}

pub const NO_REPLY: u8 = 1;

/// Reads values, which are aligned to their size from the start of the message.
#[derive(Clone)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    is_big: bool,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], is_big: bool) -> Self {
        Self {
            bytes,
            at: 0,
            is_big,
        }
    }

    pub fn is_done(&self) -> bool {
        self.at == self.bytes.len()
    }

    /// The bytes in between must be zeros.
    fn align(&mut self, to: usize) -> Result<()> {
        let end = self.at.next_multiple_of(to);
        let padding = self.bytes.get(self.at..end).ok_or(Invalid)?;
        check(padding.iter().all(|byte| *byte == 0))?;
        self.at = end;
        Ok(())
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(count).ok_or(Invalid)?;
        let taken = self.bytes.get(self.at..end).ok_or(Invalid)?;
        self.at = end;
        Ok(taken)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn u32(&mut self) -> Result<u32> {
        self.align(4)?;
        let bytes = self.take(4)?.try_into().map_err(|_| Invalid)?;
        Ok(match self.is_big {
            true => u32::from_be_bytes(bytes),
            false => u32::from_le_bytes(bytes),
        })
    }

    pub fn u64(&mut self) -> Result<u64> {
        self.align(8)?;
        let bytes = self.take(8)?.try_into().map_err(|_| Invalid)?;
        Ok(match self.is_big {
            true => u64::from_be_bytes(bytes),
            false => u64::from_le_bytes(bytes),
        })
    }

    /// Reads an array of bytes.
    pub fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    /// Reads a dictionary with the type `a{sv}`. Calls `f` with each key, the type of its value
    /// and a reader for that, which it can also leave alone.
    pub fn dictionary(&mut self, mut f: impl FnMut(&'a str, &'a str, Self)) -> Result<()> {
        let length = self.u32()? as usize;
        self.align(8)?;
        let end = self.at.checked_add(length).ok_or(Invalid)?;
        while self.at < end {
            self.align(8)?;
            let key = self.string()?;
            let kind = self.signature()?;
            f(key, kind, Self { ..*self });
            self.skip(kind, 0)?;
        }
        check(self.at == end)
    }

    fn text(&mut self, length: usize) -> Result<&'a str> {
        let text = str::from_utf8(self.take(length)?).map_err(|_| Invalid)?;
        check(self.u8()? == 0 && !text.contains('\0'))?;
        Ok(text)
    }

    pub fn string(&mut self) -> Result<&'a str> {
        let length = self.u32()? as usize;
        self.text(length)
    }

    fn path(&mut self) -> Result<&'a str> {
        let path = self.string()?;
        check(is_path(path))?;
        Ok(path)
    }

    fn signature(&mut self) -> Result<&'a str> {
        let length = self.u8()?.into();
        let signature = self.text(length)?;
        check_signature(signature)?;
        Ok(signature)
    }

    /// Goes over a value with this complete type.
    fn skip(&mut self, kind: &str, depth: usize) -> Result<()> {
        check(depth < 2 * MAX_DEPTH)?;
        let first = *kind.as_bytes().first().ok_or(Invalid)?;
        self.align(alignment(first))?;
        match first {
            b'y' => self.take(1).map(|_| ()),
            b'n' | b'q' => self.take(2).map(|_| ()),
            b'i' | b'u' => self.take(4).map(|_| ()),
            b'x' | b't' | b'd' => self.take(8).map(|_| ()),
            b'b' => check(self.u32()? <= 1),
            b's' => self.string().map(|_| ()),
            b'o' => self.path().map(|_| ()),
            b'g' => self.signature().map(|_| ()),
            b'v' => {
                let kind = self.signature()?;
                check(first_type(kind)? == kind.len() && !kind.is_empty())?;
                self.skip(kind, depth + 1)
            }
            b'a' => {
                let length = self.u32()? as usize;
                let kind = &kind[1..];
                self.align(alignment(kind.as_bytes()[0]))?;
                let end = self.at.checked_add(length).ok_or(Invalid)?;
                check(end <= self.bytes.len())?;
                while self.at < end {
                    self.skip(kind, depth + 1)?;
                }
                check(self.at == end)
            }
            b'(' | b'{' => {
                let mut inner = &kind[1..kind.len() - 1];
                while !inner.is_empty() {
                    let (one, rest) = inner.split_at(first_type(inner)?);
                    self.skip(one, depth + 1)?;
                    inner = rest;
                }
                Ok(())
            }
            // File descriptors can't go from one program to another.
            _ => Err(Invalid),
        }
    }
}

pub(crate) fn alignment(kind: u8) -> usize {
    match kind {
        b'n' | b'q' => 2,
        b'i' | b'u' | b'b' | b's' | b'o' | b'a' => 4,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 1,
    }
}

/// How long the first complete type of a signature is.
fn first_type(signature: &str) -> Result<usize> {
    type_length(signature.as_bytes(), 0, 0, false)
}

fn type_length(kinds: &[u8], arrays: usize, structures: usize, in_array: bool) -> Result<usize> {
    check(arrays <= MAX_DEPTH && structures <= MAX_DEPTH)?;
    match *kinds.first().ok_or(Invalid)? {
        b'y' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b'b' | b's' | b'o' | b'g'
        | b'v' | b'h' => Ok(1),
        b'a' => Ok(1 + type_length(&kinds[1..], arrays + 1, structures, true)?),
        b'(' => {
            let mut at = 1;
            while *kinds.get(at).ok_or(Invalid)? != b')' {
                at += type_length(&kinds[at..], arrays, structures + 1, false)?;
            }
            check(at > 1)?;
            Ok(at + 1)
        }
        // A key and a value, only in arrays. Keys are simple.
        b'{' if in_array => {
            let key = *kinds.get(1).ok_or(Invalid)?;
            check(!matches!(key, b'a' | b'(' | b'{' | b'v'))?;
            let first = type_length(&kinds[1..], arrays, structures + 1, false)?;
            let value = type_length(&kinds[1 + first..], arrays, structures + 1, false)?;
            let end = 1 + first + value;
            check(kinds.get(end) == Some(&b'}'))?;
            Ok(end + 1)
        }
        _ => Err(Invalid),
    }
}

fn check_signature(signature: &str) -> Result<()> {
    check(signature.len() <= MAX_NAME && signature.is_ascii())?;
    let mut rest = signature;
    while !rest.is_empty() {
        rest = &rest[first_type(rest)?..];
    }
    Ok(())
}

fn is_word(word: &str, more: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || c == '_' || more.contains(c);
    !word.is_empty() && word.chars().all(is_fine)
}

pub fn is_path(path: &str) -> bool {
    path == "/"
        || path
            .strip_prefix('/')
            .is_some_and(|rest| rest.split('/').all(|part| is_word(part, "")))
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn is_member(name: &str) -> bool {
    name.len() <= MAX_NAME && is_word(name, "") && !starts_with_digit(name)
}

fn is_interface(name: &str) -> bool {
    name.contains('.') && name.len() <= MAX_NAME && name.split('.').all(is_member)
}

/// Whether programs can ask for this name.
pub fn is_well_known(name: &str) -> bool {
    let is_part = |part| is_word(part, "-") && !starts_with_digit(part);
    name.contains('.') && name.len() <= MAX_NAME && name.split('.').all(is_part)
}

fn is_bus_name(name: &str) -> bool {
    let is_unique = |rest: &str| rest.contains('.') && rest.split('.').all(|p| is_word(p, "-"));
    is_well_known(name) || name.len() <= MAX_NAME && name.strip_prefix(':').is_some_and(is_unique)
}

/// What a dictionary that goes out can have in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    Number(u32),
    Long(u64),
    Strings(&'a [&'a str]),
}

/// A message without what only its bytes need.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    is_big: bool,
    pub kind: Kind,
    pub flags: u8,
    pub serial: u32,
    pub reply_to: Option<u32>,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub error: Option<String>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub signature: String,
    pub body: Vec<u8>,
}

/// How many bytes the message has that starts here, or nothing if it takes more to know.
pub fn length(start: &[u8]) -> Result<Option<usize>> {
    let Some(start) = start.get(..16) else {
        return Ok(None);
    };
    let mut reader = Reader::new(start, start[0] == b'B');
    check(matches!(start[0], b'l' | b'B') && start[3] == 1)?;
    reader.at = 4;
    let body = reader.u32()? as usize;
    reader.at = 12;
    let fields = reader.u32()? as usize;
    check(body <= MAX_MESSAGE && fields <= MAX_MESSAGE)?;
    let length = (16 + fields).next_multiple_of(8) + body;
    check(length <= MAX_MESSAGE)?;
    Ok(Some(length))
}

impl Message {
    pub fn new(kind: Kind) -> Self {
        Self {
            is_big: false,
            kind,
            flags: NO_REPLY,
            serial: 1,
            reply_to: None,
            path: None,
            interface: None,
            member: None,
            error: None,
            destination: None,
            sender: None,
            signature: String::new(),
            body: Vec::new(),
        }
    }

    /// Reads exactly one message.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        check(length(bytes)? == Some(bytes.len()))?;
        let is_big = bytes[0] == b'B';
        let kind = match bytes[1] {
            1 => Kind::Call,
            2 => Kind::Return,
            3 => Kind::Error,
            4 => Kind::Signal,
            _ => return Err(Invalid),
        };
        let mut reader = Reader::new(bytes, is_big);
        reader.at = 8;
        let mut message = Self {
            is_big,
            flags: bytes[2],
            serial: reader.u32()?,
            ..Self::new(kind)
        };
        check(message.serial != 0)?;
        let end = 16 + reader.u32()? as usize;
        while reader.at < end {
            reader.align(8)?;
            let field = reader.u8()?;
            let kind = reader.signature()?;
            let text = match (field, kind) {
                (1, "o") => (&mut message.path, reader.path()?),
                (2, "s") => (&mut message.interface, reader.string()?),
                (3, "s") => (&mut message.member, reader.string()?),
                (4, "s") => (&mut message.error, reader.string()?),
                (6, "s") => (&mut message.destination, reader.string()?),
                (7, "s") => (&mut message.sender, reader.string()?),
                (5, "u") => {
                    let serial = reader.u32()?;
                    check(serial != 0 && message.reply_to.replace(serial).is_none())?;
                    continue;
                }
                (8, "g") => {
                    check(message.signature.is_empty())?;
                    message.signature = reader.signature()?.into();
                    continue;
                }
                (9, "u") => {
                    check(reader.u32()? == 0)?;
                    continue;
                }
                (0..=9, _) => return Err(Invalid),
                // From a newer specification.
                _ => {
                    check(first_type(kind)? == kind.len())?;
                    reader.skip(kind, 0)?;
                    continue;
                }
            };
            check(text.0.replace(text.1.into()).is_none())?;
        }
        check(reader.at == end)?;
        reader.align(8)?;
        message.body = bytes[reader.at..].into();
        message.check()?;
        Ok(message)
    }

    fn check(&self) -> Result<()> {
        let is = |field: &Option<String>, f: fn(&str) -> bool| field.as_deref().is_none_or(f);
        check(is(&self.interface, is_interface) && is(&self.member, is_member))?;
        check(is(&self.error, is_interface))?;
        check(is(&self.destination, is_bus_name) && is(&self.sender, is_bus_name))?;
        check(match self.kind {
            Kind::Call => self.path.is_some() && self.member.is_some(),
            Kind::Return => self.reply_to.is_some(),
            Kind::Error => self.reply_to.is_some() && self.error.is_some(),
            Kind::Signal => {
                self.path.is_some() && self.interface.is_some() && self.member.is_some()
            }
        })?;
        let mut reader = self.reader();
        let mut rest = &*self.signature;
        while !rest.is_empty() {
            let (one, others) = rest.split_at(first_type(rest)?);
            reader.skip(one, 0)?;
            rest = others;
        }
        check(reader.is_done())
    }

    /// Reads the body.
    pub fn reader(&self) -> Reader<'_> {
        Reader::new(&self.body, self.is_big)
    }

    /// The argument with this number, if it's a string or a path. The second value says
    /// whether it's a path.
    pub fn text(&self, number: usize) -> Option<(&str, bool)> {
        let mut reader = self.reader();
        let mut rest = &*self.signature;
        for _ in 0..number {
            let (one, others) = rest.split_at(first_type(rest).ok()?);
            reader.skip(one, 0).ok()?;
            rest = others;
        }
        match rest.as_bytes().first()? {
            b's' => Some((reader.string().ok()?, false)),
            b'o' => Some((reader.string().ok()?, true)),
            _ => None,
        }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut to = Writer {
            bytes: Vec::with_capacity(256 + self.body.len()),
            is_big: self.is_big,
        };
        to.bytes.push(if self.is_big { b'B' } else { b'l' });
        to.bytes.extend([self.kind as u8, self.flags, 1]);
        to.u32(self.body.len() as u32);
        to.u32(self.serial);
        to.u32(0);
        for (number, kind, text) in [
            (1, b'o', &self.path),
            (2, b's', &self.interface),
            (3, b's', &self.member),
            (4, b's', &self.error),
            (6, b's', &self.destination),
            (7, b's', &self.sender),
        ] {
            if let Some(text) = text {
                to.align(8);
                to.bytes.extend([number, 1, kind, 0]);
                to.string(text);
            }
        }
        if let Some(serial) = self.reply_to {
            to.align(8);
            to.bytes.extend([5, 1, b'u', 0]);
            to.u32(serial);
        }
        if !self.signature.is_empty() {
            to.align(8);
            to.bytes.extend([8, 1, b'g', 0, self.signature.len() as u8]);
            to.bytes.extend(self.signature.bytes());
            to.bytes.push(0);
        }
        let fields = to.number(to.bytes.len() as u32 - 16);
        to.bytes[12..16].copy_from_slice(&fields);
        to.align(8);
        to.bytes.extend(&self.body);
        to.bytes
    }

    /// Adds strings to the body, if that has only such.
    pub fn with_strings(mut self, strings: &[&str]) -> Self {
        let mut to = self.writer();
        for string in strings {
            to.string(string);
        }
        self.body = to.bytes;
        self.signature.extend(strings.iter().map(|_| 's'));
        self
    }

    pub fn with_path(mut self, path: &str) -> Self {
        let mut to = self.writer();
        to.string(path);
        self.body = to.bytes;
        self.signature.push('o');
        self
    }

    pub fn with_number(mut self, number: u32) -> Self {
        let mut to = self.writer();
        to.u32(number);
        self.body = to.bytes;
        self.signature.push('u');
        self
    }

    pub fn with_bool(self, value: bool) -> Self {
        let mut this = self.with_number(value.into());
        this.signature.pop();
        this.signature.push('b');
        this
    }

    /// Adds an array of strings.
    pub fn with_list(mut self, strings: &[&str]) -> Self {
        let mut to = self.writer();
        to.list(strings);
        self.body = to.bytes;
        self.signature.push_str("as");
        self
    }

    /// Adds a value with its type.
    pub fn with_variant(mut self, value: Value) -> Self {
        let mut to = self.writer();
        to.variant(value);
        self.body = to.bytes;
        self.signature.push('v');
        self
    }

    /// Adds a dictionary with the type `a{sv}`.
    pub fn with_dictionary(mut self, entries: &[(&str, Value)]) -> Self {
        let mut to = self.writer();
        to.array(8, |to| {
            for (key, value) in entries {
                to.align(8);
                to.string(key);
                to.variant(*value);
            }
        });
        self.body = to.bytes;
        self.signature.push_str("a{sv}");
        self
    }

    pub(crate) fn writer(&mut self) -> Writer {
        Writer {
            bytes: core::mem::take(&mut self.body),
            is_big: self.is_big,
        }
    }
}

pub(crate) struct Writer {
    pub(crate) bytes: Vec<u8>,
    is_big: bool,
}

impl Writer {
    pub(crate) fn align(&mut self, to: usize) {
        self.bytes.resize(self.bytes.len().next_multiple_of(to), 0);
    }

    fn number(&self, number: u32) -> [u8; 4] {
        match self.is_big {
            true => number.to_be_bytes(),
            false => number.to_le_bytes(),
        }
    }

    pub(crate) fn u32(&mut self, number: u32) {
        self.align(4);
        self.bytes.extend(self.number(number));
    }

    pub(crate) fn u64(&mut self, number: u64) {
        self.align(8);
        self.bytes.extend(match self.is_big {
            true => number.to_be_bytes(),
            false => number.to_le_bytes(),
        });
    }

    pub(crate) fn signature(&mut self, signature: &str) {
        self.bytes.push(signature.len() as u8);
        self.bytes.extend(signature.bytes());
        self.bytes.push(0);
    }

    /// Writes how long the values are that `fill` writes. The gap before the first one
    /// doesn't count.
    pub(crate) fn array(&mut self, alignment: usize, fill: impl FnOnce(&mut Self)) {
        self.u32(0);
        let place = self.bytes.len() - 4;
        self.align(alignment);
        let start = self.bytes.len();
        fill(self);
        let length = self.number((self.bytes.len() - start) as u32);
        self.bytes[place..place + 4].copy_from_slice(&length);
    }

    pub(crate) fn string(&mut self, text: &str) {
        self.u32(text.len() as u32);
        self.bytes.extend(text.bytes());
        self.bytes.push(0);
    }

    fn list(&mut self, strings: &[&str]) {
        self.array(4, |to| strings.iter().for_each(|string| to.string(string)));
    }

    fn variant(&mut self, value: Value) {
        let kind = match value {
            Value::Number(_) => "u",
            Value::Long(_) => "t",
            Value::Strings(_) => "as",
        };
        self.signature(kind);
        match value {
            Value::Number(number) => self.u32(number),
            Value::Long(number) => self.u64(number),
            Value::Strings(strings) => self.list(strings),
        }
    }
}
