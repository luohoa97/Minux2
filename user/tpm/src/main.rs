//! The driver for a TPM 2.0. It keeps secrets for the service for accounts, and nobody else has
//! a capability for it. That one can't send commands of its own, only what [`rt::tpm`] has.
//! Which commands the chip then gets is in `core/`.
//!
//! A computer without a TPM has this service too. It says that there is none.

#![no_std]
#![no_main]

mod chip;

use abi::Error;
use chip::Registers;
use core::{
    alloc::{GlobalAlloc, Layout},
    ptr,
};
use rt::{
    Log, Message, random, reply,
    service::{self, CALLS, EXTRAS},
    tpm::{ANSWER, Answer, FORGET, GET, IS_THERE, KEEP, SECRET, WRONG, bytes, words},
};
use tpm_core::{Problem, Secret};
use zeroize::Zeroize;

rt::entry!(main);

/// Nothing here allocates. But Cargo builds this together with programs that do, and `zeroize`
/// then asks for an allocator.
struct NoMemory;

// SAFETY: it never hands out anything.
unsafe impl GlobalAlloc for NoMemory {
    unsafe fn alloc(&self, _: Layout) -> *mut u8 {
        ptr::null_mut()
    }

    unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
}

#[global_allocator]
static ALLOCATOR: NoMemory = NoMemory;

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const REGISTERS: u64 = EXTRAS + 1;
const SPACE: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;

fn main(_: usize) -> u64 {
    let Err(error) = run();
    2 + error as u64
}

fn run() -> Result<core::convert::Infallible, Error> {
    let mut chip = Registers::find(REGISTERS, SPACE, MEMORY)?;
    if let Some(found) = &mut chip {
        match tpm_core::start(found) {
            Ok(()) => {
                let _ = LOG.line(format_args!("tpm: there is a TPM 2.0"));
            }
            // It stays there, so nobody takes this for a computer without one.
            Err(problem) => {
                let _ = LOG.line(format_args!("tpm: the TPM doesn't start: {problem:?}"));
            }
        }
    }
    service::ready()?;
    let mut service = Service {
        chip,
        answer: Secret::default(),
        secret: Secret::default(),
    };
    loop {
        let mut request = CALLS.recv()?;
        let (answer, mut words) = service.answer(&request.message);
        request.message.words.zeroize();
        // The caller may be gone.
        let _ = reply(Message {
            label: answer as u64,
            words,
        });
        words.zeroize();
        rt::wipe_stack();
    }
}

struct Service {
    chip: Option<Registers>,
    /// What the caller sent, until the next request that uses it.
    answer: Secret,
    secret: Secret,
}

impl Service {
    fn answer(&mut self, message: &Message) -> (Answer, [u64; 4]) {
        const NOTHING: [u64; 4] = [0; 4];
        match message.label {
            ANSWER => {
                bytes(&message.words, &mut self.answer);
                return (Answer::Done, NOTHING);
            }
            SECRET => {
                bytes(&message.words, &mut self.secret);
                return (Answer::Done, NOTHING);
            }
            _ => {}
        }
        let place = message.words[0] as u32;
        let result = match (&mut self.chip, message.label) {
            (None, _) => return (Answer::NoTpm, NOTHING),
            (Some(_), IS_THERE) => Ok(NOTHING),
            (Some(chip), WRONG) => tpm_core::wrong_answers(chip)
                .map(|(counted, most)| [counted.into(), most.into(), 0, 0]),
            (Some(chip), KEEP) => {
                let mut random = |to: &mut [u8]| random::fill(to).map_err(|_| Problem::NotRandom);
                tpm_core::keep(chip, &self.answer, &self.secret, &mut random)
                    .map(|place| [place.into(), 0, 0, 0])
            }
            (Some(chip), GET) => {
                tpm_core::get(chip, place, &self.answer).map(|secret| words(&secret))
            }
            (Some(chip), FORGET) => tpm_core::forget(chip, place).map(|()| NOTHING),
            _ => return (Answer::Failed, NOTHING),
        };
        self.answer.zeroize();
        self.secret.zeroize();
        let problem = match result {
            Ok(words) => return (Answer::Done, words),
            Err(problem) => problem,
        };
        let answer = match problem {
            Problem::WrongAnswer => return (Answer::Wrong, NOTHING),
            Problem::LockedOut => Answer::LockedOut,
            Problem::Missing => Answer::Missing,
            _ => Answer::Failed,
        };
        let _ = LOG.line(format_args!("tpm: {problem:?}"));
        (answer, NOTHING)
    }
}
