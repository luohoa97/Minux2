//! How programs and terminals talk. A program writes text with [`crate::text`],
//! with the escape codes that [`vt`] knows, and reads what someone types as bytes.
//! Whether there is a window, a whole screen or a serial port behind it makes no
//! difference.
//!
//! The shell has the terminal, and shares it with the programs that it starts.
//! Those can write, and the shell says which of them may read. Nobody else gets what someone
//! types, whatever they ask for. Only the shell gets told about control and C, but the program
//! in front can have it as input instead, because editors have a use for that key.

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
/// from before. Comes at once if there is some already. Before the program may read,
/// nothing comes.
pub const LISTEN: u64 = 34;
/// Sends a notification for control and C, which is then no input any more.
/// Without a notification, it is again.
///
/// Another program can only say whether it's input while that program's group may read:
/// without a notification it is, and with one, which isn't used, the shell gets told.
pub const INTERRUPT: u64 = 35;
/// Returns an endpoint for a program that may only do the things above. The first word is a number for its group, which isn't zero.
pub const SHARE: u64 = 36;
/// The shell is done, so a terminal in a window closes.
pub const END: u64 = 37;
/// Sends a notification for when the size changes, instead of the one from before.
pub const WATCH_SIZE: u64 = 38;
/// Only this group of programs can read from now on, until the shell reads or listens
/// again.
pub const PASS: u64 = 39;

