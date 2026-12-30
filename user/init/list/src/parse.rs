use crate::{
    Extra, INSIDE, Keep, MAX_OPENERS, MAX_SERVICES, MAX_USES, Service, Use, When, check,
    client_badge, in_home, prompt_badge,
};
use abi::{rights, urgency};
use core::{fmt, ops::Range};

/// As in the list that programs can read.
pub const MAX_NAME: usize = 24;

/// What's wrong with a file, and in which line, counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub what: &'static str,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.what)
    }
}

/// A list with a fixed amount of room.
struct Pool<T, const N: usize> {
    items: [T; N],
    length: usize,
}

impl<T: Copy, const N: usize> Pool<T, N> {
    const fn new(empty: T) -> Self {
        Self {
            items: [empty; N],
            length: 0,
        }
    }

    fn push(&mut self, item: T) -> Result<(), &'static str> {
        let place = self.items.get_mut(self.length);
        *place.ok_or("the list is too long")? = item;
        self.length += 1;
        Ok(())
    }
}

const EMPTY: Service = Service {
    name: "",
    file: &[],
    loaded: None,
    argument: 0,
    frames: 0,
    urgency: urgency::NORMAL,
    uses: &[],
    shares: false,
    environment: &[],
    extras: &[],
    keep: Keep::Once,
    takes_users_along: false,
    when: When::Always,
    forgets: false,
};

/// Where a list goes, since init has no heap.
pub struct Storage<'a> {
    services: [Service<'a>; MAX_SERVICES],
    uses: Pool<Use<'a>, MAX_USES>,
    environment: Pool<(&'a str, &'a str), 160>,
    extras: Pool<Extra<'a>, 400>,
    /// The place of each opener among the extras, and which of the names are for that.
    openers: Pool<(usize, usize, usize), MAX_OPENERS>,
    names: Pool<&'a str, 90>,
}

impl Storage<'_> {
    pub const fn new() -> Self {
        Self {
            services: [EMPTY; MAX_SERVICES],
            uses: Pool::new(Use {
                role: "",
                provider: "",
            }),
            environment: Pool::new(("", "")),
            extras: Pool::new(Extra::Log),
            openers: Pool::new((0, 0, 0)),
            names: Pool::new(""),
        }
    }
}

impl Default for Storage<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// A service while its lines are read.
#[derive(Clone)]
struct Draft<'a> {
    line: usize,
    name: &'a str,
    program: Option<&'a str>,
    argument: Option<Argument<'a>>,
    allowed: [Option<(&'a str, u8)>; MAX_ALLOWED],
    prompts: Option<&'a str>,
    frames: Option<u64>,
    urgency: Option<u64>,
    keep: Option<Keep>,
    shares: bool,
    takes_users_along: bool,
    when: Option<When>,
    forgets: bool,
    uses: Range<usize>,
    environment: Range<usize>,
    extras: Range<usize>,
}

/// How many services can have a byte of an argument.
const MAX_ALLOWED: usize = 4;

#[derive(Clone, Copy)]
enum Argument<'a> {
    Number(u64),
    /// The first goes in the lower half, and the others share the upper one.
    Callers(&'a str, [Option<&'a str>; 2]),
}

