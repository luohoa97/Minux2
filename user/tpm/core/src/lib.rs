//! Keeps secrets in a TPM 2.0, the chip that a computer has for that. Only the commands for this
//! are here. Whoever has the chip sends them, see [`Chip`].
//!
//! Each secret is in the TPM's own memory, which it calls an NV index, together with the answer
//! that someone needs to read it. The chip counts wrong answers, for all secrets together, and
//! goes on counting after a restart. After [`TRIES`] of them it takes none any more, not even the
//! right one, and then allows one more every [`FORGIVES_EVERY`] seconds that it's on.
//!
//! The first secret sets that up, in a chip that nobody has set up before. The password that
//! could change it, or start the count again, is random, and nobody keeps it. So not even this
//! program can. Someone who sits at the computer can still clear the whole chip in the firmware's
//! settings, but then the secrets are gone too.
//!
//! The commands are from the TCG's "TPM 2.0 Library", parts 2 and 3.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;
mod wire;

pub use wire::{Command, MAX};
use wire::{Reader, code, error, handle};
use zeroize::Zeroizing;

pub const SECRET: usize = 32;
pub type Secret = Zeroizing<[u8; SECRET]>;

/// So many wrong answers are fine. This and the time are what Windows chose too.
pub const TRIES: u32 = 32;
/// After so many seconds, the chip forgets one of them.
pub const FORGIVES_EVERY: u32 = 600;
/// How long someone has to wait who tries the password that nobody has, in seconds.
const LOCKOUT_WAIT: u32 = 24 * 60 * 60;

/// Where secrets go: a part of the numbers that the specification leaves to the owner of the
/// computer. The rest of the number is random.
const PLACES: u32 = 0x01a0_0000;
const RANDOM_PART: u32 = 0xf_ffff;

/// Only someone with its answer can read a secret. What this leaves out matters too: neither the
/// owner nor the firmware can read it, and wrong answers count.
///
/// The owner writes it, which works while the chip is locked. With the answer it wouldn't, and one
/// user's wrong passwords would stop all others from getting a home. It gives nothing away: the
/// owner can destroy a secret anyway, and one that someone replaced opens nothing.
const ATTRIBUTES: u32 = 1 << 1 | 1 << 18;
const SHA256: u16 = 0x000b;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    WrongAnswer,
    /// There were too many wrong ones, and it takes none for a while.
    LockedOut,
    /// There is no secret in this place.
    Missing,
    /// The chip has no more room.
    Full,
    /// There are no random numbers.
    NotRandom,
    /// The chip said no with this number.
    Refused(u32),
    /// The chip doesn't answer, or what it says makes no sense.
    Broken,
}

/// The way to the chip.
pub trait Chip {
    /// Sends a command and puts the answer in its place. Returns how long that is.
    fn run(&mut self, command: &[u8], answer: &mut [u8; MAX]) -> Result<usize, Problem>;
    /// Waits a moment, because the chip is busy.
    fn wait(&mut self);
}

/// Fills something with random numbers.
pub type Random<'a> = &'a mut dyn FnMut(&mut [u8]) -> Result<(), Problem>;

/// An answer of the chip. It can have a secret in it.
struct Answer {
    bytes: Zeroizing<[u8; MAX]>,
    length: usize,
}

impl Answer {
    /// What comes after the head.
    fn reader(&self) -> Reader<'_> {
        Reader(&self.bytes[wire::HEAD..self.length])
    }
}

/// How often to ask again if the chip is busy.
const BUSY_TRIES: usize = 500;

fn run(chip: &mut impl Chip, command: Command) -> Result<Answer, Problem> {
    let command = command.finish();
    let mut answer = Answer {
        bytes: Zeroizing::new([0; MAX]),
        length: 0,
    };
    for _ in 0..BUSY_TRIES {
        answer.length = chip.run(command.bytes(), &mut answer.bytes)?;
        let length = answer.length;
        let mut head = Reader(answer.bytes.get(..length).ok_or(Problem::Broken)?);
        let (_, size, result) = (head.u16()?, head.u32()?, head.u32()?);
        if size as usize != length {
            return Err(Problem::Broken);
        }
        return match error::plain(result) {
            0 => Ok(answer),
            error::RETRY | error::YIELDED | error::TESTING | error::NV_RATE => {
                chip.wait();
                continue;
            }
            error::AUTH_FAIL | error::BAD_AUTH => Err(Problem::WrongAnswer),
            error::LOCKOUT => Err(Problem::LockedOut),
            error::HANDLE | error::NV_UNINITIALIZED => Err(Problem::Missing),
            error::NV_SPACE => Err(Problem::Full),
            _ => Err(Problem::Refused(result)),
        };
    }
    Err(Problem::Broken)
}

/// Wakes the chip up, once after each start of the computer. The firmware may have done that.
pub fn start(chip: &mut impl Chip) -> Result<(), Problem> {
    match run(chip, Command::new(code::STARTUP).u16(0)) {
        Ok(_) | Err(Problem::Refused(error::INITIALIZE)) => Ok(()),
        Err(problem) => Err(problem),
    }
}

/// Has the chip write down what it only remembers. It does that before the computer turns off,
/// and otherwise takes it for an attack: someone could pull the plug to hide wrong answers, so
/// each time counts as one. Nobody knows when that happens here, so this comes after everything
/// else, and the chip goes on as before.
fn settle(chip: &mut impl Chip) {
    // It only costs one try if this fails.
    let _ = run(chip, Command::new(code::SHUTDOWN).u16(0));
}

