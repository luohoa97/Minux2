//! What the bus decides: which names exist for whom, and where messages go. The service around
//! this moves the bytes.
//!
//! Programs speak normal D-Bus, but there is no bus that everyone is on. Each connection comes
//! with a list of names, from the program's file of needs. It may own some, talk to others, and
//! only hear what some announce.
//! Any other name doesn't exist for it: it can't find, call or hear it. Whoever a program
//! contacts may also answer and call back, because that is what the program came for.
//!
//! Nobody can listen to messages that aren't for them. Rules for that are ignored.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod desktop;
mod login;
mod rules;
#[cfg(test)]
mod tests;
pub mod value;
pub mod wire;

use alloc::{
    collections::VecDeque,
    format,
    string::{String, ToString},
    vec::Vec,
};
use login::Login;
use rules::Rule;
use wire::{Invalid, Kind, MAX_MESSAGE, Message, NO_REPLY, Value, is_well_known, length};

/// The bus itself.
pub const BUS: &str = "org.freedesktop.DBus";

/// What `GetConnectionCredentials` calls the number by which the file picker knows a program.
pub const PICKER: &str = "org.minux.Picker";

/// How many bytes can wait for a program that doesn't read them.
const MOST_WAITING: usize = 2 * MAX_MESSAGE;
const MOST_RULES: usize = 512;
const MOST_NAMES: usize = 64;
/// How many calls of a program can wait for an answer.
const MOST_CALLS: usize = 1024;

/// Which names a program may own, which it may talk to, and which it only hears. At the end of one, `.*` stands for
/// all names that start like this. `*` alone is for tools that show or call anything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    everything: bool,
    own: Vec<String>,
    talk: Vec<String>,
    hear: Vec<String>,
}

