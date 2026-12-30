//! What someone can type after our own commands. The help, the errors and the completions for
//! fish all come from the types here.
//!
//! To add an option, add a field with a comment for the help, and use it in the program. A
//! new command also needs a line in [`commands!`].

#![no_std]

#[cfg(feature = "completions")]
extern crate std;

#[cfg(feature = "completions")]
pub mod completions;
#[cfg(test)]
mod tests;

use core::fmt::{Display, Write};
use getargs_derive::{Error, GetArgs, Subcommand};

/// The exit code after a mistake in the arguments.
const MISTAKE: u64 = 2;

/// Shows all services and how they are, or restarts, stops or starts one.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "service")]
pub struct Service<'a> {
    #[command(subcommand)]
    pub action: Option<ServiceAction<'a>>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum ServiceAction<'a> {
    /// End a service and start it again.
    Restart {
        /// Which one.
        name: &'a str,
    },
    /// End a service, and all that need it, until you start it again.
    Stop {
        /// Which one.
        name: &'a str,
    },
    /// Start a service that is stopped.
    Start {
        /// Which one.
        name: &'a str,
    },
}

/// Shows the services that run, and the programs that you started from this shell.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "pstree")]
pub struct Pstree {}

/// Ends all programs, saves everything and turns the computer off.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "poweroff")]
pub struct Poweroff {}

/// Ends all programs, saves everything and restarts the computer.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "reboot")]
pub struct Reboot {}

/// Asks another computer to answer, and says how long that takes.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "ping")]
pub struct Ping<'a> {
    /// How often to ask.
    #[arg(short, default_value_t = 4, value_parser = 1..=65535)]
    pub count: u16,
    /// The name or address of the other computer.
    pub host: &'a str,
}

/// Prints environment variables, each as NAME=VALUE.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "printenv")]
pub struct Printenv<'a> {
    /// Only the values of these.
    #[arg(value_name = "NAME")]
    pub names: getargs_derive::Values<&'a [u8], 64>,
}

/// Snake, in a window or in the terminal.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "snake")]
pub struct Snake {
    /// A number that decides where the food is. Without one, every game is different.
    pub seed: Option<u64>,
}

/// Installs programs from .hatpak files and repositories, without changing the system.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "hatpak")]
pub struct Hatpak<'a> {
    #[command(subcommand)]
    pub action: HatpakAction<'a>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum HatpakAction<'a> {
    /// Install a program, after a question.
    Install {
        /// Don't ask. That's only for yourself, unless --system is there too.
        #[arg(short, long)]
        yes: bool,
        /// Only for yourself.
        #[arg(long)]
        user: bool,
        /// For everyone who uses this computer. The system asks you first.
        #[arg(long)]
        system: bool,
        /// A .hatpak file, its https:// address, a program from your repositories, or one of
        /// those repositories.
        #[arg(value_name = "FILE|ADDRESS|PROGRAM|REPOSITORY")]
        what: &'a str,
        /// Which program, after a repository.
        program: Option<&'a str>,
    },
    /// Show what is in a .hatpak file, without installing it.
    Show {
        /// Only write its icon to the output, which is a PNG file.
        #[arg(long)]
        icon: bool,
        /// A .hatpak file.
        file: &'a str,
    },
    /// Get newer versions of what you installed.
    Update {
        /// Only your own.
        #[arg(long)]
        user: bool,
        /// Also remove old versions, which running programs may still need. The desktop does
        /// that right after a login.
        #[arg(long, requires = "user")]
        tidy: bool,
        /// Only these.
        #[arg(value_name = "NAME")]
        names: getargs_derive::Values<&'a str, 64>,
    },
    /// Remove programs, after a question whether what they saved should go too.
    #[command(visible_alias = "uninstall")]
    Remove {
        /// Also delete what they saved for you, and forget what you allowed them. Don't ask.
        #[arg(long)]
        delete_data: bool,
        /// Keep all that. Don't ask.
        #[arg(long)]
        keep_data: bool,
        /// Only your own.
        #[arg(long)]
        user: bool,
        /// Only those for everyone. The system asks you first.
        #[arg(long)]
        system: bool,
        /// Which ones.
        #[arg(value_name = "NAME", num_args = 1..)]
        names: getargs_derive::Values<&'a str, 64>,
    },
    /// Show what you installed.
    List,
    /// Look for programs in your repositories.
    Find {
        /// Something in the name or the summary. Without it, this shows everything.
        word: Option<&'a str>,
        /// Only look in this repository.
        #[arg(long, value_name = "REPOSITORY")]
        from: Option<&'a str>,
        /// Use the lists from the last time, so this works without the internet. It only gets
        /// those that were never there.
        #[arg(long)]
        saved: bool,
    },
    /// Show your repositories, or change which ones you have.
    Remote {
        #[command(subcommand)]
        action: Option<RemoteAction<'a>>,
    },
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum RemoteAction<'a> {
    /// Add a repository, or give one that you have another name.
    Add {
        /// What you want to call it.
        name: &'a str,
        /// Its https:// address.
        address: &'a str,
    },
    /// Forget a repository, once nothing from it is installed.
    Remove {
        /// Its name, or its https:// address.
        name: &'a str,
    },
    /// Show your repositories.
    List,
}

