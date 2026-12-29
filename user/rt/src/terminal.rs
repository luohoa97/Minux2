//! How programs and terminals talk. A program writes text with [`crate::text`],
//! with the escape codes that [`vt`] knows, and reads what someone types as bytes.
//! Whether there is a window, a whole screen or a serial port behind it makes no
//! difference.
//!
//! The shell has the terminal, and shares it with the programs that it starts.
//! Those can read and write, but only the shell learns about control and C.

use crate::{
    Endpoint, Extra, Message, Notification, Received, clock,
    object::{copy, delete},
    text::{self, OK, REFUSED},
};
use abi::{Error, rights};
use core::num::NonZeroU32;
use vt::{Decoder, Key};

/// Takes some of the input, without waiting. The answer is like [`text::WRITE`],
/// with [`OK`] as the label.
pub const READ: u64 = 32;
/// Returns how many columns and rows there are.
pub const SIZE: u64 = 33;
/// Sends a notification that tells the program about new input, instead of the one
/// from before. Comes at once if there is some already.
pub const LISTEN: u64 = 34;
/// Sends a notification for control and C, which is then no input any more.
/// Without a notification, it is again.
pub const INTERRUPT: u64 = 35;
/// Returns an endpoint for a program that may only do the things above, except for
/// [`INTERRUPT`].
pub const SHARE: u64 = 36;
/// The shell is done, so a terminal in a window closes.
pub const END: u64 = 37;
/// Sends a notification for when the size changes, instead of the one from before.
pub const WATCH_SIZE: u64 = 38;

/// Marks the callers that a terminal is shared with. Init's badges are smaller.
const SHARED: u64 = 1 << 32;

/// Bits of the notification that [`Terminal`] uses. The others are for the program.
const INPUT: u64 = 1 << 0;
pub const INTERRUPTED: u64 = 1 << 1;
pub const FIRST_FREE_BIT: u64 = 1 << 2;

/// How long an escape waits for the rest of a longer code, in milliseconds.
const ESCAPE_TIME: u64 = 50;

/// A program's side.
pub struct Terminal {
    endpoint: Endpoint,
    events: Notification,
    /// What woke it up and is for the program.
    other: u64,
    interrupted: bool,
    decoder: Decoder,
    /// Input that was not looked at yet.
    input: [u8; text::SHORT],
    next: usize,
    end: usize,
}

impl Terminal {
    /// `events` must have all rights and no badge.
    pub fn new(endpoint: Endpoint, events: Notification) -> Result<Self, Error> {
        let terminal = Self::quiet(endpoint, events);
        terminal.listen()?;
        Ok(terminal)
    }

    /// The same, but nothing tells it about input before [`Self::listen`].
    pub fn quiet(endpoint: Endpoint, events: Notification) -> Self {
        Self {
            endpoint,
            events,
            other: 0,
            interrupted: false,
            decoder: Decoder::default(),
            input: [0; text::SHORT],
            next: 0,
            end: 0,
        }
    }

    /// Call this again after another program used the terminal.
    pub fn listen(&self) -> Result<(), Error> {
        self.send_notification(LISTEN, INPUT)
    }

    /// Asks for this bit of the notification whenever the size changes. As for
    /// [`Self::listen`], call it again after another program used the terminal.
    pub fn watch_size(&self, bit: u64) -> Result<(), Error> {
        self.send_notification(WATCH_SIZE, bit)
    }

    /// Whether [`Self::take_interrupt`] gets control and C, instead of being a key.
    pub fn catch_interrupts(&self, on: bool) -> Result<(), Error> {
        if on {
            self.send_notification(INTERRUPT, INTERRUPTED)
        } else {
            self.call(INTERRUPT, Extra::default()).map(|_| ())
        }
    }

    fn send_notification(&self, label: u64, bit: u64) -> Result<(), Error> {
        let theirs = copy(self.events.0, rights::SEND | rights::GRANT, bit)?;
        let extra = Extra {
            send: Some((theirs, rights::SEND)),
            accept: false,
        };
        let result = self.call(label, extra).map(|_| ());
        delete(theirs)?;
        result
    }

    /// An endpoint for another program, with the grant right.
    pub fn share(&self) -> Result<u64, Error> {
        let extra = Extra {
            send: None,
            accept: true,
        };
        self.call(SHARE, extra)?
            .capability
            .ok_or(Error::BadArgument)
    }