fn covers(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix(".*") {
        Some(start) => name
            .strip_prefix(start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
        None => pattern == name || pattern == "*",
    }
}

impl Policy {
    /// For init, which hands out the first connections.
    pub fn everything() -> Self {
        Self {
            everything: true,
            ..Self::default()
        }
    }

    /// Reads lines such as `own org.example.Clock` and `talk org.example.*`. Fails if there
    /// is any other. They can also be in one line, with commas.
    pub fn parse(text: &str) -> Option<Self> {
        let mut policy = Self::default();
        for line in text.lines().flat_map(|line| line.split(',')) {
            let (what, name) = line.trim().split_once(' ')?;
            let start = name.strip_suffix(".*").unwrap_or(name);
            if name != "*" && (!is_well_known(start) || covers(name, BUS)) {
                return None;
            }
            match what {
                "own" => policy.own.push(name.into()),
                "talk" => policy.talk.push(name.into()),
                "hear" => policy.hear.push(name.into()),
                _ => return None,
            }
        }
        Some(policy)
    }

    /// Whether this allows every name. Only programs that start others have that.
    pub fn is_unlimited(&self) -> bool {
        self.everything || self.own.iter().any(|name| name == "*")
    }

    fn may_own(&self, name: &str) -> bool {
        self.everything || self.own.iter().any(|pattern| covers(pattern, name))
    }

    fn may_talk(&self, name: &str) -> bool {
        self.may_own(name) || self.talk.iter().any(|pattern| covers(pattern, name))
    }

    /// Whether signals from this name reach it, although it may not call it.
    fn may_hear(&self, name: &str) -> bool {
        self.may_talk(name) || self.hear.iter().any(|pattern| covers(pattern, name))
    }

    /// Whether this allows nothing that the other one doesn't. So programs can hand on only
    /// what they have.
    pub fn is_within(&self, other: &Self) -> bool {
        if self.everything || other.everything {
            return other.everything;
        }
        let is_in = |all: &[&Vec<String>], pattern: &str| {
            let name = pattern.strip_suffix(".*");
            let mut all = all.iter().flat_map(|all| all.iter());
            all.any(|one| match name {
                // Only a pattern can cover another.
                Some(start) => *one == "*" || one.ends_with(".*") && covers(one, start),
                None => covers(one, pattern),
            })
        };
        self.own.iter().all(|name| is_in(&[&other.own], name))
            && self
                .talk
                .iter()
                .all(|name| is_in(&[&other.own, &other.talk], name))
            && self
                .hear
                .iter()
                .all(|name| is_in(&[&other.own, &other.talk, &other.hear], name))
    }
}

/// Counts connections, and is never used again.
pub type Number = u64;

struct Program {
    number: Number,
    /// `:1.` and the number, which other programs see.
    unique: String,
    policy: Policy,
    /// The number by which the file picker knows it, if it may ask for files.
    picker: Option<u64>,
    login: Login,
    /// Whether it said hello, which has to come first.
    is_known: bool,
    incoming: Vec<u8>,
    outgoing: VecDeque<u8>,
    rules: Vec<Rule>,
    /// Those that contacted it.
    contacts: Vec<Number>,
}

struct Name {
    name: String,
    /// The first one owns it, and the others wait. The second value says whether it lets
    /// others take it.
    owners: Vec<(Number, bool)>,
}

/// A call that waits for its answer.
struct Call {
    from: Number,
    serial: u32,
    to: Number,
}

/// It doesn't speak D-Bus correctly, and has to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Misbehaved;

impl From<Invalid> for Misbehaved {
    fn from(_: Invalid) -> Self {
        Self
    }
}

#[derive(Default)]
pub struct Bus {
    programs: Vec<Program>,
    names: Vec<Name>,
    calls: Vec<Call>,
    last: Number,
}

fn error(name: &str, why: &str) -> Message {
    let mut message = Message::new(Kind::Error);
    message.error = Some(format!("{BUS}.Error.{name}"));
    message.with_strings(&[why])
}

fn done() -> Message {
    Message::new(Kind::Return)
}

fn signal(member: &str) -> Message {
    let mut message = Message::new(Kind::Signal);
    message.path = Some("/org/freedesktop/DBus".into());
    message.interface = Some(BUS.into());
    message.member = Some(member.into());
    message.sender = Some(BUS.into());
    message
}

impl Bus {
    pub fn new() -> Self {
        Self::default()
    }

    /// `picker` is what [`PICKER`] says about the program. Others can rely on that, so it must
    /// not come from the program itself.
    pub fn connect(&mut self, policy: Policy, picker: Option<u64>) -> Number {
        self.last += 1;
        self.programs.push(Program {
            number: self.last,
            unique: format!(":1.{}", self.last),
            policy,
            picker,
            login: Login::default(),
            is_known: false,
            incoming: Vec::new(),
            outgoing: VecDeque::new(),
            rules: Vec::new(),
            contacts: Vec::new(),
        });
        self.last
    }

    /// Forgets a program. Its names go to those that wait for them.
    pub fn disconnect(&mut self, number: Number) {
        let Some(program) = self.find(number) else {
            return;
        };
        let (unique, is_known) = (program.unique.clone(), program.is_known);
        let names: Vec<_> = self.names.iter().map(|name| name.name.clone()).collect();
        for name in names {
            self.release(number, &name);
        }
        if is_known {
            self.owner_changed(&unique, Some(number), None);
        }
        self.programs.retain(|program| program.number != number);
        for program in &mut self.programs {
            program.contacts.retain(|contact| *contact != number);
        }
        let (gone, calls) = core::mem::take(&mut self.calls)
            .into_iter()
            .filter(|call| call.from != number)
            .partition(|call| call.to == number);
        self.calls = calls;
        let gone: Vec<Call> = gone;
        for call in gone {
            let answer = error("NoReply", "the program ended before it answered");
            self.answer(call.from, call.serial, answer);
        }
    }

    /// How many bytes [`Self::write`] takes now.
    pub fn room(&self, number: Number) -> usize {
        self.find(number).map_or(0, |program| {
            MAX_MESSAGE.saturating_sub(program.incoming.len())
        })
    }

    /// Takes what a program sent. If this fails, disconnect it.
    pub fn write(&mut self, number: Number, bytes: &[u8]) -> Result<(), Misbehaved> {
        let program = self.find_mut(number).ok_or(Misbehaved)?;
        program.incoming.extend_from_slice(bytes);
        let Program {
            login,
            incoming,
            outgoing,
            ..
        } = program;
        if !login.is_done() {
            login.go_on(incoming, outgoing)?;
        }
        if !login.is_done() {
            return Ok(());
        }
        let bytes = core::mem::take(incoming);
        let mut rest = &*bytes;
        while let Some(length) = length(rest)?
            && let Some((message, others)) = rest.split_at_checked(length)
        {
            self.send(number, Message::read(message)?)?;
            rest = others;
        }
        let program = self.find_mut(number).ok_or(Misbehaved)?;
        program.incoming = rest.into();
        Ok(())
    }

    /// Whether [`Self::read`] has something for this program.
    pub fn has_news(&self, number: Number) -> bool {
        self.find(number)
            .is_some_and(|program| !program.outgoing.is_empty())
    }

    /// Fills this with what is for a program, and returns how much there was.
    pub fn read(&mut self, number: Number, to: &mut [u8]) -> usize {
        let Some(program) = self.find_mut(number) else {
            return 0;
        };
        let count = to.len().min(program.outgoing.len());
        for (to, byte) in to.iter_mut().zip(program.outgoing.drain(..count)) {
            *to = byte;
        }
        count
    }

    fn find(&self, number: Number) -> Option<&Program> {
        self.programs.iter().find(|p| p.number == number)
    }

    fn find_mut(&mut self, number: Number) -> Option<&mut Program> {
        self.programs.iter_mut().find(|p| p.number == number)
    }

    /// Who has a name, well-known or unique.
    fn owner(&self, name: &str) -> Option<Number> {
        if name.starts_with(':') {
            let mut known = self.programs.iter().filter(|p| p.is_known);
            return known.find(|p| p.unique == name).map(|p| p.number);
        }
        let name = self.names.iter().find(|n| n.name == name)?;
        name.owners.first().map(|(owner, _)| *owner)
    }

    fn names_of(&self, number: Number) -> impl Iterator<Item = &str> {
        let is_its = move |name: &&Name| name.owners.first().is_some_and(|o| o.0 == number);
        self.names.iter().filter(is_its).map(|name| &*name.name)
    }

    /// Whether messages from one can reach the other.
    fn may_reach(&self, from: Number, to: Number) -> bool {
        let Some(program) = self.find(from) else {
            return false;
        };
        from == to
            || program.contacts.contains(&to)
            || self.names_of(to).any(|name| program.policy.may_talk(name))
    }

    /// Whether the signals of one reach the other.
    fn may_hear(&self, to: Number, from: Number) -> bool {
        self.may_reach(to, from)
            || self.find(to).is_some_and(|program| {
                let mut names = self.names_of(from);
                names.any(|name| program.policy.may_hear(name))
            })
    }

    /// Whether a name exists for a program.
    fn may_see(&self, number: Number, name: &str) -> bool {
        if name == BUS {
            return true;
        }
        match name.starts_with(':') {
            true => self
                .owner(name)
                .is_some_and(|owner| self.may_reach(number, owner)),
            false => self
                .find(number)
                .is_some_and(|program| program.policy.may_talk(name)),
        }
    }

    /// Puts a message in the queue of a program. Returns false if that is full.
    fn deliver(&mut self, to: Number, message: &Message) -> bool {
        let Some(program) = self.find_mut(to) else {
            return false;
        };
        let bytes = message.write();
        let fits = program.outgoing.len() + bytes.len() <= MOST_WAITING;
        if fits {
            program.outgoing.extend(bytes);
        }
        fits
    }

    /// Answers a call for someone else.
    fn answer(&mut self, to: Number, serial: u32, mut answer: Message) {
        answer.reply_to = Some(serial);
        answer.sender = Some(BUS.into());
        answer.destination = self.find(to).map(|program| program.unique.clone());
        self.deliver(to, &answer);
    }

    /// Handles a message from a program.
    fn send(&mut self, from: Number, mut message: Message) -> Result<(), Misbehaved> {
        let program = self.find(from).ok_or(Misbehaved)?;
        let is_for_bus = message.destination.as_deref() == Some(BUS);
        let is_hello = is_for_bus && message.member.as_deref() == Some("Hello");
        if !program.is_known && !(is_hello && message.kind == Kind::Call) {
            return Err(Misbehaved);
        }
        // Whatever it says itself, others see who it really is.
        message.sender = Some(program.unique.clone());
        let wants_answer = message.kind == Kind::Call && message.flags & NO_REPLY == 0;
        let serial = message.serial;
        if is_for_bus {
            if message.kind == Kind::Call {
                let answer = self.call(from, &message);
                if wants_answer {
                    self.answer(from, serial, answer);
                }
            }
            return Ok(());
        }
        let Some(name) = message.destination.clone() else {
            if message.kind == Kind::Signal {
                self.broadcast(from, &message);
            } else if wants_answer {
                let answer = error("ServiceUnknown", "the call says no name");
                self.answer(from, serial, answer);
            }
            return Ok(());
        };
        let to = self.owner(&name);
        if matches!(message.kind, Kind::Return | Kind::Error) {
            // Only if someone waits for it.
            let is_it = |call: &Call| {
                (Some(call.from), Some(call.serial), call.to) == (to, message.reply_to, from)
            };
            if let Some(place) = self.calls.iter().position(is_it) {
                let call = self.calls.swap_remove(place);
                if !self.deliver(call.from, &message) {
                    let answer = error("LimitsExceeded", "the answer had no room");
                    self.answer(call.from, call.serial, answer);
                }
            }
            return Ok(());
        }
        let to = to.filter(|to| self.may_see(from, &name) && self.may_reach(from, *to));
        let refusal = match to {
            None => Some(error(
                "ServiceUnknown",
                &format!("there is no {name}, or this program may not talk to it"),
            )),
            Some(to) => {
                let waiting = self.calls.iter().filter(|call| call.from == from).count();
                if wants_answer && waiting >= MOST_CALLS || !self.deliver(to, &message) {
                    Some(error("LimitsExceeded", "too many messages wait"))
                } else {
                    if wants_answer {
                        self.calls.push(Call { from, serial, to });
                    }
                    self.meet(from, to);
                    None
                }
            }
        };
        if let Some(refusal) = refusal
            && wants_answer
        {
            self.answer(from, serial, refusal);
        }
        Ok(())
    }

    /// From now on, this one can answer and call back.
    fn meet(&mut self, from: Number, to: Number) {
        if let Some(program) = self.find_mut(to)
            && !program.contacts.contains(&from)
        {
            program.contacts.push(from);
        }
    }

    /// Sends a signal to all who may hear it and want to.
    fn broadcast(&mut self, from: Number, signal: &Message) {
        for to in self.numbers() {
            let wants = self.find(to).is_some_and(|program| {
                let is_from = |name: &str| self.owner(name) == Some(from);
                program.rules.iter().any(|rule| rule.fits(signal, is_from))
            });
            if wants && self.may_hear(to, from) {
                // If there is no room, it misses the signal.
                self.deliver(to, signal);
            }
        }
    }

    fn numbers(&self) -> Vec<Number> {
        self.programs.iter().map(|program| program.number).collect()
    }

    /// Tells those who can see a name that it has another owner.
    fn owner_changed(&mut self, name: &str, old: Option<Number>, new: Option<Number>) {
        let unique = |number: Option<Number>| {
            let program = number.and_then(|number| self.find(number));
            program.map_or(String::new(), |program| program.unique.clone())
        };
        let message = signal("NameOwnerChanged").with_strings(&[name, &unique(old), &unique(new)]);
        for to in self.numbers() {
            let wants = self.find(to).is_some_and(|program| {
                let mut rules = program.rules.iter();
                rules.any(|rule| rule.fits(&message, |name| name == BUS))
            });
            if wants && self.may_see(to, name) {
                self.deliver(to, &message);
            }
        }
        for (number, member) in [(old, "NameLost"), (new, "NameAcquired")] {
            if let Some(number) = number {
                let mut message = signal(member).with_strings(&[name]);
                message.destination = Some(unique_of(number));
                self.deliver(number, &message);
            }
        }
    }

    /// Takes a name away from a program. Returns whether it had it, or waited for it.
    fn release(&mut self, number: Number, name: &str) -> bool {
        let Some(place) = self.names.iter().position(|n| n.name == name) else {
            return false;
        };
        let owners = &mut self.names[place].owners;
        let Some(at) = owners.iter().position(|(owner, _)| *owner == number) else {
            return false;
        };
        owners.remove(at);
        let next = owners.first().map(|(owner, _)| *owner);
        if owners.is_empty() {
            self.names.swap_remove(place);
        }
        if at == 0 {
            self.owner_changed(name, Some(number), next);
        }
        true
    }

    /// Returns what `RequestName` does.
    fn request(&mut self, number: Number, name: &str, flags: u32) -> u32 {
        const MAY_BE_REPLACED: u32 = 1;
        const REPLACE: u32 = 2;
        const DO_NOT_WAIT: u32 = 4;
        const OWNER: u32 = 1;
        const WAITS: u32 = 2;
        const EXISTS: u32 = 3;
        const ALREADY: u32 = 4;
        let this = (number, flags & MAY_BE_REPLACED != 0);
        let Some(place) = self.names.iter().position(|n| n.name == name) else {
            self.names.push(Name {
                name: name.into(),
                owners: Vec::from([this]),
            });
            self.owner_changed(name, None, Some(number));
            return OWNER;
        };
        let owners = &mut self.names[place].owners;
        let (first, gives_way) = owners[0];
        if first == number {
            owners[0] = this;
            return ALREADY;
        }
        owners.retain(|(owner, _)| *owner != number);
        if gives_way && flags & REPLACE != 0 {
            owners.insert(0, this);
            self.owner_changed(name, Some(first), Some(number));
            return OWNER;
        }
        if flags & DO_NOT_WAIT != 0 {
            return EXISTS;
        }
        owners.push(this);
        WAITS
    }

    /// Does what a program asks the bus itself, and returns the answer.
    fn call(&mut self, from: Number, message: &Message) -> Message {
        let member = message.member.as_deref().unwrap_or_default();
        let interface = message.interface.as_deref();
        let argument = message.text(0).map(|(text, _)| text);
        match interface {
            None | Some(BUS) => {}
            Some("org.freedesktop.DBus.Peer") if member == "Ping" => return done(),
            Some("org.freedesktop.DBus.Peer") if member == "GetMachineId" => {
                // There is nothing to recognize this computer by.
                return done().with_strings(&["00000000000000000000000000000001"]);
            }
            Some(_) => return error("UnknownInterface", "the bus doesn't have it"),
        }
        let bad = || error("InvalidArgs", "these arguments make no sense");
        let nobody = |name: &str| {
            let why = format!("nobody has the name {name}, or this program can't see it");
            error("NameHasNoOwner", &why)
        };
        match (member, &*message.signature) {
            ("Hello", "") => {
                let program = self.find_mut(from).expect("it just sent this");
                if program.is_known {
                    return error("Failed", "it said hello already");
                }
                program.is_known = true;
                let unique = program.unique.clone();
                // Nobody knows it yet, so only it hears about this.
                self.owner_changed(&unique, None, Some(from));
                done().with_strings(&[&unique])
            }
            ("RequestName", "su") => {
                let mut reader = message.reader();
                let (Ok(name), Ok(flags)) = (reader.string(), reader.u32()) else {
                    return bad();
                };
                let Some(program) = self.find(from) else {
                    return bad();
                };
                if !is_well_known(name) {
                    return bad();
                }
                if !program.policy.may_own(name) {
                    return error("AccessDenied", "this program may not own the name");
                }
                let is_its = |n: &&Name| n.owners.iter().any(|(owner, _)| *owner == from);
                if self.names.iter().filter(is_its).count() >= MOST_NAMES {
                    return error("LimitsExceeded", "it has too many names");
                }
                done().with_number(self.request(from, name, flags))
            }
            ("ReleaseName", "s") => {
                const RELEASED: u32 = 1;
                const NOBODY: u32 = 2;
                const NOT_OWNER: u32 = 3;
                let name = argument.unwrap_or_default();
                let answer = match self.owner(name).filter(|_| self.may_see(from, name)) {
                    None => NOBODY,
                    Some(_) if self.release(from, name) => RELEASED,
                    Some(_) => NOT_OWNER,
                };
                done().with_number(answer)
            }
            ("GetNameOwner", "s") => match argument.unwrap_or_default() {
                BUS => done().with_strings(&[BUS]),
                name => match self.owner(name).filter(|_| self.may_see(from, name)) {
                    Some(owner) => done().with_strings(&[&unique_of(owner)]),
                    None => nobody(name),
                },
            },
            ("NameHasOwner", "s") => {
                let name = argument.unwrap_or_default();
                let has = name == BUS || self.owner(name).is_some() && self.may_see(from, name);
                done().with_bool(has)
            }
            ("ListNames", "") => {
                let uniques = self.programs.iter().filter(|p| p.is_known);
                let uniques = uniques.map(|program| &*program.unique);
                let all = uniques.chain(self.names.iter().map(|name| &*name.name));
                let mut names = Vec::from([BUS]);
                names.extend(all.filter(|name| self.may_see(from, name)));
                done().with_list(&names)
            }
            // The bus starts nobody. But GTK looks for portals in here, so this has all that a
            // call would reach.
            ("ListActivatableNames", "") => {
                let all = self.names.iter().map(|name| &*name.name);
                let mut names = Vec::from([BUS]);
                names.extend(all.filter(|name| self.may_see(from, name)));
                done().with_list(&names)
            }
            ("GetConnectionCredentials", "s") => {
                let name = argument.unwrap_or_default();
                let owner = self.owner(name).filter(|_| self.may_see(from, name));
                let Some(program) = owner.and_then(|owner| self.find(owner)) else {
                    return nobody(name);
                };
                let picker = program.picker.map(|number| (PICKER, Value::Long(number)));
                done().with_dictionary(picker.as_slice())
            }
            ("StartServiceByName", "su") => {
                const ALREADY_RUNS: u32 = 2;
                let name = argument.unwrap_or_default();
                match name == BUS || self.owner(name).is_some() && self.may_see(from, name) {
                    true => done().with_number(ALREADY_RUNS),
                    false => error("ServiceUnknown", "the bus can't start programs"),
                }
            }
            ("AddMatch", "s") => {
                let Some(rule) = Rule::parse(argument.unwrap_or_default()) else {
                    return error("MatchRuleInvalid", "the bus doesn't understand the rule");
                };
                match self.find_mut(from) {
                    Some(program) if program.rules.len() < MOST_RULES => {
                        program.rules.push(rule);
                        done()
                    }
                    _ => error("LimitsExceeded", "it has too many rules"),
                }
            }
            ("RemoveMatch", "s") => {
                let rule = Rule::parse(argument.unwrap_or_default());
                let rules = self.find_mut(from).map(|program| &mut program.rules);
                let place = rules.and_then(|rules| {
                    let place = rules.iter().position(|one| Some(one) == rule.as_ref())?;
                    Some(rules.remove(place))
                });
                match place {
                    Some(_) => done(),
                    None => error("MatchRuleNotFound", "it has no such rule"),
                }
            }
            ("GetId", "") => done().with_strings(&[login::ID]),
            _ => error(
                "UnknownMethod",
                &format!("the bus has no {member} like this"),
            ),
        }
    }
}

fn unique_of(number: Number) -> String {
    [":1.", &number.to_string()].concat()
}
