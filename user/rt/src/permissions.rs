//! How a program that didn't come with the system gets more than it starts with. It asks when
//! it needs that, the user says yes or no, and the service `permissions` remembers it.
//!
//! Whoever starts the program decides what it can ask for at all. It makes a connection, hands
//! the service exactly what the program would get, see [`Offer`], and closes the connection
//! for good with [`SEAL`]. From then on it can only ask, so the program gets it, see [`Asker`].
//! After a yes, the service hands over what it was given for that. So it never has more
//! than what the shell offered, and only until the program ends.
//!
//! The question itself is on the screen of another program, `ask-permission`. That one only
//! draws what it's told and says what the user chose, see [`Screen`]. It has nothing that it
//! could give anyone.
//!
//! Only those that init lets call the services can use [`CONNECT`] and [`Screen`]. A
//! downloaded program can't, so it can neither ask in another name nor answer.
//!
//! The programs of the system have another use for this: before a dangerous
//! [`Action`](crate::accounts::Action), the user has to say that they want it, see
//! [`Confirmer`]. That yes doesn't come from here. The program that draws the question gets it
//! from the service for accounts, which also is the one that insists on it.
//!
//! The user may take minutes, so [`ASK`] only sends the question, and [`ANSWER`] says how it
//! went.

use crate::{
    Endpoint, Extra, Message, Received,
    accounts::Action,
    object::{Source, delete, make},
    picker::{SHORT, bytes, words},
    sleep,
};
use abi::{Error, kind, rights};
use core::num::NonZeroU32;

/// The service's name in init's list.
pub const SERVICE: &str = "permissions";

/// Marks the badges of connections. Those that init hands out are small numbers.
pub const CONNECTION: u64 = 1 << 63;

/// Only without [`CONNECTION`]. Takes a notification that goes away with whoever asks, and
/// returns a connection. The first word says what that is for.
pub const CONNECT: u64 = 1;
/// The others are for connections. This adds to the text. The bytes are in the words, see
/// [`label_for`].
pub const TEXT: u64 = 2;
/// Asks the user for the thing with the number in the first word. On a [`Screen`], this shows
/// the text, and the words are the [`Action`] that it's about, or zeros.
pub const ASK: u64 = 3;
/// Returns [`WAITING`] until there is an answer for the number in the first word. With
/// [`ALLOWED`] comes what the program wanted.
pub const ANSWER: u64 = 4;
/// Returns a part of the list of answers from the byte in the first word on, with a label
/// like for [`TEXT`]. With 0, the list gets made again.
pub const LIST: u64 = 5;
/// Forgets the answers for programs with the name in the text. Returns how many. With 1 in the
/// first word, the text is the id of one program instead.
pub const FORGET: u64 = 6;
/// Takes what the program gets after a yes, for the number in the first word.
pub const GIVE: u64 = 7;
/// Takes the text as it is, and from then on only [`ASK`] and [`ANSWER`].
pub const SEAL: u64 = 8;
/// Only on a [`Screen`]: nobody needs the answer any more.
pub const CANCEL: u64 = 9;
/// Asks the user whether they want the [`Action`] in the words. [`ANSWER`] says how it went.
pub const CONFIRM: u64 = 10;

/// What a connection is for.
pub const TO_ASK: u64 = 0;
pub const TO_MANAGE: u64 = 1;
pub const TO_CONFIRM: u64 = 2;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
pub const WAITING: u64 = 2;
pub const ALLOWED: u64 = 3;
/// With 1 in the first word if the user said so earlier.
pub const DENIED: u64 = 4;
/// The user closed the question, or nothing can show it.
pub const NO_ANSWER: u64 = 5;

/// How long a text can be.
pub const MAX_TEXT: usize = 2048;

/// A label for so many bytes that belong to this place of a text. Whoever sends the same
/// again, because the answer took too long, changes nothing.
pub fn label_for(label: u64, length: usize, place: usize) -> u64 {
    label | (length as u64) << 32 | (place as u64) << 40
}

