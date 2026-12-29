//! Shows who uses the computer, adds and removes users, and changes a password. As `logout` it
//! ends everything that the user runs, and the login screen shows. The service for accounts does
//! all of that, and decides who may. This program only asks.

#![no_std]
#![no_main]

use core::ffi::{c_int, c_void};
use minux_libc::text::{self, Text};
use rt::{
    Endpoint,
    accounts::{ADD, Accounts, Action, Answer, MAX_NAME, MAX_PASSWORD, Name, REMOVE, flags},
    line,
    permissions::{self, Confirmer},
    shell::{ACCOUNTS, CONFIRM},
    start::{self, capability},
};
use zeroize::Zeroize;

rt::entry!(main);

const HELP: &str = "user: shows all users
user add NAME: adds one, with an empty home
  --manages    who may add and remove users, too
  --with-home  who gets the home with that name that is there already
user remove NAME: removes one, but not their files
  --with-home  removes their files, too
user password: changes your own password
logout: ends all your programs
";

unsafe extern "C" {
    fn read(file: c_int, to: *mut c_void, length: usize) -> isize;
    fn tcgetattr(file: c_int, modes: *mut Modes) -> c_int;
    fn tcsetattr(file: c_int, when: c_int, modes: *const Modes) -> c_int;
}

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((results, problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    // It has nothing to do if nobody reads that.
    let complain = |text: &str| {
        let _ = problems.print(text.as_bytes());
    };
    let mut words = start::page().arguments().map(|word| word.to_str().ok());
    let command = words.next().flatten().unwrap_or_default();
    let command = command.rsplit('/').next().unwrap_or_default();
    // Nothing takes more than this. A word that isn't text is no option and no name.
    let words: [_; 5] = core::array::from_fn(|_| words.next().map(Option::unwrap_or_default));
    let Ok(accounts) = capability(ACCOUNTS) else {
        complain(line!("{command}: this system has no accounts\n").as_str());
        return 1;
    };
    let accounts = Accounts(Endpoint(accounts));
    let result = match (command, words) {
        ("logout", [None, ..]) => explain(accounts.log_out()),
        ("logout", _) => Err("it takes no arguments"),
        (_, [None, ..]) => show(accounts, results),
        (_, [Some("password"), None, ..]) => change_password(accounts, problems),
        (_, [Some(what @ ("add" | "remove")), rest @ ..]) => match Change::new(what, rest) {
            Some(change) => change.make(accounts, problems),
            None => {
                complain(HELP);
                return 1;
            }
        },
        _ => {
            complain(HELP);
            return 1;
        }
    };
    match result {
        Ok(()) => 0,
        Err(problem) => {
            complain(line!("{command}: {problem}\n").as_str());
            1
        }
    }
}

type Outcome = Result<(), &'static str>;

fn show(accounts: Accounts, results: Text) -> Outcome {
    let mut any = false;
    for listed in accounts.list() {
        any = true;
        let has = |flag| listed.flags & flag != 0;
        let here = if has(flags::IS_HERE) { "*" } else { " " };
        let password = match has(flags::HAS_PASSWORD) {
            true => "has a password",
            false => "has no password",
        };
        let manages = if has(flags::MANAGES) {
            ", manages users"
        } else {
            ""
        };
        let name = listed.user.name;
        let line = line!("{here} {:MAX_NAME$} {password}{manages}\n", name.as_str());
        let _ = results.print(line.as_str().as_bytes());
    }
    if any {
        Ok(())
    } else {
        Err("nobody can read the list of users")
    }
}

/// What to add or remove.
struct Change<'a> {
    adds: bool,
    name: &'a str,
    flags: u64,
}

