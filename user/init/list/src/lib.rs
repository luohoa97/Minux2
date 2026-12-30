//! What init's service lists say, and how to read one from a file. Init uses this, and
//! the tool that makes images checks lists with it.
//!
//! # The file
//!
//! Each line is a word and its values, with one space between them. `service` starts a
//! new service, and everything until the next one belongs to it. The first one must be
//! the name server. Empty lines and those that start with `#` don't count.
//!
//! | Line | Meaning |
//! | --- | --- |
//! | `service NAME` | Every name exists once |
//! | `program NAME` | One of [`INSIDE`], or a program that was loaded with the kernel |
//! | `argument N` | A number for the program. The default is 0 |
//! | `argument caller NAME [NAME [NAME]]` | What tells this program that those services call it |
//! | `prompts NAME` | That service asks the user about permissions, in front of everything else on this compositor. It's in bits 16 to 31 of the argument |
//! | `allow NAME N` | That service may do more here, by the bits of `N`, up to 7. labwc reads this from the upper half of its argument, with a byte for each of up to four services |
//! | `frames N` | All its memory, in pages of 4 KB |
//! | `urgency HOW` | How large its share of the CPUs is, if there isn't enough for all: `background`, `normal`, `high` or `highest`, each four times the one before. The default is `normal`. Everyone gets some, and whoever rarely needs a CPU gets it right away in any case. Programs that it starts have the same |
//! | `keep HOW` | See [`Keep`]: `once`, `running`, `answering`, `answering-slowly` or `when-asked` |
//! | `use ROLE NAME` | It may call that service, and calls it `ROLE` |
//! | `shares` | It may pass those on to programs that it starts |
//! | `takes-users-along` | The programs that use it end when it does |
//! | `env NAME VALUE` | An environment variable. The value is the rest of the line. `~/` at its start or after a `:` is the user's home |
//! | `user` | It works for the one who is logged in, and only runs while someone is. That sets `HOME`, `USER`, `USER_ID` and `PWD`, and gives it no files |
//! | `login-screen` | It only runs while nobody is logged in |
//! | `forgets` | It starts again when a user logs out, with all that use it, so that the next one finds nothing of theirs |
//!
//! `program`, `frames` and `keep` are necessary. All other lines give the service one
//! [`Extra`] each, and it gets nothing that isn't listed. Their order matters to some
//! programs, because it decides the numbers of the capabilities:
//!
//! `log`, `ports FIRST LAST`, `interrupt LINE`, `screen`, `space`, `memory FRAMES`,
//! `pool`, `all-memory`, `services`, `sound`, `window`, `picker`,
//! `ask-for-files`, `ask-for-others`, `bus RULES`, `restart`, `stop`, `power`, `accounts`,
//! `log-in`, `confirm`, `approvals`, `log-out`, `sessions`, `home-key`, `file NAME`,
//! `directory PATH read` or `write` (which includes reading; in a service with `user`, a path
//! can be `~` or start with `~/`, for the user's home), `network RULES`,
//! `virtio KIND SKIP`, `virtio-interrupt`, `tpm`, `dma`, `calls SERVICE`, `gpu SERVICE`,
//! `volume SERVICE`, `drives ROLE`, `endpoint` and `opener NAME...`.
//!
//! # Users
//!
//! In a list where no service has `sessions`, one user is always there, see
//! `rt::accounts::FIRST`. Otherwise nobody is logged in until that service says so.
//!
//! A user's home can be encrypted. Then the service with `home-key` runs while they are logged
//! in, and all directories in the home come from that one instead of the service with the role
//! `files`. Services say nothing about that: for them it's the same.

#![no_std]

mod check;
mod parse;
mod stop;
#[cfg(test)]
mod tests;

pub use check::check;
pub use parse::{MAX_NAME, Problem, Storage, parse};
pub use stop::{Set, are_partners, can_start_again, needing};

/// The programs that are part of init, so an image always has them.
pub const INSIDE: [&str; 20] = [
    "names",
    "memory",
    "serial",
    "adder",
    "demo",
    "greeter",
    "display",
    "keyboard",
    "shell",
    "easton",
    "files",
    "disk",
    "terminal",
    "netcard",
    "net",
    "soundcard",
    "gpu",
    "sound",
    "updates",
    "tpm",
];

