//! What the kernel and userspace agree on.
//!
//! A program makes a syscall with the `syscall` instruction. The number goes in
//! `rax` and arguments in the registers listed with each syscall. The result
//! comes back in `rax`: 0, or an [`Error`]. The instruction itself overwrites
//! `rcx` and `r11`. The kernel preserves every other register, unless the
//! syscall returns something in it.
//!
//! An IPC message is a label in `rsi` and four words in `rdx`, `r10`, `r8` and
//! `r9`. Their meaning is up to the programs. Received messages arrive in the
//! same registers, which keep their old values if the syscall fails.
//!
//! A message can also carry one capability. `r12` holds its handle, or
//! [`NO_CAPABILITY`], and the low byte of `r13` the [`rights`] to pass on. The
//! capability needs the grant right. A program only gets one if it sets
//! [`ACCEPT_CAPABILITY`] in `r13` and has a free handle, which then arrives in
//! `r12`. In every other case it gets [`NO_CAPABILITY`].
//!
//! The upper half of `r13` limits how long [`CALL`], [`RECV`], [`REPLY_RECV`],
//! [`WAIT`] and [`RECV_OR_WAIT`] block, in milliseconds. After that they fail with
//! [`Error::TimedOut`]. Zero means no limit. A server may still be working on a
//! call that timed out, but its reply goes nowhere.

#![no_std]
#![forbid(unsafe_code)]

/// Ends the calling program. `rdi` is its exit code.
pub const EXIT: u64 = 0;
/// Lets another thread run.
pub const YIELD: u64 = 1;
/// Writes to the kernel log. `rdi` is a handle to a log capability, `rsi` the
/// address of the text and `rdx` its length, up to [`MAX_LOG`].
pub const LOG: u64 = 2;

/// Sends a message to the endpoint in `rdi` and waits for the reply, which
/// replaces the message. Needs the send right.
pub const CALL: u64 = 3;
/// Waits for a call to the endpoint in `rdi`. Returns the message, and the
/// badge of the caller's capability in `rdi`. Needs the receive right.
pub const RECV: u64 = 4;
/// Sends a message back to the current caller, which works once per call.
pub const REPLY: u64 = 5;
/// Does [`REPLY`] if there is a current caller, and then [`RECV`] on the
/// endpoint in `rdi`. Doesn't reply if `rdi` is no good.
pub const REPLY_RECV: u64 = 6;
/// Sets the bits of the capability's badge in the notification in `rdi`. Needs
/// the send right.
pub const NOTIFY: u64 = 7;
/// Waits until any bit is set in the notification in `rdi`, clears them all and
/// returns them in `rdi`. Needs the receive right.
pub const WAIT: u64 = 8;

