//! Values for the body of a message, for a service that writes its own answers.

use crate::wire::{Message, Writer, alignment};
use alloc::{boxed::Box, string::String, vec::Vec};

/// One value with its type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    U32(u32),
    U64(u64),
    Text(String),
    Path(String),
    /// An array of bytes, such as a path of a file, which ends with a zero.
    Bytes(Vec<u8>),
    /// The type of all values in it, because there can be none.
    List(&'static str, Vec<Value>),
    Structure(Vec<Value>),
    /// A key and its value, only in a list.
    Entry(Box<(Value, Value)>),
    /// Has its own type with it.
    Variant(Box<Value>),
}

impl Value {
    pub fn text(text: &str) -> Self {
        Self::Text(text.into())
    }

    pub fn path(path: &str) -> Self {
        Self::Path(path.into())
    }

    pub fn variant(self) -> Self {
        Self::Variant(Box::new(self))
    }

    pub fn entry(key: Self, value: Self) -> Self {
        Self::Entry(Box::new((key, value)))
    }

    pub fn signature(&self) -> String {
        let mut signature = String::new();
        self.add_signature(&mut signature);
        signature
    }

    fn add_signature(&self, to: &mut String) {
        match self {
            Self::Bool(_) => to.push('b'),
            Self::U32(_) => to.push('u'),
            Self::U64(_) => to.push('t'),
            Self::Text(_) => to.push('s'),
            Self::Path(_) => to.push('o'),
            Self::Bytes(_) => to.push_str("ay"),
            Self::Variant(_) => to.push('v'),
            Self::List(kind, _) => {
                to.push('a');
                to.push_str(kind);
            }
            Self::Structure(values) => {
                to.push('(');
                values.iter().for_each(|value| value.add_signature(to));
                to.push(')');
            }
            Self::Entry(entry) => {
                to.push('{');
                entry.0.add_signature(to);
                entry.1.add_signature(to);
                to.push('}');
            }
        }
    }

    fn write(&self, to: &mut Writer) {
        match self {
            Self::Bool(value) => to.u32((*value).into()),
            Self::U32(value) => to.u32(*value),
            Self::U64(value) => to.u64(*value),
            Self::Text(text) | Self::Path(text) => to.string(text),
            Self::Bytes(bytes) => to.array(1, |to| to.bytes.extend(bytes)),
            Self::Variant(value) => {
                to.signature(&value.signature());
                value.write(to);
            }
            Self::List(kind, values) => {
                to.array(alignment(kind.as_bytes()[0]), |to| {
                    values.iter().for_each(|value| value.write(to));
                });
            }
            Self::Structure(values) => {
                to.align(8);
                values.iter().for_each(|value| value.write(to));
            }
            Self::Entry(entry) => {
                to.align(8);
                entry.0.write(to);
                entry.1.write(to);
            }
        }
    }
}

impl Message {
    /// Adds a value to the body.
    pub fn with(mut self, value: &Value) -> Self {
        let mut to = self.writer();
        value.write(&mut to);
        self.body = to.bytes;
        value.add_signature(&mut self.signature);
        self
    }
}