impl<'a> Change<'a> {
    /// The words can be in any order.
    fn new(what: &str, words: [Option<&'a str>; 4]) -> Option<Self> {
        let adds = what == "add";
        let mut name = None;
        let mut flags = 0;
        for word in words.into_iter().flatten() {
            match word {
                "--manages" if adds => flags |= flags::MANAGES,
                "--with-home" => flags |= flags::WITH_HOME,
                _ if word.starts_with('-') || name.is_some() => return None,
                _ => name = Some(word),
            }
        }
        let name = name?;
        Some(Self { adds, name, flags })
    }

    fn make(self, accounts: Accounts, problems: Text) -> Outcome {
        // A longer name would only be cut off on its way.
        if !Name::is_fine(self.name) {
            return explain(Ok(Answer::BadName));
        }
        let name = Name::new(self.name);
        if !self.adds {
            return self.with_yes(name, || accounts.remove(name, self.flags));
        }
        if accounts.list().any(|listed| listed.user.name == name) {
            return explain(Ok(Answer::Exists));
        }
        let password = new_password(problems)?;
        self.with_yes(name, || accounts.add(name, password.bytes(), self.flags))
    }

    /// Tries it. If the service wants to hear from the user first, this lets the system ask
    /// them, and tries again.
    fn with_yes(&self, name: Name, change: impl Fn() -> Result<Answer, abi::Error>) -> Outcome {
        let answer = change();
        if answer != Ok(Answer::NotConfirmed) {
            return explain(answer);
        }
        let what = if self.adds { ADD } else { REMOVE };
        let flags = self.flags;
        match confirm(Action { name, what, flags }) {
            Some(permissions::Answer::Allowed) => explain(change()),
            Some(_) => Err("you didn't allow that, so nothing changed"),
            None => explain(answer),
        }
    }
}

/// Nothing if this program can't get the user asked.
fn confirm(action: Action) -> Option<permissions::Answer> {
    let prompt = Confirmer(Endpoint(capability(CONFIRM).ok()?));
    prompt.ask(action).ok()
}

fn change_password(accounts: Accounts, problems: Text) -> Outcome {
    let mut all = accounts.list();
    let me = all.find(|listed| listed.flags & flags::IS_HERE != 0);
    let me = me.ok_or("nobody is logged in")?;
    let old = match me.flags & flags::HAS_PASSWORD {
        0 => Password::EMPTY,
        _ => Password::ask("Password now: ", problems)?,
    };
    let new = new_password(problems)?;
    explain(accounts.set_password(old.bytes(), new.bytes()))
}

fn new_password(problems: Text) -> Result<Password, &'static str> {
    let new = Password::ask("New password (empty for none): ", problems)?;
    let again = Password::ask("The same again: ", problems)?;
    match new.bytes() == again.bytes() {
        true => Ok(new),
        false => Err("these are two different passwords, so nothing changed"),
    }
}

struct Password {
    bytes: [u8; MAX_PASSWORD],
    length: usize,
}

impl Password {
    const EMPTY: Self = Self {
        bytes: [0; MAX_PASSWORD],
        length: 0,
    };

    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// Reads a line that doesn't show.
    fn ask(question: &str, problems: Text) -> Result<Self, &'static str> {
        let _ = problems.print(question.as_bytes());
        let hidden = Hidden::new();
        let password = Self::read();
        drop(hidden);
        let _ = problems.print(b"\n");
        password
    }

    fn read() -> Result<Self, &'static str> {
        let mut password = Self::EMPTY;
        loop {
            let mut byte = 0u8;
            // SAFETY: there is room for one byte.
            match unsafe { read(0, (&raw mut byte).cast(), 1) } {
                1 if byte == b'\n' => return Ok(password),
                1 => {}
                _ => return Err("there was no password, so nothing changed"),
            }
            let place = password.bytes.get_mut(password.length);
            *place.ok_or("this password is too long")? = byte;
            password.length += 1;
        }
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

/// `struct termios`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Modes {
    flags: [u32; 4],
    others: [u32; 11],
}

/// While this is there, the terminal doesn't show what someone types.
struct Hidden(Option<Modes>);

impl Hidden {
    fn new() -> Self {
        /// In the last of the flags.
        const ECHO: u32 = 0o10;
        let mut modes = Modes {
            flags: [0; 4],
            others: [0; 11],
        };
        // SAFETY: there is room for them.
        if unsafe { tcgetattr(0, &raw mut modes) } != 0 {
            // Another program or a file says the password.
            return Self(None);
        }
        let before = modes;
        modes.flags[3] &= !ECHO;
        // SAFETY: these are modes.
        unsafe { tcsetattr(0, 0, &raw const modes) };
        Self(Some(before))
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        if let Some(before) = &self.0 {
            // SAFETY: these are modes.
            unsafe { tcsetattr(0, 0, before) };
        }
    }
}

fn explain(answer: Result<Answer, abi::Error>) -> Outcome {
    Err(match answer {
        Ok(Answer::Done) => return Ok(()),
        Ok(Answer::WrongPassword) => "wrong password",
        Ok(Answer::NotAllowed) => "only someone who manages users may do that",
        Ok(Answer::Unknown) => "there is no such user",
        Ok(Answer::Exists) => "there is a user with this name already",
        Ok(Answer::HomeExists) => {
            "there is a home with this name already. To hand it to this user, add --with-home"
        }
        Ok(Answer::BadName) => {
            "a name has up to 16 of a to z, 0 to 9, - and _, and starts with a letter"
        }
        Ok(Answer::TooLong) => "this password is too long",
        Ok(Answer::TooMany) => "there are too many users",
        Ok(Answer::IsHere) => "you can't remove yourself",
        Ok(Answer::NotSaved) => "the disk doesn't take that, so nothing changed",
        Ok(Answer::NotConfirmed) => "nothing here can ask you whether you want that",
        Ok(Answer::TooOften) => "too many wrong passwords. Try it again later",
        Ok(Answer::HomeStays) => "the user is gone, but some of their files are still there",
        Err(_) => "the service for accounts doesn't answer",
    })
}