/// Makes an object from the untyped memory in `rdi`. `rsi` is its [`kind`], and
/// for untyped memory `rdx` is its size in frames, one of which it can't use
/// itself. Returns a handle with all rights in `rdi`. Needs the write right.
pub const RETYPE: u64 = 9;
/// Destroys everything made from the untyped memory in `rdi`, so that it can be
/// used again. Fails if something outside still uses a part of it, but its
/// threads are gone even then. Needs the write right.
pub const RESET: u64 = 10;
/// Copies the capability in `rdi` with at most the rights in `rsi`. If `rdx`
/// isn't zero, it becomes the badge of a capability that has none. `r10` is
/// the table that gets the copy, or [`OWN_TABLE`]. Another table needs the
/// write right, and the grant right on what is copied. Returns the new handle
/// in `rdi`.
pub const COPY: u64 = 11;
/// Copies the capability in `rdi` for only the ports, interrupts or frames of
/// registers from `rsi` up to and including `rdx`. Returns the new handle in `rdi`.
pub const NARROW: u64 = 12;
/// Removes the capability in `rdi` from the program's own table.
pub const DELETE: u64 = 13;
/// Maps the frame in `rsi` at address `rdx` of the space in `rdi`, with the
/// [`access`] in `r10`. Needs the write right on the space, and the read right
/// on the frame, or both rights if programs may write to it.
pub const MAP: u64 = 14;
/// Unmaps `rdx` pages from address `rsi` on in the space in `rdi`, at most
/// [`MOST_PAGES`]. Stops with an error at the first one that isn't mapped. Needs the write
/// right.
pub const UNMAP: u64 = 15;
/// Adds the page table in `rsi` to the space in `rdi`, where [`MAP`] needs one
/// next for address `rdx`. Needs the write right on both.
pub const MAP_TABLE: u64 = 16;
/// Starts the thread in `rdi` with the space in `rsi`, the capability table in
/// `rdx` or [`OWN_TABLE`], the entry point in `r10`, the stack pointer in `r8`, and
/// `r9` as its argument. Works once per thread. The two addresses must be below the
/// kernel's half. Needs the write right on all three.
pub const START: u64 = 17;
/// Notifies the notification in `rsi` when the thread in `rdi` ends, or now if
/// it has. Needs the read right on the thread and the send right.
pub const WATCH: u64 = 18;
/// Returns the [`state`] of the thread in `rdi`. `rsi` is its exit code, or
/// the exception that killed it, with the CPU's error code in `rdx` and for a
/// page fault the address in `r10`. Needs the read right.
pub const STATUS: u64 = 19;
/// Notifies the notification in `rsi` at every interrupt on the line in `rdi`,
/// and turns the line on. Needs the write right and the send right.
pub const BIND: u64 = 20;
/// Turns the interrupt line in `rdi` on again. It turns itself off whenever it
/// fires. Needs the write right.
pub const ACKNOWLEDGE: u64 = 21;
/// Reads a byte from I/O port `rsi`, which the capability in `rdi` must cover,
/// into `rdi`. Needs the read right.
pub const PORT_READ: u64 = 22;
/// Writes the byte `rdx` to I/O port `rsi`. Needs the write right.
pub const PORT_WRITE: u64 = 23;
/// Sets the calling thread's `fs` base to `rdi`, where compilers expect
/// thread-local variables. It must be below the kernel's half.
pub const SET_THREAD_POINTER: u64 = 24;

/// Returns the time since boot in `rdi`, in milliseconds. It advances in steps
/// of [`CLOCK_STEP`]. `rsi` is when that was, in seconds since 1970, or 0 if the
/// computer doesn't know the date. `rdx` is what the CPU's time stamp counter was at the start
/// of the current step, and `r10` how much it goes up in one, or 0 if that isn't known yet.
/// So a program can tell the time in between by itself.
pub const CLOCK: u64 = 25;
/// Blocks the calling thread for at least `rdi` milliseconds.
pub const SLEEP: u64 = 26;
/// Describes the screen that the capability in `rdi` is for: its width in
/// `rdi`, its height in `rsi`, and in `rdx` how many bytes one row of pixels is
/// after the last. A pixel is 32 bits: blue in the lowest byte, then green, then
/// red. `r10` is the number of pages that [`MAP_SCREEN`] can map. If those are
/// enough for more pictures, one after another, the screen has a Bochs display
/// adapter that can show any of them. Needs the read right.
pub const SCREEN: u64 = 27;
/// Maps page `r10` of the pixels of the screen in `rsi` at address `rdx` of the
/// space in `rdi`, to read and write. Needs the write right on both, and the
/// read right on the screen.
pub const MAP_SCREEN: u64 = 28;
/// Writes the 16 bits in `rdx` to I/O port `rsi`. The capability in `rdi` must
/// cover the next port too. Needs the write right.
pub const PORT_WRITE_16: u64 = 29;
/// Reads 32 bits from I/O port `rsi` with `rdx` in `eax`, `r10` in `ebx` and `r8`
/// in `ecx`. Returns what `eax`, `ebx`, `ecx` and `edx` are afterwards in `rdi`,
/// `rsi`, `rdx` and `r10`. Hardware ignores the extra registers, but hypervisors
/// like QEMU use them to talk to the programs they run. The capability in `rdi`
/// must cover the next three ports too. Needs the read and the write right.
pub const PORT_EXCHANGE: u64 = 30;
/// Describes a file that was loaded with the kernel: its length in bytes in
/// `rdi`, and its name in `rsi` and `rdx`, as [`FILE_NAME`] bytes with zeros at
/// the end. Needs the read right on the file in `rdi`.
pub const FILE: u64 = 31;
/// Maps page `r10` of the file in `rsi` at address `rdx` of the space in `rdi`,
/// only to read. Needs the write right on the space, and the read right on the
/// file.
pub const MAP_FILE: u64 = 32;

