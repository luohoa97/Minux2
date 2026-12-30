//! Shows who uses the computer, adds and removes users, and changes a password. As `logout` it
//! ends everything that the user runs, and the login screen shows. The service for accounts does
//! all of that, and decides who may. This program only asks.

#![no_std]
#![no_main]

use commands::{Logout, User, UserAction, run};
use core::ffi::{CStr, c_int, c_void};
use minux_libc::text::{self, Text};
use rt::{
    Endpoint,
    accounts::{
        ADD, Accounts, Action, Answer, Listed, MAX_NAME, MAX_PASSWORD, Name, REMOVE, Recovery,
        flags,
    },
    line,
    permissions::{self, Confirmer},
    shell::{ACCOUNTS, CONFIRM},
    start::{self, capability},
};
use zeroize::Zeroize;

rt::entry!(main);

const ENCRYPTS: &str =
    "The password encrypts the user's files. Without it, nobody can ever read them
again. Minux can't reset it, so write it down somewhere safe.
";

const RECOVERS: &str = "
Write this down too, on paper, and not on this computer. It won't show again:

    ";
const RECOVERS_WHEN: &str = "

It's the recovery key. This computer's TPM has a part of the key for the
files, so the password only works here. If the TPM breaks or forgets it, type
the recovery key in place of the password. It opens the files alone, so keep
it secret.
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
    let mut words = start::page().arguments().map(CStr::to_bytes);
    let command = words.next().unwrap_or_default();
    let command = command.rsplit(|c| *c == b'/').next().unwrap_or_default();
    // Copies, since these stay with whoever prints the help and the errors.
    let (mut out, mut errors) = (results, problems);
    match command {
        b"logout" => run(words, &mut out, &mut errors, |_: Logout| {
            explain(service()?.log_out())
        }),
        _ => run(words, &mut out, &mut errors, |user: User| {
            do_it(user, results, problems)
        }),
    }
}

type Outcome = Result<(), &'static str>;

fn service() -> Result<Accounts, &'static str> {
    let accounts = capability(ACCOUNTS).map_err(|_| "this system has no accounts")?;
    Ok(Accounts(Endpoint(accounts)))
}

fn do_it(user: User, results: Text, problems: Text) -> Outcome {
    let accounts = service()?;
    let given = |flag, is_given| if is_given { flag } else { 0 };
    match user.action {
        None => show(accounts, results),
        Some(UserAction::Password) => change_password(accounts, problems),
        Some(UserAction::Add {
            name,
            manages,
            with_home,
        }) => {
            let manages = given(flags::MANAGES, manages);
            let flags = manages | given(flags::WITH_HOME, with_home);
            add(accounts, checked(name)?, flags, problems)
        }
        Some(UserAction::Remove { name, with_home }) => {
            let flags = given(flags::WITH_HOME, with_home);
            remove(accounts, checked(name)?, flags, problems)
        }
    }
}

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
        let encrypted = if has(flags::ENCRYPTED) {
            ", encrypted home"
        } else {
            ""
        };
        let line = line!(
            "{here} {:MAX_NAME$} {password}{encrypted}{manages}\n",
            name.as_str()
        );
        let _ = results.print(line.as_str().as_bytes());
    }
    if any {
        Ok(())
    } else {
        Err("nobody can read the list of users")
    }
}

/// A longer name would only be cut off on its way.
fn checked(name: &str) -> Result<Name, &'static str> {
    if !Name::is_fine(name) {
        explain(Ok(Answer::BadName))?;
    }
    Ok(Name::new(name))
}

fn add(accounts: Accounts, name: Name, flags: u64, problems: Text) -> Outcome {
    if accounts.list().any(|listed| listed.user.name == name) {
        return explain(Ok(Answer::Exists));
    }
    let _ = problems.print(ENCRYPTS.as_bytes());
    let password = new_password(problems)?;
    let what = ADD;
    with_yes(accounts, Action { name, what, flags }, problems, || {
        let (answer, recovery) = accounts.add(name, password.bytes(), flags)?;
        show_recovery(recovery, problems);
        Ok(answer)
    })
}

fn show_recovery(recovery: Option<Recovery>, problems: Text) {
    if let Some(recovery) = recovery {
        for part in [
            RECOVERS.as_bytes(),
            &recovery.text(),
            RECOVERS_WHEN.as_bytes(),
        ] {
            let _ = problems.print(part);
        }
    }
}

fn remove(accounts: Accounts, name: Name, flags: u64, problems: Text) -> Outcome {
    let what = REMOVE;
    with_yes(accounts, Action { name, what, flags }, problems, || {
        accounts.remove(name, flags)
    })
}

/// Tries it. If the service wants to hear from the user first, they type their password, and
/// this tries again. Without a password, the system asks them in front of everything else.
fn with_yes(
    accounts: Accounts,
    action: Action,
    problems: Text,
    change: impl Fn() -> Result<Answer, abi::Error>,
) -> Outcome {
    let answer = change();
    if answer != Ok(Answer::NotConfirmed) {
        return explain(answer);
    }
    if me(accounts)?.flags & flags::HAS_PASSWORD != 0 {
        let password = Password::ask("Your password: ", problems)?;
        explain(accounts.confirm(action, password.bytes()))?;
        return explain(change());
    }
    match confirm(action) {
        Some(permissions::Answer::Allowed) => explain(change()),
        Some(_) => Err("you didn't allow that, so nothing changed"),
        None => explain(answer),
    }
}

/// Nothing if this program can't get the user asked.
fn confirm(action: Action) -> Option<permissions::Answer> {
    let prompt = Confirmer(Endpoint(capability(CONFIRM).ok()?));
    prompt.ask(action).ok()
}

fn me(accounts: Accounts) -> Result<Listed, &'static str> {
    let mut all = accounts.list();
    let me = all.find(|listed| listed.flags & flags::IS_HERE != 0);
    me.ok_or("nobody is logged in")
}

fn change_password(accounts: Accounts, problems: Text) -> Outcome {
    let me = me(accounts)?;
    let old = match me.flags & flags::HAS_PASSWORD {
        0 => Password::EMPTY,
        _ => Password::ask("Password now: ", problems)?,
    };
    let about = match me.flags & flags::ENCRYPTED {
        0 => "This only guards the login. Your files are not encrypted.\n",
        _ => ENCRYPTS,
    };
    let _ = problems.print(about.as_bytes());
    let new = new_password(problems)?;
    let changed = accounts.set_password(old.bytes(), new.bytes());
    explain(changed.map(|(answer, recovery)| {
        show_recovery(recovery, problems);
        answer
    }))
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
        Ok(Answer::NeedsPassword) => "your files are encrypted, so there must be a password",
        Ok(Answer::NeedsRecovery) => {
            "this computer's TPM has no key for these files. Type the recovery key as the password"
        }
        Err(_) => "the service for accounts doesn't answer",
    })
}