/// The label, how many bytes there are, and their place.
pub fn split_label(label: u64) -> (u64, usize, usize) {
    let length = (label >> 32) as usize & 0xff;
    (label & 0xffff_ffff, length, (label >> 40) as usize)
}

/// How long each call waits before it looks whether to go on, in milliseconds.
const PATIENCE: NonZeroU32 = NonZeroU32::new(1000).unwrap();
/// How often a call tries that. The service can still be loading.
const TRIES: usize = 30;
/// How long to wait before looking for an answer again, in milliseconds.
pub const LOOK_EVERY: u64 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    Denied { is_old: bool },
    None,
}

/// Makes a connection. `region` pays for what tells the service that the program with the
/// connection is gone, so it must go away with that. Delete the result once it's used.
pub fn connect(service: Endpoint, purpose: u64, region: impl Source) -> Result<u64, Error> {
    let notification = make(region, kind::NOTIFICATION)?;
    let request = Message {
        label: CONNECT,
        words: [purpose, 0, 0, 0],
    };
    let mut result = Err(Error::TimedOut);
    for _ in 0..TRIES {
        let extra = Extra {
            send: Some((notification, rights::SEND)),
            accept: true,
        };
        result = service.call_with_for(request, extra, PATIENCE);
        if !matches!(result, Err(Error::TimedOut)) {
            break;
        }
    }
    delete(notification)?;
    let reply = result?;
    match reply.message.label {
        OK => reply.capability.ok_or(Error::Disconnected),
        _ => Err(Error::Disconnected),
    }
}

/// Also goes on if the service is busy, for example with drawing.
fn call_with(
    service: Endpoint,
    label: u64,
    words: [u64; 4],
    send: Option<(u64, u8)>,
) -> Result<Received, Error> {
    for _ in 0..TRIES {
        let extra = Extra { send, accept: true };
        match service.call_with_for(Message { label, words }, extra, PATIENCE) {
            Err(Error::TimedOut) => {}
            result => return result,
        }
    }
    Err(Error::TimedOut)
}

fn call(service: Endpoint, label: u64, words: [u64; 4]) -> Result<Message, Error> {
    call_with(service, label, words, None).map(|reply| reply.message)
}

/// Turns anything but [`OK`] into an error.
fn demand(service: Endpoint, label: u64, words: [u64; 4]) -> Result<(), Error> {
    match call(service, label, words)?.label {
        OK => Ok(()),
        _ => Err(Error::BadArgument),
    }
}

fn send_text(service: Endpoint, text: &str) -> Result<(), Error> {
    for (i, part) in text.as_bytes().chunks(SHORT).enumerate() {
        demand(service, label_for(TEXT, part.len(), i * SHORT), words(part))?;
    }
    Ok(())
}

/// A connection [to ask](TO_ASK), as whoever starts a program has it.
pub struct Offer(pub Endpoint);

impl Offer {
    /// The text has a line `id` with a hash of the program, a line `name`, a line `path`,
    /// and then one for each [`Want`](crate::start::Want), with the numbers from 0 on. The
    /// handles are what the program gets for each. They need the right to be handed on.
    ///
    /// After that, the program can have the connection.
    pub fn make(&self, text: &str, handles: &[u64]) -> Result<(), Error> {
        send_text(self.0, text)?;
        for (number, handle) in handles.iter().enumerate() {
            let send = Some((*handle, rights::SEND | rights::GRANT));
            let reply = call_with(self.0, GIVE, [number as u64, 0, 0, 0], send)?;
            if reply.message.label != OK {
                return Err(Error::BadArgument);
            }
        }
        demand(self.0, SEAL, [0; 4])
    }
}

/// The same connection, as the program has it.
#[derive(Clone, Copy)]
pub struct Asker(pub Endpoint);