    pub fn end(&self) -> Result<(), Error> {
        self.call(END, Extra::default()).map(|_| ())
    }

    fn call(&self, label: u64, extra: Extra) -> Result<Received, Error> {
        let message = Message {
            label,
            ..Message::default()
        };
        let reply = self.endpoint.call_with(message, extra)?;
        match reply.message.label as u32 as u64 {
            OK => Ok(reply),
            _ => Err(Error::BadArgument),
        }
    }

    pub fn print(&self, text: &str) -> Result<(), Error> {
        self.write(text.as_bytes())
    }

    pub fn write(&self, text: &[u8]) -> Result<(), Error> {
        text::write_all(self.endpoint, text)
    }

    /// Columns and rows, both at least 1.
    pub fn size(&self) -> Result<(usize, usize), Error> {
        let [columns, rows, ..] = self.call(SIZE, Extra::default())?.message.words;
        Ok((columns.max(1) as usize, rows.max(1) as usize))
    }

    /// Takes some of the input as it is, without waiting. Returns how many bytes that
    /// are. Don't use this together with the functions that return keys.
    pub fn read_bytes(&self) -> Result<([u8; text::SHORT], usize), Error> {
        let reply = self.call(READ, Extra::default())?.message;
        let words = reply.words.map(u64::to_le_bytes);
        let mut bytes = [0; text::SHORT];
        bytes.copy_from_slice(words.as_flattened());
        let count = (reply.label >> 32) as usize;
        Ok((bytes, count.min(text::SHORT)))
    }

    /// Waits for the next key.
    pub fn read(&mut self) -> Result<Key, Error> {
        loop {
            if let Some(key) = self.read_with(None)? {
                return Ok(key);
            }
        }
    }

    /// Waits for the next key until the clock reaches a time.
    pub fn read_until(&mut self, end: u64) -> Result<Option<Key>, Error> {
        self.read_with(Some(end))
    }

    fn read_with(&mut self, end: Option<u64>) -> Result<Option<Key>, Error> {
        loop {
            if self.next == self.end {
                (self.input, self.end) = self.read_bytes()?;
                self.next = 0;
            }
            while self.next < self.end {
                self.next += 1;
                if let Some(key) = self.decoder.push(self.input[self.next - 1]) {
                    return Ok(Some(key));
                }
            }
            let now = clock();
            if end.is_some_and(|end| now >= end) {
                return Ok(None);
            }
            let unsure = self.decoder.is_unsure();
            let limit = [end, unsure.then_some(now + ESCAPE_TIME)];
            let limit = limit.into_iter().flatten().min();
            if !self.wait_until(limit)? && unsure {
                return Ok(self.decoder.give_up());
            }
        }
    }

    /// Waits for bits from [`FIRST_FREE_BIT`] on, or for control and C.
    pub fn wait_for_other(&mut self) -> Result<(), Error> {
        while self.other == 0 && !self.interrupted {
            self.wait_until(None)?;
        }
        Ok(())
    }

    pub fn take_other(&mut self) -> u64 {
        core::mem::take(&mut self.other)
    }

    pub fn take_interrupt(&mut self) -> bool {
        core::mem::take(&mut self.interrupted)
    }