/// Reads the 32 bits at I/O port `rsi` into `rdi`. The capability in `rdi` must
/// cover the next three ports too. Needs the read right.
pub const PORT_READ_32: u64 = 33;
/// Writes the 32 bits in `rdx` to I/O port `rsi`, as with [`PORT_READ_32`]. Needs
/// the write right.
pub const PORT_WRITE_32: u64 = 34;
/// Maps the registers of a device at address `rdx` of the space in `rdi`, to read
/// and write. `r10` is their physical address divided by [`FRAME_SIZE`], and the
/// capability in `rsi` must cover it. Never works for memory, the screen, or what
/// the kernel uses itself. Needs the write right on both, and the read right on
/// the registers.
pub const MAP_REGISTERS: u64 = 35;
/// Returns the physical address of the frame in `rsi` in `rdi`, for a device that
/// reads or writes memory by itself. The capability in `rdi` allows that. Needs
/// the read right on it, and both the read and the write right on the frame.
///
/// A device can reach all memory, so whoever controls one is trusted with
/// everything. It must also stop before the frame is used for something else.
pub const FRAME_ADDRESS: u64 = 36;
/// Does [`RECV`] on the endpoint in `rdi` and [`WAIT`] on the notification in `rsi`
/// at once. If there are bits, before a call or while it waits for one, this fails
/// with [`Error::Notified`] and returns them in `rdi`.
pub const RECV_OR_WAIT: u64 = 37;
/// Reads the 16 bits at I/O port `rsi` into `rdi`. The capability in `rdi` must
/// cover the next port too. Needs the read right.
pub const PORT_READ_16: u64 = 38;
/// Returns the physical address of the firmware's ACPI tables in `rdi`. The capability
/// in `rdi` must be one for registers that covers it. Needs the read right.
pub const FIRMWARE_TABLES: u64 = 39;
/// Like [`MAP_REGISTERS`], but only to read, and only for memory that the firmware
/// keeps for itself, such as those tables.
pub const MAP_FIRMWARE: u64 = 40;

/// Returns a new handle, with all rights, to a region of untyped memory that was made
/// from the one in `rdi` or something in it, in `rdi`. `rsi` is how many frames after the
/// start of the outer region it starts. The first object made from a region is at 1.
/// Needs the write right, which already allows to destroy the inner region. So whoever
/// has a large region can look after more pieces than it has handles.
pub const REGION_AT: u64 = 41;

/// Returns how long CPUs have worked for a program, in microseconds, in `rdi`. That
/// includes the kernel's work for it. The program is the one that the thread in `rdi`
/// belongs to, which needs the read right, or the caller's own for [`OWN_THREAD`]. All
/// threads in the same address space count, also those that ended.
pub const CPU_TIME: u64 = 42;

/// Changes what programs may do with `rdx` pages from address `rsi` on in the space in
/// `rdi`, at most [`MOST_PAGES`], to the [`access`] in `r10`. Pages that aren't mapped stay
/// that way. Nobody can write to a page whose frame was mapped without the right to that.
/// Then this fails, as for pages that aren't frames, and changes nothing. Needs the write
/// right.
pub const PROTECT: u64 = 43;
/// Moves `r10` pages from address `rsi` on in the space in `rdi`, at most [`MOST_PAGES`],
/// to address `rdx` on, with the [`access`] in `r8`. All of them must be mapped, and nothing
/// where they go. The rules are those of [`PROTECT`]. After an error, nothing has moved. It
/// needs no capability to the frames, so a program can use its memory again after it
/// deleted those. Needs the write right.
pub const MOVE: u64 = 44;
/// From now on, a page fault doesn't end the calling thread. Instead, it goes on at `rdi`
/// with the stack pointer `rsi`. There, `rdi` is the address of the fault, `rsi` the CPU's
/// error code, `rdx` where the thread was, and `r10` its stack pointer then. All other
/// registers are as they were, also those for floating point. Another fault before
/// [`FAULT_DONE`] ends the thread. With 0 in `rdi`, every page fault does that again.
///
/// The same goes for all other exceptions, such as the instructions that programs stop
/// themselves with. There is no address for those, so `rdi` is 0. The exception's number is in
/// `rsi` from bit 32 on, which has nothing there for page faults.
pub const ON_FAULT: u64 = 45;
/// Ends the handling of a page fault. With 0 in `rdi`, the thread goes on where it was, with
/// all registers from then, except for those for floating point. With 1, the fault ends it, as
/// if it had never handled it.
pub const FAULT_DONE: u64 = 46;