/// Reads a whole list. It's complete and [`check`]ed, or there is none at all.
pub fn parse<'a>(
    text: &'a str,
    storage: &'a mut Storage<'a>,
) -> Result<&'a [Service<'a>], Problem> {
    let mut drafts: [Option<Draft>; MAX_SERVICES] = [const { None }; MAX_SERVICES];
    let mut count = 0;
    for (i, line) in text.lines().enumerate() {
        let at = |what| Problem { line: i + 1, what };
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("service ") {
            if name.is_empty() || name.contains(char::is_whitespace) || name.len() > MAX_NAME {
                return Err(at("a name has 1 to 24 letters, and no spaces"));
            }
            let place = drafts.get_mut(count).ok_or(at("too many services"))?;
            let here = |length| length..length;
            *place = Some(Draft {
                line: i + 1,
                name,
                program: None,
                argument: None,
                allowed: [None; MAX_ALLOWED],
                prompts: None,
                frames: None,
                urgency: None,
                keep: None,
                shares: false,
                takes_users_along: false,
                when: None,
                forgets: false,
                uses: here(storage.uses.length),
                environment: here(storage.environment.length),
                extras: here(storage.extras.length),
            });
            count += 1;
            continue;
        }
        let current = count.checked_sub(1).and_then(|i| drafts[i].as_mut());
        let draft = current.ok_or(at("this must come after a service"))?;
        read_line(line, draft, storage).map_err(at)?;
    }

    let Storage {
        services,
        uses,
        environment,
        extras,
        openers,
        names,
    } = storage;
    let names: &'a [&'a str] = &names.items;
    for &(place, start, end) in &openers.items[..openers.length] {
        extras.items[place] = Extra::Opener(&names[start..end]);
    }
    let uses: &'a [Use] = &uses.items;
    let environment: &'a [(&str, &str)] = &environment.items;
    let extras: &'a [Extra] = &extras.items;
    for (draft, service) in drafts.iter().flatten().zip(services.iter_mut()) {
        let at = |what| Problem {
            line: draft.line,
            what,
        };
        let badge = |name| {
            let place = drafts.iter().flatten().position(|d| d.name == name);
            let place = place.ok_or(at("the caller in its argument doesn't exist"))?;
            Ok(client_badge(place))
        };
        let mut allowed = 0;
        for (i, &(name, rights)) in draft.allowed.iter().flatten().enumerate() {
            let badge = badge(name)?;
            if badge >= 32 {
                return Err(at("the caller that it allows more is too far down"));
            }
            allowed |= (badge | u64::from(rights) << 5) << (32 + 8 * i);
        }
        if let Some(name) = draft.prompts {
            allowed |= prompt_badge(badge(name)?);
        }
        *service = Service {
            name: draft.name,
            file: &[],
            loaded: Some(draft.program.ok_or(at("this service has no program"))?),
            argument: allowed
                | match draft.argument {
                    None => 0,
                    Some(Argument::Number(number)) => number,
                    Some(Argument::Callers(first, others)) => {
                        let mut argument = badge(first)?;
                        for (i, other) in others.into_iter().flatten().enumerate() {
                            argument |= badge(other)? << (32 + 16 * i);
                        }
                        argument
                    }
                },
            frames: draft.frames.ok_or(at("this service has no frames"))?,
            urgency: draft.urgency.unwrap_or(urgency::NORMAL),
            uses: &uses[draft.uses.clone()],
            shares: draft.shares,
            environment: &environment[draft.environment.clone()],
            extras: &extras[draft.extras.clone()],
            keep: draft.keep.ok_or(at("this service has no keep"))?,
            takes_users_along: draft.takes_users_along,
            when: draft.when.unwrap_or(When::Always),
            forgets: draft.forgets,
        };
    }
    let services = &services[..count];
    match check(services) {
        Ok(()) => Ok(services),
        Err((i, what)) => Err(Problem {
            line: drafts.get(i).and_then(Option::as_ref).map_or(1, |d| d.line),
            what,
        }),
    }
}

/// A number, as people or as hardware manuals write it.
fn number(text: &str) -> Result<u64, &'static str> {
    let number = match text.strip_prefix("0x") {
        Some(digits) => u32::from_str_radix(digits, 16),
        None => text.parse(),
    };
    number.map(u64::from).map_err(|_| "this isn't a number")
}

fn small<T: TryFrom<u64>>(text: &str) -> Result<T, &'static str> {
    T::try_from(number(text)?).map_err(|_| "this number is too large")
}

fn set<T>(place: &mut Option<T>, value: T) -> Result<(), &'static str> {
    match place.replace(value) {
        None => Ok(()),
        Some(_) => Err("this service already has one of these"),
    }
}