/// The badges of programs that a terminal is shared with have their group from this bit on.
/// Init's badges are smaller.
const GROUP_SHIFT: u32 = 32;
/// The shell's own group, which nobody else gets.
const SHELL: u32 = 0;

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
            self.call(INTERRUPT, 0, Extra::default()).map(|_| ())
        }
    }

    fn send_notification(&self, label: u64, bit: u64) -> Result<(), Error> {
        let theirs = copy(self.events.0, rights::SEND | rights::GRANT, bit)?;
        let extra = Extra {
            send: Some((theirs, rights::SEND)),
            accept: false,
        };
        let result = self.call(label, 0, extra).map(|_| ());
        delete(theirs)?;
        result
    }

    /// An endpoint for another program, with the grant right. It can read once
    /// [`Self::pass_to`] names its group, which can't be zero.
    pub fn share(&self, group: u32) -> Result<u64, Error> {
        let extra = Extra {
            send: None,
            accept: true,
        };
        self.call(SHARE, group, extra)?
            .capability
            .ok_or(Error::BadArgument)
    }

    /// Lets these programs read, and no others, until this one reads or listens again.
    pub fn pass_to(&self, group: u32) -> Result<(), Error> {
        self.call(PASS, group, Extra::default()).map(|_| ())
    }

    pub fn end(&self) -> Result<(), Error> {
        self.call(END, 0, Extra::default()).map(|_| ())
    }

    fn call(&self, label: u64, group: u32, extra: Extra) -> Result<Received, Error> {
        let message = Message {
            label,
            words: [group.into(), 0, 0, 0],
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
        let [columns, rows, ..] = self.call(SIZE, 0, Extra::default())?.message.words;
        Ok((columns.max(1) as usize, rows.max(1) as usize))
    }

    /// Takes some of the input as it is, without waiting. Returns how many bytes that
    /// are. Don't use this together with the functions that return keys.
    pub fn read_bytes(&self) -> Result<([u8; text::SHORT], usize), Error> {
        let reply = self.call(READ, 0, Extra::default())?.message;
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
/// How many groups of programs can wait for input.
const LISTENERS: usize = 8;
/// How many can have control and C as input.
const RAW: usize = 8;

/// The side of the terminal. It keeps the input until a program takes it.
pub struct Input {
    bytes: [u8; ROOM],
    length: usize,
    /// The group that gets the input.
    reader: u32,
    /// Whom to tell about input, by their groups.
    listeners: [Option<(u32, Notification)>; LISTENERS],
    interrupt: Option<Notification>,
    /// The groups for which control and C is input, with the newest at the end. Their numbers
    /// don't come again, so those that ended do no harm. The rest is [`SHELL`].
    raw: [u32; RAW],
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
            reader: SHELL,
            listeners: [None; LISTENERS],
            interrupt: None,
            raw: [SHELL; RAW],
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

    /// How many more bytes fit.
    pub fn room(&self) -> usize {
        ROOM - self.length
    }

    /// The group that gets the input, or none if that's the shell.
    pub fn reader(&self) -> Option<u32> {
        (self.reader != SHELL).then_some(self.reader)
    }

    /// Adds what someone typed, all of it or nothing if there is no room.
    pub fn push(&mut self, typed: &[u8]) {
        let is_raw = self.reader != SHELL && self.raw.contains(&self.reader);
        if typed == [0x03]
            && !is_raw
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

    /// Says whether control and C is input for a group that isn't the shell's.
    fn set_raw(&mut self, group: u32, is_raw: bool) {
        for old in self.raw.iter_mut().filter(|old| **old == group) {
            *old = SHELL;
        }
        if is_raw {
            // A free place, or else the oldest one.
            let free = self.raw.iter().position(|old| *old == SHELL);
            self.raw[free.unwrap_or(0)..].rotate_left(1);
            self.raw[RAW - 1] = group;
        }
    }

    fn tell(&mut self) {
        if self.length > 0 {
            let reader = self.reader;
            self.wake(|group| group == reader);
        }
    }

    /// Forgets those that are gone.
    fn wake(&mut self, is_meant: impl Fn(u32) -> bool) {
        for place in &mut self.listeners {
            if let Some((group, notification)) = *place
                && is_meant(group)
                && notification.notify().is_err()
            {
                let _ = delete(notification.0);
                *place = None;
            }
        }
    }

    fn listen(&mut self, group: u32, handle: u64) -> bool {
        let is_own = |place: &Option<(u32, Notification)>| place.is_some_and(|(g, _)| g == group);
        let mut place = self.listeners.iter().position(is_own);
        for is_full in [false, true] {
            if is_full && place.is_none() {
                // Waking one for nothing does no harm.
                self.wake(|_| true);
            }
            place = place.or_else(|| self.listeners.iter().position(Option::is_none));
        }
        let Some(place) = place else {
            return false;
        };
        if let Some((_, old)) = self.listeners[place].replace((group, Notification(handle))) {
            let _ = delete(old.0);
        }
        self.tell();
        true
    }

    /// Tells nobody about anything any more. Call this when the terminal goes away before the
    /// program does.
    pub fn forget_all(&mut self) {
        replace(&mut self.interrupt, None);
        for (_, listener) in self.listeners.iter_mut().filter_map(Option::take) {
            let _ = delete(listener.0);
        }
        replace(&mut self.watcher, None);
    }

    /// Answers what has to do with the input. `own` is the terminal's endpoint, to
    /// share it, with the send and the grant right. This takes the request's
    /// capability, except with [`Answer::Other`].
    pub fn answer(&mut self, request: &Received, own: u64) -> Answer {
        let group = (request.badge >> GROUP_SHIFT) as u32;
        let shell = group == SHELL;
        if shell && matches!(request.message.label, READ | LISTEN) {
            self.reader = SHELL;
        }
        let word = u32::try_from(request.message.words[0]).unwrap_or(SHELL);
        let refuse = || {
            if let Some(handle) = request.capability {
                let _ = delete(handle);
            }
            Answer::Reply(message(REFUSED, [0; 4]), Extra::default())
        };
        let done = Answer::Reply(message(OK, [0; 4]), Extra::default());
        match (request.message.label, request.capability) {
            (READ, None) => {
                let count = match group == self.reader {
                    true => self.length.min(text::SHORT),
                    false => 0,
                };
                let mut bytes = [0; text::SHORT];
                bytes[..count].copy_from_slice(&self.bytes[..count]);
                self.bytes.copy_within(count..self.length, 0);
                self.length -= count;
                let words = bytes.as_chunks().0;
                let words = core::array::from_fn(|i| u64::from_le_bytes(words[i]));
                Answer::Reply(message(OK | (count as u64) << 32, words), Extra::default())
            }
            (SIZE, None) => Answer::Size,
            (LISTEN, Some(handle)) => match self.listen(group, handle) {
                true => done,
                false => refuse(),
            },
            (PASS, None) if shell && word != SHELL => {
                self.reader = word;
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
            (INTERRUPT, handle) => {
                self.set_raw(group, handle.is_none());
                if let Some(handle) = handle {
                    let _ = delete(handle);
                }
                done
            }
            (SHARE, None) if shell && word != SHELL => {
                let keep = rights::SEND | rights::GRANT;
                match copy(own, keep, u64::from(word) << GROUP_SHIFT | request.badge) {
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
                self.forget_all();
                Answer::End
            }
            (READ..=PASS, _) => refuse(),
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
