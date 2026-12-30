//! Shows who uses the computer, adds and removes users, and changes a password. As `logout` it
//! ends everything that the user runs, and the login screen shows. The service for accounts does
//! all of that, and decides who may. This program only asks.

#![no_std]
#![no_main]

use commands::{Logout, User, UserAction, run};
use confirm::{
    AT_NEXT_LOGIN, ENCRYPTS, Outcome, Password, confirm, explain, first_password, me, show_recovery,
};
use core::ffi::CStr;
use minux_libc::text::{self, Text};
use rt::{
    Endpoint,
    accounts::{ADD, Accounts, Action, Answer, MAX_NAME, Name, REMOVE, flags},
    line,
    shell::ACCOUNTS,
    start::{self, capability},
};

rt::entry!(main);

const LEAVE: &str =
    "To do that now, close your programs, write down the recovery key, and type yes.
You get logged out then. Anything else leaves it for later: ";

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
        Some(UserAction::Recovery) => change_recovery(accounts, problems),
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
    let (mut any, mut has_tpm, mut any_is_old) = (false, false, false);
    for listed in accounts.list() {
        any = true;
        has_tpm |= listed.flags & flags::HAS_TPM != 0;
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
        let encrypted = match (has(flags::ENCRYPTED), has(flags::HAS_TPM)) {
            (true, true) => ", encrypted home with the TPM",
            (true, false) => ", encrypted home",
            _ if has(flags::WILL_ENCRYPT) => ", encrypted at the next login",
            // From an older version of Minux.
            _ if has(flags::HAS_PASSWORD) => ", home NOT encrypted",
            _ => ", so anyone can read the home",
        };
        any_is_old |= has(flags::HAS_PASSWORD) && !has(flags::ENCRYPTED | flags::WILL_ENCRYPT);
        let line = line!(
            "{here} {:MAX_NAME$} {password}{encrypted}{manages}\n",
            name.as_str()
        );
        let _ = results.print(line.as_str().as_bytes());
    }
    if has_tpm && let Ok(Some([counted, most])) = accounts.tpm_count() {
        let line = match counted < most {
            true => line!("The TPM counted {counted} of {most} wrong passwords\n"),
            false => line!(
                "The TPM is locked after {counted} wrong passwords, and allows one try every 10 minutes\n"
            ),
        };
        let _ = results.print(line.as_str().as_bytes());
    }
    if any_is_old {
        let hint = b"A new password encrypts a home. Its user has to run: user password\n";
        let _ = results.print(hint);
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
    let mine = first_password(accounts, problems)?;
    let (rule, question) = match flags & flags::MANAGES {
        0 => ("", NEW),
        _ => (MANAGERS, "New password: "),
    };
    let next = line!("A password for {}.\n", name.as_str());
    for part in [next.as_str(), rule] {
        let _ = problems.print(part.as_bytes());
    }
    // Whoever just chose their own has read that.
    if mine.is_none() {
        let _ = problems.print(ENCRYPTS.as_bytes());
    }
    let password = Password::new(question, problems)?;
    let what = ADD;
    with_yes(
        accounts,
        mine.as_ref(),
        Action::User { name, what, flags },
        problems,
        || {
            let (answer, recovery) = accounts.add(name, password.bytes(), flags)?;
            show_recovery(name, recovery, problems);
            Ok(answer)
        },
    )
}

fn remove(accounts: Accounts, name: Name, flags: u64, problems: Text) -> Outcome {
    let mine = first_password(accounts, problems)?;
    let what = REMOVE;
    with_yes(
        accounts,
        mine.as_ref(),
        Action::User { name, what, flags },
        problems,
        || accounts.remove(name, flags),
    )
}

/// Tries it. If the service wants to hear from the user first, this asks them, and tries again.
fn with_yes(
    accounts: Accounts,
    mine: Option<&Password>,
    action: Action,
    problems: Text,
    change: impl Fn() -> Result<Answer, abi::Error>,
) -> Outcome {
    let answer = change();
    if answer != Ok(Answer::NotConfirmed) {
        return explain(answer);
    }
    confirm(accounts, action, mine, problems)?;
    explain(change())
}

fn change_password(accounts: Accounts, problems: Text) -> Outcome {
    let me = me(accounts)?;
    let old = match me.flags & flags::HAS_PASSWORD {
        0 => Password::EMPTY,
        _ => Password::ask("Password now: ", problems)?,
    };
    let is_encrypted = me.flags & flags::ENCRYPTED != 0;
    let must_have_one = me.flags & (flags::ENCRYPTED | flags::WILL_ENCRYPT | flags::MANAGES) != 0;
    let _ = problems.print(ENCRYPTS.as_bytes());
    let new = Password::new(if must_have_one { "New password: " } else { NEW }, problems)?;
    let changed = accounts.set_password(old.bytes(), new.bytes());
    explain(changed.map(|(answer, recovery)| {
        show_recovery(me.user.name, recovery, problems);
        answer
    }))?;
    if is_encrypted || new.bytes().is_empty() {
        return Ok(());
    }
    let _ = problems.print(AT_NEXT_LOGIN.as_bytes());
    match Password::is_typed("yes", LEAVE, problems) {
        true => explain(accounts.log_out()),
        false => Ok(()),
    }
}

fn change_recovery(accounts: Accounts, problems: Text) -> Outcome {
    let me = me(accounts)?;
    if me.flags & flags::HAS_PASSWORD == 0 {
        return Err("you have no password, so there is nothing to recover. Run: user password");
    }
    let password = Password::ask("Your password: ", problems)?;
    let changed = accounts.new_recovery(password.bytes());
    explain(changed.map(|(answer, recovery)| {
        show_recovery(me.user.name, recovery, problems);
        answer
    }))
}

const NEW: &str = "New password (empty for none): ";
const MANAGERS: &str = "Whoever manages users must have a password.\n";