pub const MAX_SERVICES: usize = 40;
/// How many [`Use`]s all of them can have together. The name server has room for that.
pub const MAX_USES: usize = 192;
/// How many openers a whole list can have.
pub const MAX_OPENERS: usize = 4;
/// How many extras a service can have.
pub const MAX_EXTRAS: usize = 24;
/// The role of the service that has the directories.
pub const FILES: &str = "files";
/// The role of the one that has the internet.
pub const NETWORK: &str = "network";
/// The role of the one that shows windows.
pub const COMPOSITOR: &str = "compositor";
/// The role of the one that others only wait for, so that their windows open in front of it.
/// They never call it.
pub const PANEL: &str = "panel";
/// Whoever has this drives the keyboard.
const KEYBOARD_INTERRUPT: Extra = Extra::Interrupt(1);
/// The role of the one that plays sound.
pub const SOUND: &str = "sound";
/// The role of the one that asks people for files.
pub const PICKER: &str = "picker";
/// The role of the one that passes on the messages of a desktop.
pub const BUS: &str = "bus";
/// The role of the one that knows the users.
pub const ACCOUNTS: &str = "accounts";
/// The name, not a role, of the one that asks people what a program may do. A program that
/// [calls](Extra::Calls) it finds it on its start page.
pub const PERMISSIONS: &str = "permissions";
/// The service that changes which versions of the system there are.
pub const UPDATES: &str = "updates";
/// The service that installs programs for everyone.
pub const HATPAKS: &str = "hatpaks";
/// The driver of the TPM. The service for accounts [calls](Extra::Calls) it, and finds it on its
/// start page.
pub const TPM: &str = "tpm";
/// The role of the one that has the memory for programs.
pub const MEMORY: &str = "memory";