/// Shows what downloaded programs may do, or forgets that.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "permissions")]
pub struct Permissions<'a> {
    #[command(subcommand)]
    pub action: Option<PermissionsAction<'a>>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum PermissionsAction<'a> {
    /// Forget the answers about a program, so that it asks again.
    Forget {
        /// Its name.
        name: &'a str,
    },
}

/// Shows who uses the computer, adds and removes users, and changes a password.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "user")]
pub struct User<'a> {
    #[command(subcommand)]
    pub action: Option<UserAction<'a>>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum UserAction<'a> {
    /// Add a user, with an empty home. With a password, it's encrypted.
    Add {
        /// Up to 16 of a to z, 0 to 9, - and _, starting with a letter.
        name: &'a str,
        /// They may add and remove users, too.
        #[arg(long)]
        manages: bool,
        /// They get the home with that name that is there already.
        #[arg(long)]
        with_home: bool,
    },
    /// Remove a user, but not their files.
    Remove {
        /// Who.
        name: &'a str,
        /// Remove their files, too.
        #[arg(long)]
        with_home: bool,
    },
    /// Change your own password. Your first one also encrypts your files.
    Password,
    /// Make a new recovery key, which opens your files without the password. The old one stops
    /// working.
    Recovery,
}

/// Ends all your programs, and shows the login screen.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "logout")]
pub struct Logout {}

/// Shows which versions of the system are installed, and changes which one starts next.
#[derive(Debug, PartialEq, GetArgs)]
#[command(name = "system")]
pub struct System<'a> {
    #[command(subcommand)]
    pub action: SystemAction<'a>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum SystemAction<'a> {
    /// Show what is installed, and what runs.
    Status,
    /// Get the newest version. It starts with the next reboot.
    Update,
    /// Go back to the version from before, with the next reboot.
    Rollback,
    /// Change to another image, and get updates from there.
    Switch {
        /// Don't ask whether to trust who signed it, if this is the first one.
        #[arg(short, long)]
        yes: bool,
        /// Where it is, such as ghcr.io/someone/example:latest.
        image: &'a str,
    },
}

/// The arguments of a command.
pub trait Arguments<'a>: Sized {
    const NAME: &'static str;
    const USAGE: getargs_derive::Usage;

    fn from_words(words: impl Iterator<Item = &'a [u8]>) -> Result<Self, Error<'a>>;
}

