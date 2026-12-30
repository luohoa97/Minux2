//! What a program gets from the shell. It has no name server to ask for more.
//! The capabilities have these names on the [start page](crate::start), and only
//! those that the program's file of needs asks for are there.

/// A way to open windows.
pub const COMPOSITOR: &str = "compositor";
/// The shell's own terminal. See [`crate::terminal`].
pub const CONSOLE: &str = "console";
/// The program's own address space.
pub const SPACE: &str = "space";
/// A small region of untyped memory.
pub const MEMORY: &str = "memory";
/// The program's own [account](crate::pool) in the pool, for more memory than that.
pub const POOL: &str = "pool";
/// A grant of the [network](crate::network).
pub const NETWORK: &str = "network";
/// Lets the program play [sound](crate::sound).
pub const SOUND: &str = "sound";
/// Lets the program see and change how loud others are. No shell has that.
pub const VOLUME: &str = "volume";
/// Lets the program use the graphics card for [3D](crate::gpu3d).
pub const GPU: &str = "gpu";
/// Lets the program ask the user for a file. See [`crate::picker`]. Shells get the one
/// that introduces programs.
pub const PICKER: &str = "picker";
/// The same for a program where people type paths, in place of that one. The C library asks
/// when the program opens a file that it doesn't have.
pub const PICKER_FOR_PATHS: &str = "picker-for-paths";
/// Lets a shell ask the user what a downloaded program may do. See [`crate::permissions`].
/// Programs that show and forget the answers get one that can only do that.
pub const PERMISSIONS: &str = "permissions";
/// Starts other programs. See [`crate::launcher`].
pub const LAUNCHER: &str = "launcher";
/// Comes after the name of a program, and makes that the file of its needs.
pub const NEEDS: &str = ".needs";

/// Restarts services. See [`crate::services::restart`].
pub const RESTART: &str = "restart";
/// Stops services and starts them. See [`crate::services::stop`].
pub const STOP: &str = "stop";
/// Asks for another version of the system, which the service `updates` checks. How that works
/// says `system_core::protocol`.
pub const SYSTEM: &str = "system";
/// Asks for programs for everyone, which the service `hatpaks` installs. How that works says
/// `hatpak_core::everyone`.
pub const HATPAKS: &str = "hatpaks";
/// Turns the computer off. See [`crate::services::power`].
pub const POWER: &str = "power";

/// Lets the program ask for a change to the accounts, as the user who is logged in. See
/// [`crate::accounts`]. The login screen gets another one by this name.
pub const ACCOUNTS: &str = "accounts";
/// A connection that lets the user confirm one thing, see
/// [`Confirmer`](crate::permissions::Confirmer).
pub const CONFIRM: &str = "confirm";
/// Tells init who is logged in, which only the service for accounts gets.
pub const SESSIONS: &str = "sessions";

/// Keeps secrets in the computer's [TPM](crate::tpm), which only the service for accounts gets.
pub const TPM: &str = "tpm";

/// The name server, if init started the program. Then it finds the console, the compositor
/// and so on there, and says when it's ready.
pub const NAMES: &str = "names";
/// What the [pool](crate::pool) gives out, which only the service for that gets.
pub const POOL_MEMORY: &str = "pool-memory";
/// Where others call this program, if it's a service that may hand out ways to do that.
pub const ENDPOINT: &str = "endpoint";
/// Where a terminal that isn't a service gets the calls of its shell.
pub const CALLS: &str = "calls";
/// The driver of the screen, which only a compositor gets. See [`crate::gpu`].
pub const SCREEN: &str = "screen";
/// The kernel log, for services whose messages belong there.
pub const LOG: &str = "log";
/// The bus, with the names that the program may use there. See [`crate::bus`].
pub const BUS: &str = "bus";
/// The list of [`crate::services`]. Programs can get it from a shell, too.
pub const SERVICES: &str = "services";
/// Pages with what a shell started, for a private `/proc`. Only the C library uses them.
pub const PROCESSES: &str = "processes";
/// The names of the programs that a shell started. See [`crate::services::Programs`].
pub const PROGRAMS: &str = "programs";