    /// Returns whether anything happened before that time.
    fn wait_until(&mut self, end: Option<u64>) -> Result<bool, Error> {
        let bits = match end {
            None => self.events.wait(),
            Some(end) => {
                let left = end.saturating_sub(clock()).clamp(1, u32::MAX.into()) as u32;
                let left = NonZeroU32::new(left).expect("it's at least 1");
                self.events.wait_for(left)
            }
        };
        match bits {
            Ok(bits) => {
                self.interrupted |= bits & INTERRUPTED != 0;
                self.other |= bits & !(INPUT | INTERRUPTED);
                Ok(true)
            }
            Err(Error::TimedOut) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

const ROOM: usize = 512;

/// The side of the terminal. It keeps the input until a program takes it.
pub struct Input {
    bytes: [u8; ROOM],
    length: usize,
    listener: Option<Notification>,
    interrupt: Option<Notification>,
    /// Who wants to know about a new size.
    watcher: Option<Notification>,
}

/// What a terminal does with a request.
pub enum Answer {
    Reply(Message, Extra),
    /// The program wants to know the size.
    Size,
    /// The shell is done.
    End,
    /// It's about something else.
    Other,
}

impl Input {
    pub const fn new() -> Self {
        Self {
            bytes: [0; ROOM],
            length: 0,
            listener: None,
            interrupt: None,
            watcher: None,
        }
    }

    /// Call this when the size changed.
    pub fn resized(&mut self) {
        if let Some(notification) = self.watcher
            && notification.notify().is_err()
        {
            replace(&mut self.watcher, None);
        }
    }

    /// Adds what someone typed, all of it or nothing if there is no room.
    pub fn push(&mut self, typed: &[u8]) {
        if typed == [0x03]
            && let Some(notification) = self.interrupt
        {
            if notification.notify().is_ok() {
                return;
            }
            // Nobody has it any more.
            replace(&mut self.interrupt, None);
        }
        let Some(room) = self.bytes.get_mut(self.length..self.length + typed.len()) else {
            return;
        };
        room.copy_from_slice(typed);
        self.length += typed.len();
        self.tell();
    }

    fn tell(&mut self) {
        if self.length > 0
            && let Some(notification) = self.listener
            && notification.notify().is_err()
        {
            replace(&mut self.listener, None);
        }
    }

    /// Answers what has to do with the input. `own` is the terminal's endpoint, to
    /// share it, with the send and the grant right. This takes the request's
    /// capability, except with [`Answer::Other`].
    pub fn answer(&mut self, request: &Received, own: u64) -> Answer {
        let shell = request.badge & SHARED == 0;
        let refuse = || {
            if let Some(handle) = request.capability {
                let _ = delete(handle);
            }
            Answer::Reply(message(REFUSED, [0; 4]), Extra::default())
        };
        let done = Answer::Reply(message(OK, [0; 4]), Extra::default());
        match (request.message.label, request.capability) {
            (READ, None) => {
                let count = self.length.min(text::SHORT);
                let mut bytes = [0; text::SHORT];
                bytes[..count].copy_from_slice(&self.bytes[..count]);
                self.bytes.copy_within(count..self.length, 0);
                self.length -= count;
                let words = bytes.as_chunks().0;
                let words = core::array::from_fn(|i| u64::from_le_bytes(words[i]));
                Answer::Reply(message(OK | (count as u64) << 32, words), Extra::default())
            }
            (SIZE, None) => Answer::Size,
            (LISTEN, Some(handle)) => {
                replace(&mut self.listener, Some(handle));
                self.tell();
                done
            }
            (WATCH_SIZE, Some(handle)) => {
                replace(&mut self.watcher, Some(handle));
                done
            }
            (INTERRUPT, handle) if shell => {
                replace(&mut self.interrupt, handle);
                done
            }
            (SHARE, None) if shell => {
                let keep = rights::SEND | rights::GRANT;
                match copy(own, keep, SHARED | request.badge) {
                    Ok(handle) => {
                        let extra = Extra {
                            send: Some((handle, keep)),
                            accept: false,
                        };
                        Answer::Reply(message(OK, [0; 4]), extra)
                    }
                    Err(_) => refuse(),
                }
            }
            (END, None) if shell => {
                replace(&mut self.interrupt, None);
                replace(&mut self.listener, None);
                replace(&mut self.watcher, None);
                Answer::End
            }
            (READ..=WATCH_SIZE, _) => refuse(),
            _ => Answer::Other,
        }
    }
}

impl Default for Input {
    fn default() -> Self {
        Self::new()
    }
}

pub fn message(label: u64, words: [u64; 4]) -> Message {
    Message { label, words }
}

fn replace(place: &mut Option<Notification>, new: Option<u64>) {
    if let Some(old) = core::mem::replace(place, new.map(Notification)) {
        // If its owner is gone, so is this.
        let _ = delete(old.0);
    }
}

/// Answers a request with a capability that is only for the caller.
pub fn reply_and_forget(message: Message, extra: Extra) -> Result<(), Error> {
    let result = crate::reply_with(message, extra);
    if let Some((handle, _)) = extra.send {
        delete(handle)?;
    }
    match result {
        // The caller ended.
        Err(Error::NoCaller) => Ok(()),
        result => result,
    }
}