/// How many pages a syscall can change at once. Nothing else gets into the kernel meanwhile.
pub const MOST_PAGES: u64 = 512;

/// Sets the [`urgency`] of the thread in `rdi`, or of the calling one for [`OWN_THREAD`],
/// to `rsi`. Needs the write right on another thread. To make a thread more urgent than it
/// is, `rdx` must be a capability for that urgency, with the write right. Otherwise, it can
/// be [`NO_CAPABILITY`]. A new thread is as urgent as the one that made it.
pub const SET_URGENCY: u64 = 47;

/// Returns how many CPUs the kernel uses in `rdi`.
pub const CPUS: u64 = 48;

/// Gives the program with the address space in `rdi` a second view of it, for programs that
/// write code while they run it. `rsi` is a new address space for that, and `rdx` a new
/// region of untyped memory for its page tables. In that view, the program can write to
/// pages that it could have mapped to write and may execute, if they are from address `r10`
/// up to `r8`, and it can't execute them. All other memory is the same there, but devices
/// and files from the bootloader are missing. So nothing is
/// ever writable and executable for the same thread. The kernel keeps using both objects as
/// long as the first address space. Needs the write right on all three. If the program has
/// one already and `rsi` is [`NO_CAPABILITY`], this only adds another region for page tables,
/// of at most [`VIEW_REGIONS`]. Once they are full, the kernel builds that view anew, which
/// takes time.
pub const SECOND_VIEW: u64 = 49;
/// How many regions [`SECOND_VIEW`] takes.
pub const VIEW_REGIONS: usize = 4;
/// With 1 in `rdi`, the calling thread has the second view of its address space from now on,
/// see [`SECOND_VIEW`], and with 0 the normal one, which each thread starts with.
pub const SET_VIEW: u64 = 50;

/// Maps frames that were made from the untyped memory in `rsi`, without a capability for each.
/// They go to address `rdx` on in the space in `rdi`. The first one is `r10` frames after the
/// start of the region, where the first object made from it is at 1, and there are `r8` of them,
/// at most [`MOST_PAGES`]. All must be frames made from that region or something in it. `r9` is
/// the [`access`], which can't be writable, now or later with [`PROTECT`]. After an error, nothing is
/// mapped. Needs the write right on the space and the read right on the region, which allows
/// nothing else. So a program can let others read a lot of memory at once.
pub const MAP_REGION: u64 = 51;

pub const FILE_NAME: usize = 16;

/// The version of Minux. The kernel and all programs are built together, and the
/// main `Cargo.toml` has the number.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where every program finds one page about how it was started, which it can
/// only read. The kernel leaves it empty for the first program. The others get
/// it from the program that starts them, as the `start-page` crate says.
pub const START_PAGE: u64 = 0x7fff_ff10_0000;

/// How exact times are, in milliseconds. Blocking syscalls never stop early,
/// and up to two steps late, or more if other programs are busy.
pub const CLOCK_STEP: u64 = 10;

pub const NO_CAPABILITY: u64 = u64::MAX;
pub const ACCEPT_CAPABILITY: u64 = 1 << 8;
pub const OWN_TABLE: u64 = u64::MAX;
pub const OWN_THREAD: u64 = u64::MAX;

/// How many handles a program has.
pub const HANDLES: usize = 1024;
pub const FRAME_SIZE: u64 = 4096;
/// How many frames a thread takes.
pub const THREAD_FRAMES: u64 = 4;
/// The same for a table of capabilities. Every other object but untyped memory takes one.
pub const TABLE_FRAMES: u64 = 8;