macro_rules! commands {
    ($($name:ident $(<$life:lifetime>)?, $more:expr;)*) => {
        $(impl<'a> Arguments<'a> for $name $(<$life>)? {
            const NAME: &'static str = <Self as getargs_derive::Command>::COMMAND.name;
            const USAGE: getargs_derive::Usage = Self::USAGE;

            fn from_words(words: impl Iterator<Item = &'a [u8]>) -> Result<Self, Error<'a>> {
                Self::from_bytes(words)
            }
        })*

        /// All commands, and what else fish should offer: when, and what.
        #[cfg(feature = "completions")]
        const ALL: &[(getargs_derive::CommandInfo, &[(&str, &str)])] =
            &[$((<$name as getargs_derive::Command>::COMMAND, $more)),*];
    };
}

commands! {
    Service<'a>, &[(
        "__fish_seen_subcommand_from restart stop start; and __fish_is_nth_token 2",
        r"(command service | string replace -r '\s+' \t)",
    )];
    Pstree, &[];
    Poweroff, &[];
    Reboot, &[];
    Ping<'a>, &[("true", "(__fish_print_hostnames)")];
    Printenv<'a>, &[("true", "(set -nx)")];
    Snake, &[];
    Hatpak<'a>, &[
        (
            "__fish_seen_subcommand_from install show; and __fish_is_nth_token 2",
            "(__fish_complete_suffix .hatpak)",
        ),
        (
            "__fish_seen_subcommand_from update remove uninstall; and not __fish_seen_subcommand_from remote",
            r"(command hatpak list | string split -m 1 -f 1 \t)",
        ),
        (
            "__fish_seen_subcommand_from install; and __fish_is_nth_token 2",
            r"(command hatpak remote | string replace -r '\t.*?\t' \t)",
        ),
        (
            "__fish_seen_subcommand_from install; and __fish_is_nth_token 2",
            r"(command hatpak find --saved 2>/dev/null | string replace -r '^(\S+)\t\S+\t(.*)\t\S+$' '$1'\t'$2')",
        ),
        (
            "__fish_seen_subcommand_from install; and __fish_is_nth_token 3",
            r"(command hatpak find --saved --from (commandline -pxc | string match -v -- '-*')[3] 2>/dev/null | string replace -r '^(\S+)\t\S+\t(.*)\t\S+$' '$1'\t'$2')",
        ),
        (
            "__fish_seen_subcommand_from remote; and __fish_seen_subcommand_from remove",
            r"(command hatpak remote | string replace -r '\t.*?\t' \t)",
        ),
    ];
    User<'a>, &[(
        "__fish_seen_subcommand_from remove; and __fish_is_nth_token 2",
        r"(command user 2>/dev/null | string match -rg '^[ *] (\S+)')",
    )];
    Logout, &[];
    System<'a>, &[];
    Permissions<'a>, &[(
        "__fish_seen_subcommand_from forget; and __fish_is_nth_token 2",
        r"(command permissions 2>/dev/null | string match -r '.*\t.*')",
    )];
}

/// Makes sense of the words after a command's name. If that fails, or if they ask for help,
/// it prints what there is to say and returns the exit code.
pub fn read<'a, A: Arguments<'a>>(
    words: impl Iterator<Item = &'a [u8]>,
    results: &mut impl Write,
    problems: &mut impl Write,
) -> Result<A, u64> {
    // It has nothing to do if nobody reads that.
    A::from_words(words).map_err(|error| match error {
        Error::Help(text) => {
            let _ = writeln!(results, "{text}");
            0
        }
        error => {
            let _ = writeln!(problems, "{}: {}", A::NAME, error.with_usage(A::USAGE));
            MISTAKE
        }
    })
}

/// Does what the words after a command's name say, and returns the exit code.
pub fn run<'a, A: Arguments<'a>, E: Display>(
    words: impl Iterator<Item = &'a [u8]>,
    results: &mut impl Write,
    problems: &mut impl Write,
    run: impl FnOnce(A) -> Result<(), E>,
) -> u64 {
    match read(words, results, problems).map(run) {
        Ok(Ok(())) => 0,
        Ok(Err(problem)) => {
            let _ = writeln!(problems, "{}: {problem}", A::NAME);
            1
        }
        Err(code) => code,
    }
}
