//! What a downloaded program can ask the user for, and only when it needs that. See
//! [`rt::permissions`].
//!
//! Whoever starts it hands the service everything that it may ask for, see [`Offer`]. The
//! program itself gets a capability for each, which is only the way to ask. Its name says
//! what it's for, see [`START`].
//!
//! Then [`file`], [`network`] and [`gpu`] ask the first time that the program reaches for one. Until
//! the user answers, whatever it called waits. A no is an error like any other that the
//! function can have, and holds until the program ends.

use crate::{
    Local,
    descriptors::{self, is_terminal},
    files::{self, Failure, Name},
    lock::pause,
};
use alloc::{format, string::String, vec::Vec};
use rt::{
    Endpoint,
    files::{HOMES, is_private},
    object::delete,
    permissions::{Answer, Asker, LOOK_EVERY, Offer, TO_ASK, connect},
    shell::PERMISSIONS,
    sleep,
    start::{self, capability},
};

/// The names of the capabilities start with this. After it come the number, the name that the
/// user knows the program by, and the path, [`NETWORK`] or [`GPU`], with `:` in between.
const START: &str = "want:";
/// Paths start with `/`, so they can't be one of these.
pub const NETWORK: &str = "network";
pub const GPU: &str = "gpu";

// For whoever starts the program.

/// Hands the service what the program may ask for, and returns the way to do that. The text
/// is the one for [`Offer::make`]. `region` goes away with the program.
pub fn offer(text: &str, handles: &[u64], region: impl rt::object::Source) -> Option<u64> {
    let service = capability(PERMISSIONS).ok()?;
    let connection = connect(Endpoint(service), TO_ASK, region).ok()?;
    if Offer(Endpoint(connection)).make(text, handles).is_err() {
        let _ = delete(connection);
        return None;
    }
    Some(connection)
}

/// What the capability for this is called: a path, [`NETWORK`] or [`GPU`].
pub fn name_for(number: usize, label: &str, what: &str) -> String {
    format!("{START}{number}:{label}:{what}")
}

// For the program.

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Nobody asked yet.
    Open,
    /// Another thread asks.
    Asked,
    /// It's there, and nothing asks again.
    Granted,
    Refused,
}

enum What {
    Network,
    Gpu,
    Path(Name),
}

struct Wanted {
    number: u64,
    asker: Asker,
    label: &'static str,
    what: What,
    state: State,
}

static ALL: Local<Option<Vec<Wanted>>> = Local::new(None);

fn read(name: &'static str, handle: u64) -> Option<Wanted> {
    let mut parts = name.strip_prefix(START)?.splitn(3, ':');
    let (number, label, what) = (parts.next()?, parts.next()?, parts.next()?);
    let what = match what {
        NETWORK => What::Network,
        GPU => What::Gpu,
        path => What::Path(Name::new(path.as_bytes()).ok()?),
    };
    Some(Wanted {
        number: number.parse().ok()?,
        asker: Asker(Endpoint(handle)),
        label,
        what,
        state: State::Open,
    })
}

/// Runs `f` with everything that this program can ask for.
fn with<R>(f: impl FnOnce(&mut [Wanted]) -> R) -> R {
    ALL.with(|all| {
        let all = all.get_or_insert_with(|| {
            let capabilities = start::page().capabilities();
            capabilities
                .filter_map(|(name, handle)| read(name, handle))
                .collect()
        });
        f(all)
    })
}

/// If the user can let the program have what is at this path, asks them. Returns whether it's
/// there now. That it doesn't have it otherwise is up to the caller.
pub fn file(name: &Name) -> Result<bool, Failure> {
    // The user is asked for as little as possible.
    let found = with(|all| {
        let fits = all.iter().enumerate().filter_map(|(i, wanted)| {
            let What::Path(path) = &wanted.what else {
                return None;
            };
            let rest = match path.get() == name.get() {
                true => &[][..],
                false => name.inside(path)?,
            };
            // Asking would be for nothing, see `rt::files::WITHOUT_PRIVATE`.
            let first = rest.split(|byte| *byte == b'/').next().unwrap_or(rest);
            let homes = HOMES.trim_start_matches('/').as_bytes();
            let is_home = path.parent().get() == homes;
            (!is_home || !is_private(first)).then_some((path.get().len(), i, *path))
        });
        let best = fits.max_by_key(|(length, i, _)| (*length, *i));
        best.map(|(_, i, path)| (i, path))
    });
    let Some((i, path)) = found else {
        return Ok(false);
    };
    let Some(grant) = ask(i)? else {
        // Another thread got it, or it was there and is gone.
        return Ok(true);
    };
    let result = files::mount_at(path, grant);
    let _ = delete(grant.0);
    result.map(|()| true)
}

/// If the user can let the program use the network, asks them.
pub fn network() -> Result<Option<Endpoint>, Failure> {
    let found = with(|all| all.iter().position(|w| matches!(w.what, What::Network)));
    found.map_or(Ok(None), ask)
}

/// The same for the graphics card.
pub fn gpu() -> Result<Option<Endpoint>, Failure> {
    place_of_gpu().map_or(Ok(None), ask)
}

/// Whether the program can ask for the graphics card, or has done so.
pub fn has_gpu() -> bool {
    place_of_gpu().is_some()
}

fn place_of_gpu() -> Option<usize> {
    with(|all| all.iter().position(|w| matches!(w.what, What::Gpu)))
}

/// Waits for the user. Returns nothing if the program got it before.
fn ask(i: usize) -> Result<Option<Endpoint>, Failure> {
    loop {
        let (state, asker, number) = with(|all| {
            let wanted = &mut all[i];
            let state = wanted.state;
            if state == State::Open {
                wanted.state = State::Asked;
            }
            (state, wanted.asker, wanted.number)
        });
        match state {
            State::Granted => return Ok(None),
            State::Refused => return Err(Failure::NotAllowed),
            State::Asked => {
                let _paused = pause();
                sleep(LOOK_EVERY);
            }
            State::Open => {
                let answer = {
                    let _paused = pause();
                    wait(asker, number)
                };
                let is_granted = answer.is_ok();
                let label = with(|all| {
                    all[i].state = match is_granted {
                        true => State::Granted,
                        false => State::Refused,
                    };
                    all[i].label
                });
                return match answer {
                    Ok(grant) => Ok(Some(Endpoint(grant))),
                    Err(answer) => {
                        say_why(label, answer);
                        Err(Failure::NotAllowed)
                    }
                };
            }
        }
    }
}

fn wait(asker: Asker, number: u64) -> Result<u64, Answer> {
    // Without the service, nobody can say yes.
    asker.ask(number).map_err(|_| Answer::None)?;
    loop {
        match asker.answer(number) {
            Ok(Some(answer)) => return answer,
            Ok(None) => sleep(LOOK_EVERY),
            Err(_) => return Err(Answer::None),
        }
    }
}

/// Where the program says what goes wrong, people should also hear how to change that. But
/// they know what they just did.
fn say_why(label: &str, answer: Answer) {
    if answer != (Answer::Denied { is_old: true }) {
        return;
    }
    if let Ok(problems) = descriptors::get(2)
        && is_terminal(&problems)
    {
        let text = format!(
            "{label}: you said no to this before. To be asked again: permissions forget {label}\n"
        );
        let _ = descriptors::write_to(&problems, text.as_bytes());
    }
}