pub const MAX_LOG: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Error {
    UnknownSyscall = 1,
    /// The handle names no capability, or one of the wrong kind.
    BadHandle = 2,
    /// The capability doesn't allow this.
    MissingRight = 3,
    /// The program can't access that memory itself.
    BadAddress = 4,
    TooLong = 5,
    /// The server ended before it replied, or the object is gone.
    Disconnected = 6,
    /// There is no call to reply to. The caller may have ended.
    NoCaller = 7,
    /// The current caller must get its reply before the next call.
    ReplyPending = 8,
    /// The untyped memory hasn't enough left.
    OutOfMemory = 9,
    /// The table has no free handle.
    TableFull = 10,
    /// Something outside the untyped memory still uses a part of it, or the
    /// thread has already started.
    InUse = 11,
    /// The capability already has a badge.
    HasBadge = 12,
    /// The address needs one more page table first.
    NoPageTable = 13,
    AlreadyMapped = 14,
    /// An argument that makes no sense, or that the kernel keeps to itself.
    BadArgument = 15,
    TooManyThreads = 16,
    /// Nothing happened within the time limit.
    TimedOut = 17,
    /// This computer has none, or the kernel can't use it.
    NoDevice = 18,
    /// Not a mistake: [`RECV_OR_WAIT`] got bits instead of a call.
    Notified = 19,
}

impl Error {
    pub const fn from_code(code: u64) -> Option<Self> {
        Some(match code {
            1 => Self::UnknownSyscall,
            2 => Self::BadHandle,
            3 => Self::MissingRight,
            4 => Self::BadAddress,
            5 => Self::TooLong,
            6 => Self::Disconnected,
            7 => Self::NoCaller,
            8 => Self::ReplyPending,
            9 => Self::OutOfMemory,
            10 => Self::TableFull,
            11 => Self::InUse,
            12 => Self::HasBadge,
            13 => Self::NoPageTable,
            14 => Self::AlreadyMapped,
            15 => Self::BadArgument,
            16 => Self::TooManyThreads,
            17 => Self::TimedOut,
            18 => Self::NoDevice,
            19 => Self::Notified,
            _ => return None,
        })
    }
}

/// What a capability allows, as bits.
pub mod rights {
    pub const READ: u8 = 1 << 0;
    pub const WRITE: u8 = 1 << 1;
    pub const SEND: u8 = 1 << 2;
    pub const RECV: u8 = 1 << 3;
    pub const GRANT: u8 = 1 << 4;
    pub const ALL: u8 = 0x1f;
}

/// What [`RETYPE`] can make.
pub mod kind {
    pub const UNTYPED: u64 = 0;
    pub const FRAME: u64 = 1;
    pub const PAGE_TABLE: u64 = 2;
    pub const SPACE: u64 = 3;
    pub const CAPABILITIES: u64 = 4;
    pub const THREAD: u64 = 5;
    pub const ENDPOINT: u64 = 6;
    pub const NOTIFICATION: u64 = 7;
}

/// What programs may do with a mapped frame. Nothing is writable and executable.
pub mod access {
    pub const READ: u64 = 0;
    pub const READ_WRITE: u64 = 1;
    pub const EXECUTE: u64 = 2;
    /// Any use is a page fault. Only for pages that are mapped already.
    pub const NONE: u64 = 3;
}

/// How large a thread's share of the CPUs is, if there isn't enough for all. Each level
/// gets four times as much as the one below. Every thread gets some, and one that rarely
/// needs a CPU gets it right away, whatever its urgency is.
pub mod urgency {
    pub const BACKGROUND: u64 = 0;
    pub const NORMAL: u64 = 1;
    pub const HIGH: u64 = 2;
    pub const HIGHEST: u64 = 3;
}

pub mod state {
    pub const NOT_STARTED: u64 = 0;
    pub const RUNNING: u64 = 1;
    pub const EXITED: u64 = 2;
    pub const KILLED: u64 = 3;
}

/// The handles that the first program starts with. The upper half of its
/// argument is the number of untyped memory regions.
pub mod init {
    pub const LOG: u64 = 0;
    pub const SPACE: u64 = 1;
    pub const CAPABILITIES: u64 = 2;
    pub const PORTS: u64 = 3;
    pub const INTERRUPTS: u64 = 4;
    pub const SCREEN: u64 = 5;
    /// The registers of all devices.
    pub const REGISTERS: u64 = 6;
    /// Allows [`super::FRAME_ADDRESS`].
    pub const DMA: u64 = 7;
    /// Allows every [`super::urgency`], for [`super::SET_URGENCY`].
    pub const URGENCY: u64 = 8;
    /// Its argument has the number of regions in bits 32 to 47. After them come
    /// the files loaded with the kernel, and bits 48 to 63 say how many.
    pub const FIRST_REGION: u64 = 9;
}
