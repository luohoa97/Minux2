//! Shows who uses the computer, adds and removes users, and changes a password. As `logout` it
//! ends everything that the user runs, and the login screen shows. The service for accounts does
//! all of that, and decides who may. This program only asks.

#![no_std]
#![no_main]

use commands::{Logout, User, UserAction, run};
use confirm::{Outcome, Password, confirm, explain, me};
use core::ffi::CStr;
use minux_libc::text::{self, Text};
use rt::{
    Endpoint,
    accounts::{ADD, Accounts, Action, Answer, MAX_NAME, Name, REMOVE, Recovery, flags},
    line,
    shell::ACCOUNTS,
    start::{self, capability},
};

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
    let (mut any, mut has_tpm) = (false, false);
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
            (false, _) => "",
        };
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
    with_yes(
        accounts,
        Action::User { name, what, flags },
        problems,
        || {
            let (answer, recovery) = accounts.add(name, password.bytes(), flags)?;
            show_recovery(recovery, problems);
            Ok(answer)
        },
    )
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
    with_yes(
        accounts,
        Action::User { name, what, flags },
        problems,
        || accounts.remove(name, flags),
    )
}

/// Tries it. If the service wants to hear from the user first, this asks them, and tries again.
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
    confirm(accounts, action, problems)?;
    explain(change())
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