fn read_line<'a>(
    line: &'a str,
    draft: &mut Draft<'a>,
    storage: &mut Storage<'a>,
) -> Result<(), &'static str> {
    const WRONG: &str = "this isn't what comes after that word";
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    // The value of a variable may end with spaces, so nothing else gets to look at it.
    if word == "env" {
        let (name, value) = rest.split_once(' ').ok_or(WRONG)?;
        if name.is_empty() || name.contains('=') {
            return Err("this isn't a name for a variable");
        }
        storage.environment.push((name, value))?;
        draft.environment.end = storage.environment.length;
        return Ok(());
    }
    let mut values = rest.split(' ').filter(|value| !value.is_empty());
    let mut next = || values.next().ok_or(WRONG);
    let extra = match word {
        "program" => return set(&mut draft.program, one(rest)?),
        "frames" => return set(&mut draft.frames, number(one(rest)?)?),
        "argument" => {
            let argument = match next()? {
                "caller" => Argument::Callers(next()?, [next().ok(), next().ok()]),
                text => Argument::Number(number(text)?),
            };
            if next().is_ok() {
                return Err(WRONG);
            }
            return set(&mut draft.argument, argument);
        }
        "prompts" => return set(&mut draft.prompts, one(rest)?),
        "allow" => {
            let (name, rights) = (next()?, small(next()?)?);
            if next().is_ok() || rights > 7 {
                return Err(WRONG);
            }
            let place = draft.allowed.iter_mut().find(|allowed| allowed.is_none());
            *place.ok_or("it can't allow more services something")? = Some((name, rights));
            return Ok(());
        }
        "urgency" => {
            let urgency = match one(rest)? {
                "background" => urgency::BACKGROUND,
                "normal" => urgency::NORMAL,
                "high" => urgency::HIGH,
                "highest" => urgency::HIGHEST,
                _ => return Err(WRONG),
            };
            return set(&mut draft.urgency, urgency);
        }
        "keep" => {
            let keep = match one(rest)? {
                "once" => Keep::Once,
                "running" => Keep::Running,
                "answering" => Keep::Answering,
                "answering-slowly" => Keep::AnsweringSlowly,
                "when-asked" => Keep::WhenAsked,
                _ => return Err(WRONG),
            };
            return set(&mut draft.keep, keep);
        }
        "use" => {
            let (role, provider) = (next()?, next()?);
            if next().is_ok() {
                return Err(WRONG);
            }
            storage.uses.push(Use { role, provider })?;
            draft.uses.end = storage.uses.length;
            return Ok(());
        }
        "user" => {
            none(rest)?;
            return set(&mut draft.when, When::LoggedIn);
        }
        "with-user" => {
            none(rest)?;
            return set(&mut draft.when, When::WithUser);
        }
        "login-screen" => {
            none(rest)?;
            return set(&mut draft.when, When::LoggedOut);
        }
        "forgets" => {
            draft.forgets = true;
            return none(rest);
        }
        "shares" => {
            draft.shares = true;
            return none(rest);
        }
        "takes-users-along" => {
            draft.takes_users_along = true;
            return none(rest);
        }
        "opener" => {
            let start = storage.names.length;
            while let Ok(name) = next() {
                storage.names.push(name)?;
            }
            if start == storage.names.length {
                return Err(WRONG);
            }
            let opener = (storage.extras.length, start, storage.names.length);
            storage.openers.push(opener)?;
            // The names follow once all of them are there.
            Extra::Opener(&[])
        }
        "network" => Extra::Network(if rest.is_empty() {
            return Err(WRONG);
        } else {
            rest
        }),
        "bus" => Extra::Bus(if rest.is_empty() {
            return Err(WRONG);
        } else {
            rest
        }),
        "file" => Extra::File(one(rest)?),
        "calls" => Extra::Calls(one(rest)?),
        "gpu" => Extra::Gpu(one(rest)?),
        "volume" => Extra::Volume(one(rest)?),
        "drives" => Extra::Drives(one(rest)?),
        "directory" => {
            let path = next()?;
            if !path.starts_with('/') && in_home(path).is_none() {
                return Err("a path starts with / or ~");
            }
            Extra::Directory(
                path,
                match next()? {
                    "read" => rights::READ,
                    "write" => rights::READ | rights::WRITE,
                    _ => return Err(WRONG),
                },
            )
        }
        "ports" => {
            let (first, last) = (small(next()?)?, small(next()?)?);
            if first > last {
                return Err("the first port comes first");
            }
            Extra::Ports(first, last)
        }
        "virtio" => Extra::Virtio(small(next()?)?, small(next()?)?),
        "interrupt" => Extra::Interrupt(small(one(rest)?)?),
        "memory" => Extra::Memory(number(one(rest)?)?),
        plain => {
            let extra = match plain {
                "log" => Extra::Log,
                "screen" => Extra::Screen,
                "space" => Extra::OwnSpace,
                "services" => Extra::Services,
                "sound" => Extra::Sound,
                "window" => Extra::Window,
                "picker" => Extra::Picker,
                "ask-for-files" => Extra::AskForFiles,
                "ask-for-others" => Extra::AskForOthers,
                "restart" => Extra::Restart,
                "stop" => Extra::Stop,
                "power" => Extra::Power,
                "accounts" => Extra::Accounts,
                "log-in" => Extra::LogIn,
                "confirm" => Extra::Confirm,
                "approvals" => Extra::Approvals,
                "log-out" => Extra::LogOut,
                "sessions" => Extra::Sessions,
                "home-key" => Extra::HomeKey,
                "virtio-interrupt" => Extra::VirtioInterrupt,
                "tpm" => Extra::Tpm,
                "dma" => Extra::Dma,
                "pool" => Extra::Pool,
                "all-memory" => Extra::AllMemory,
                "endpoint" => Extra::OwnEndpoint,
                _ => return Err("this word doesn't exist"),
            };
            none(rest)?;
            extra
        }
    };
    if matches!(word, "directory" | "ports" | "virtio") && next().is_ok() {
        return Err(WRONG);
    }
    storage.extras.push(extra)?;
    draft.extras.end = storage.extras.length;
    Ok(())
}

/// Exactly one value.
fn one(rest: &str) -> Result<&str, &'static str> {
    match rest.trim_end() {
        "" => Err("a value is missing"),
        value if value.contains(' ') => Err("there is more than one value"),
        value => Ok(value),
    }
}

fn none(rest: &str) -> Result<(), &'static str> {
    match rest.trim_end() {
        "" => Ok(()),
        _ => Err("no value comes after this word"),
    }
}

impl Service<'_> {
    /// Whether an image has its program, if this says what it has beside those that are part of
    /// init.
    pub fn has_program(&self, has: impl Fn(&str) -> bool) -> bool {
        self.loaded
            .is_none_or(|name| INSIDE.contains(&name) || has(name))
    }
}