/// The part of a path after the user's home, if it's in there. It's empty or starts with `/`.
pub fn in_home(path: &str) -> Option<&str> {
    path.strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Tells services and the name server which program calls. Never zero, which
/// would mean no badge.
pub const fn client_badge(i: usize) -> u64 {
    i as u64 + 1
}

/// Where a compositor's argument says which program asks the user about permissions.
pub const fn prompt_badge(badge: u64) -> u64 {
    badge << 16
}

/// Something init gives a program directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra<'a> {
    /// The kernel's log.
    Log,
    /// I/O ports, first and last.
    Ports(u16, u16),
    /// An interrupt line.
    Interrupt(u16),
    /// The screen.
    Screen,
    /// Its own address space, to map memory.
    OwnSpace,
    /// Untyped memory of its own, in frames.
    Memory(u64),
    /// An account in the pool that all programs share, for itself and the programs that it
    /// starts. It must use the role "memory". See `rt::pool`.
    Pool,
    /// All memory that no service has for itself, for the one that looks after the pool. Only
    /// one program may have it. All that use the role "memory" end with that program, because
    /// it has their memory.
    AllMemory,
    /// A file that was loaded with the kernel, only to read. Without that file, the
    /// program gets a capability that can't do anything, so that the ones after it
    /// stay in place.
    File(&'a str),
    /// A directory by its absolute path or one from `~/`, or a file, and the [`abi::rights`] to read
    /// or write there. The program must use the role "files". If it doesn't exist,
    /// this is like a missing [`Self::File`], but if the program may write there, the
    /// directory gets made.
    Directory(&'a str, u8),
    /// Lets the program ask the service for accounts to change something for the user who is
    /// logged in. It must use the role "accounts", and so must the next four.
    Accounts,
    /// Lets the program log someone in who knows the password.
    LogIn,
    /// Lets the program tell the service for accounts that the user confirmed something. That
    /// one still checks that it was them.
    Confirm,
    /// Lets the program ask the service for accounts whether the user may change the programs
    /// for everyone, and said yes to that.
    Approvals,
    /// Lets the program log the user out, and ask who that is. Unlike with [`Self::Accounts`],
    /// that's all.
    LogOut,
    /// Lets the program tell init who is logged in. Only one may have it.
    Sessions,
    /// Lets the program ask the service for accounts for the key of the user's encrypted home.
    /// It's a file service that has only that home. Only one may have it.
    HomeKey,
    /// The list of services and how they are, only to read.
    Services,
    /// Restarting services, but none that keeps files.
    Restart,
    /// Stopping services until someone starts them again, and that too. None that keeps files,
    /// and none that every shell needs.
    Stop,
    /// Turning the computer off, or restarting it.
    Power,
    /// The registers of a virtio device of a `virtio::kind`. The number says how many
    /// of that kind come before it. The start page says where they are. Without that device, this is like a missing
    /// [`Self::File`]. Only one program may have it.
    Virtio(u16, u8),
    /// The interrupt line of that device. If there is none, or another service's device
    /// shares it, this is like a missing [`Self::File`].
    VirtioInterrupt,
    /// The registers of the computer's TPM 2.0. The start page says where they are. Without one,
    /// this is like a missing [`Self::File`]. Only one program may have it.
    Tpm,
    /// Some of the internet, by the rules of `rt::network` for that. The program
    /// must use the role "network".
    Network(&'a str),
    /// Lets the program play sound. It must use the role "sound".
    Sound,
    /// Lets the program introduce those that it starts to the picker, so that they can ask
    /// the user for a file. It must use the role "picker".
    Picker,
    /// The names that the program may have and talk to on the bus, by the rules of
    /// `rt::bus`. It must use the role "bus". What it starts can get some of them from it.
    Bus(&'a str),
    /// Lets the program itself ask the user for a file, like a line `picker` in a file of
    /// needs. It must use the role "picker".
    AskForFiles,
    /// Lets the program ask the user for files that other programs get. That's for the portal,
    /// see `rt::picker::ASK_FOR`. It must use the role "picker".
    AskForOthers,
    /// Lets the program open windows, as if a shell had started it: it finds the compositor
    /// on its start page, and never says that it's ready. It must use the role
    /// "compositor".
    Window,
    /// Lets the program find out where its memory is, to tell a device. The device can
    /// use any memory, so this program is as trusted as the kernel.
    Dma,
    /// Lets the program call another service without depending on it. The program starts
    /// without waiting for that one, goes on when it crashes, and can call it again
    /// once it's back. With [`PERMISSIONS`], it can ask the user what a program may do, and with
    /// [`UPDATES`] for another version of the system. With [`HATPAKS`], it can ask for programs
    /// for everyone.
    Calls(&'a str),
    /// Lets the program use the 3D commands of the graphics card that this service drives,
    /// and hand that on. As with [`Self::Calls`], it doesn't depend on that service.
    Gpu(&'a str),
    /// Lets the program see which programs play sound, and change how loud they and everything
    /// together are. This is the sound service. As with [`Self::Calls`], it doesn't depend on it.
    Volume(&'a str),
    /// Lets the program call the service with this role as the driver of its device. The
    /// program must use that role. So the driver depends on the service, and the service goes
    /// on when the driver crashes.
    Drives(&'a str),
    /// The endpoint where others call it. With this it can make copies that tell
    /// callers apart, and hand them out.
    OwnEndpoint,
    /// A notification that makes init start the first of these services that doesn't run.
    /// A program can have several.
    Opener(&'a [&'a str]),
}

/// Lets a program find another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use<'a> {
    /// What the program calls it. This is a role such as "display".
    pub role: &'a str,
    /// The service that plays the role. Only this list decides which.
    pub provider: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Service<'a> {
    pub name: &'a str,
    pub file: &'a [u8],
    /// If the program was loaded with the kernel, what it's called there. Then
    /// `file` doesn't count.
    pub loaded: Option<&'a str>,
    pub argument: u64,
    /// Everything it has comes from this many frames, its extra memory included. Only its
    /// table of handles comes on top.
    pub frames: u64,
    /// One of [`abi::urgency`].
    pub urgency: u64,
    /// It starts once all of these are ready.
    pub uses: &'a [Use<'a>],
    /// Whether it may pass those on to programs that it starts itself.
    pub shares: bool,
    /// Environment variables. They are only settings.
    pub environment: &'a [(&'a str, &'a str)],
    /// Handles from `rt::service::EXTRAS` on, in this order.
    pub extras: &'a [Extra<'a>],
    pub keep: Keep,
    /// Whether the programs that use it end when it does, because the next one knows
    /// nothing about them. If it ends on purpose, those that run once have finished.
    pub takes_users_along: bool,
    pub when: When,
    /// Whether it starts again when a user logs out, together with all that use it.
    pub forgets: bool,
}

/// Whether a service depends on who is logged in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Always,
    /// It works for the user, and ends when they log out. Its environment says who that is.
    LoggedIn,
    LoggedOut,
    /// It always runs, but when someone logs in, a new one starts that works for them. What it
    /// has in the user's home is missing before that.
    WithUser,
}

/// What init does when a program ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Nothing. It runs once.
    Once,
    /// Starts it again.
    Running,
    /// Starts it again, and also if it stops answering calls.
    Answering,
    /// The same, but it may take longer, because it waits for a disk.
    AnsweringSlowly,
    /// For what someone opens and closes. It starts when a program with [`Extra::Opener`]
    /// asks, together with those like it that use it. Once one of them ends, the others
    /// do too, and all stay stopped.
    WhenAsked,
}