impl Asker {
    pub fn ask(&self, number: u64) -> Result<(), Error> {
        demand(self.0, ASK, [number, 0, 0, 0])
    }

    /// Returns nothing if the user still thinks. Ask again after [`LOOK_EVERY`].
    pub fn answer(&self, number: u64) -> Result<Option<Result<u64, Answer>>, Error> {
        let reply = call_with(self.0, ANSWER, [number, 0, 0, 0], None)?;
        Ok(Some(match reply.message.label {
            WAITING => return Ok(None),
            ALLOWED => Ok(reply.capability.ok_or(Error::Disconnected)?),
            DENIED => Err(Answer::Denied {
                is_old: reply.message.words[0] == 1,
            }),
            _ => Err(Answer::None),
        }))
    }
}

/// The program that draws the question, for the service. It shows one at a time.
pub struct Screen(pub Endpoint);

impl Screen {
    /// The text has a line each for the title, the program, and a warning that can be empty.
    /// The others say what the program wants.
    pub fn show(&self, text: &str, action: Option<Action>) -> Result<(), Error> {
        send_text(self.0, text)?;
        demand(self.0, ASK, action.map_or([0; 4], Action::words))
    }

    /// Returns nothing if the user still thinks, or if the program is busy.
    pub fn answer(&self) -> Result<Option<Answer>, Error> {
        let request = Message {
            label: ANSWER,
            ..Message::default()
        };
        Ok(Some(match self.0.call_for(request, PATIENCE) {
            Err(Error::TimedOut) => return Ok(None),
            Err(error) => return Err(error),
            Ok(reply) => match reply.label {
                WAITING => return Ok(None),
                ALLOWED => Answer::Allowed,
                DENIED => Answer::Denied { is_old: false },
                _ => Answer::None,
            },
        }))
    }

    pub fn cancel(&self) -> Result<(), Error> {
        demand(self.0, CANCEL, [0; 4])
    }
}

/// A connection [to confirm](TO_CONFIRM) one action.
pub struct Confirmer(pub Endpoint);

impl Confirmer {
    /// Waits until the user answered.
    pub fn ask(&self, action: Action) -> Result<Answer, Error> {
        demand(self.0, CONFIRM, action.words())?;
        loop {
            match call(self.0, ANSWER, [0; 4])?.label {
                WAITING => sleep(LOOK_EVERY),
                ALLOWED => return Ok(Answer::Allowed),
                DENIED => return Ok(Answer::Denied { is_old: false }),
                _ => return Ok(Answer::None),
            }
        }
    }
}

/// A connection [to manage](TO_MANAGE) the answers.
pub struct Manager(pub Endpoint);

impl Manager {
    /// Calls `f` with parts of a text. It has a line for each answer: the program, whether
    /// it may, its path when it asked, and what it asked for, with tabs in between.
    pub fn list(&self, mut f: impl FnMut(&[u8])) -> Result<(), Error> {
        let mut done = 0;
        loop {
            let reply = call(self.0, LIST, [done, 0, 0, 0])?;
            let (label, length, _) = split_label(reply.label);
            if label != OK || length > SHORT {
                return Err(Error::Disconnected);
            }
            if length == 0 {
                return Ok(());
            }
            f(&bytes(reply.words)[..length]);
            done += length as u64;
        }
    }

    /// The programs with this name ask again when they start next. Returns how many
    /// there were.
    pub fn forget(&self, name: &str) -> Result<u64, Error> {
        self.forget_all(name, 0)
    }

    /// The same for the one program with this id, whatever others are called.
    pub fn forget_program(&self, id: &str) -> Result<u64, Error> {
        self.forget_all(id, 1)
    }

    fn forget_all(&self, text: &str, is_id: u64) -> Result<u64, Error> {
        send_text(self.0, text)?;
        let reply = call(self.0, FORGET, [is_id, 0, 0, 0])?;
        match reply.label {
            OK => Ok(reply.words[0]),
            _ => Err(Error::Disconnected),
        }
    }
}