/// Asks for a number that the chip knows about itself.
fn property(chip: &mut impl Chip, which: u32) -> Result<u32, Problem> {
    const PROPERTIES: u32 = 6;
    let question = Command::new(code::GET_CAPABILITY);
    let answer = run(chip, question.u32(PROPERTIES).u32(which).u32(1))?;
    let mut reader = answer.reader();
    let (_, what, count) = (reader.u8()?, reader.u32()?, reader.u32()?);
    let (property, value) = (reader.u32()?, reader.u32()?);
    if (what, count, property) != (PROPERTIES, 1, which) {
        return Err(Problem::Broken);
    }
    Ok(value)
}

/// How many wrong answers the chip has counted, and with how many it takes none any more.
pub fn wrong_answers(chip: &mut impl Chip) -> Result<(u32, u32), Problem> {
    const COUNTED: u32 = 0x20e;
    const MOST: u32 = 0x20f;
    Ok((property(chip, COUNTED)?, property(chip, MOST)?))
}

/// Sets up how the chip counts, if nobody did yet.
fn set_up(chip: &mut impl Chip, random: Random) -> Result<(), Problem> {
    const PERMANENT: u32 = 0x200;
    const HAS_LOCKOUT_PASSWORD: u32 = 1 << 2;
    if property(chip, PERMANENT)? & HAS_LOCKOUT_PASSWORD != 0 {
        return Ok(());
    }
    let rules = Command::new(code::DICTIONARY_ATTACK_PARAMETERS);
    let rules = rules.u32(handle::LOCKOUT).password(&[]);
    run(chip, rules.u32(TRIES).u32(FORGIVES_EVERY).u32(LOCKOUT_WAIT))?;
    let mut nobody_knows = Secret::new([0; SECRET]);
    random(&mut nobody_knows[..])?;
    let change = Command::new(code::HIERARCHY_CHANGE_AUTH);
    let change = change.u32(handle::LOCKOUT).password(&[]);
    run(chip, change.sized(&nobody_knows[..])).map(|_| ())
}

/// Keeps a secret, and returns where.
pub fn keep(
    chip: &mut impl Chip,
    answer: &Secret,
    secret: &Secret,
    random: Random,
) -> Result<u32, Problem> {
    let result = keep_one(chip, answer, secret, random);
    settle(chip);
    result
}

fn keep_one(
    chip: &mut impl Chip,
    answer: &Secret,
    secret: &Secret,
    random: Random,
) -> Result<u32, Problem> {
    set_up(chip, random)?;
    // Others may be taken, but not that many.
    for _ in 0..16 {
        let mut number = [0; 4];
        random(&mut number)?;
        let place = PLACES | u32::from_le_bytes(number) & RANDOM_PART;
        match define(chip, place, answer) {
            Err(Problem::Refused(error::NV_DEFINED)) => continue,
            result => result?,
        }
        let write = Command::new(code::NV_WRITE).u32(handle::OWNER).u32(place);
        let write = write.password(&[]).sized(&secret[..]).u16(0);
        if let Err(problem) = run(chip, write) {
            let _ = remove(chip, place);
            return Err(problem);
        }
        return Ok(place);
    }
    Err(Problem::Full)
}

fn define(chip: &mut impl Chip, place: u32, answer: &Secret) -> Result<(), Problem> {
    let define = Command::new(code::NV_DEFINE_SPACE).u32(handle::OWNER);
    let define = define.password(&[]).sized(&answer[..]);
    // The size of the description, and in there no policy.
    let define = define.u16(14).u32(place).u16(SHA256).u32(ATTRIBUTES).u16(0);
    run(chip, define.u16(SECRET as u16)).map(|_| ())
}

fn remove(chip: &mut impl Chip, place: u32) -> Result<(), Problem> {
    let remove = Command::new(code::NV_UNDEFINE_SPACE);
    let remove = remove.u32(handle::OWNER).u32(place).password(&[]);
    run(chip, remove).map(|_| ())
}

fn is_ours(place: u32) -> bool {
    place & !RANDOM_PART == PLACES
}

/// Returns a secret to who has the right answer.
pub fn get(chip: &mut impl Chip, place: u32, answer: &Secret) -> Result<Secret, Problem> {
    if !is_ours(place) {
        return Err(Problem::Missing);
    }
    let read = Command::new(code::NV_READ).u32(place).u32(place);
    let read = read.password(&answer[..]).u16(SECRET as u16).u16(0);
    let result = run(chip, read);
    settle(chip);
    let result = result?;
    let mut reader = result.reader();
    // How long what follows is, without the part about passwords.
    reader.u32()?;
    let found = reader.sized()?;
    let mut secret = Secret::new([0; SECRET]);
    if found.len() != SECRET {
        return Err(Problem::Broken);
    }
    secret.copy_from_slice(found);
    Ok(secret)
}

/// Destroys a secret for good.
pub fn forget(chip: &mut impl Chip, place: u32) -> Result<(), Problem> {
    if !is_ours(place) {
        return Err(Problem::Missing);
    }
    let result = remove(chip, place);
    settle(chip);
    result
}
