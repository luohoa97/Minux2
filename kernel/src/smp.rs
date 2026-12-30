//! More than one CPU.
//!
//! One lock covers the whole kernel. A CPU takes it when it enters the kernel, and
//! lets go when it leaves for a program or has nothing to do. So kernel code still
//! runs on one CPU at a time, with interrupts off, and only programs run in parallel.
//! The lock belongs to a CPU and not to a thread: when the kernel switches threads,
//! the next one carries on with it.
//!
//! CPUs without the lock still keep two things that the kernel may want back: cached
//! page table entries, and the thread that they run. Whoever has the lock can ask for
//! those and waits for the answer. A CPU answers from an interrupt, or while it waits
//! for the lock. It never waits for anything else, so this can't deadlock.

use crate::{
    apic, cpu, gdt, limine,
    memory::Memory,
    paging, println,
    thread::{self, SpawnError},
    timer, trap,
};
use core::{
    arch::{asm, naked_asm},
    hint,
    sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

/// Any others stay off.
pub const MAX_CPUS: usize = 16;

const NOBODY: usize = usize::MAX;
/// The CPU that has the lock.
static OWNER: AtomicUsize = AtomicUsize::new(NOBODY);

/// How many CPUs there are. Doesn't change after boot.
static COUNT: AtomicUsize = AtomicUsize::new(1);
/// The number of each one's APIC.
static APICS: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];

/// What a CPU has to do right away.
static REQUESTS: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(NOTHING) }; MAX_CPUS];
const NOTHING: u8 = 0;
/// Forget cached page table entries.
const FLUSH: u8 = 1;
/// Drop the thread it runs.
const LEAVE: u8 = 2;

/// Whether a CPU may have old entries for the kernel's half in its cache. It forgets
/// them when it gets the lock. That's soon enough, because the only thing that ever
/// changes there is the stacks of threads that aren't running.
static STALE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];

/// The page tables of the kernel alone.
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

/// How many CPUs left the bootloader's code.
static ARRIVED: AtomicU32 = AtomicU32::new(0);

/// The number of this CPU, from 0. Only works after [`gdt::init`].
pub fn this_cpu() -> usize {
    gdt::cpu()
}

pub fn count() -> usize {
    COUNT.load(Ordering::Relaxed)
}

pub fn kernel_root() -> u64 {
    KERNEL_ROOT.load(Ordering::Relaxed)
}

pub fn set_kernel_root(root: u64) {
    KERNEL_ROOT.store(root, Ordering::Relaxed);
}

/// Whether this CPU has the lock.
pub fn has_lock() -> bool {
    // No other CPU ever stores or removes this one's number.
    OWNER.load(Ordering::Relaxed) == this_cpu()
}

/// Every access to the kernel's state relies on this.
pub fn assert_locked() {
    const INTERRUPTS_ON: u64 = 1 << 9;
    let flags: u64;
    // SAFETY: reading the flags has no side effects.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    assert!(
        flags & INTERRUPTS_ON == 0,
        "kernel state used with interrupts on"
    );
    assert!(
        flags & cpu::ALIGNMENT_CHECK == 0,
        "the kernel could touch user pages"
    );
    assert!(has_lock(), "kernel state used without the lock");
}

/// Waits for the lock. Interrupts must be off. This doesn't return if another CPU
/// destroys the current thread meanwhile.
pub fn acquire() {
    let this = this_cpu();
    assert!(!has_lock(), "this CPU already has the lock");
    let start = MEASURING.load(Ordering::Relaxed).then(timer::cycles);
    let mut waited = false;
    while OWNER
        .compare_exchange_weak(NOBODY, this, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        waited = true;
        answer();
        hint::spin_loop();
    }
    if let Some(start) = start {
        TIMES[this].entered(start, waited);
    }
    if STALE[this].swap(false, Ordering::Relaxed) {
        flush();
    }
    thread::cpu_is_awake();
}

/// Lets other CPUs into the kernel. Afterwards, this one may only leave for a program,
/// or wait for an interrupt.
pub fn release() {
    assert_locked();
    thread::wake_cpus();
    if MEASURING.load(Ordering::Relaxed) {
        TIMES[this_cpu()].left();
    }
    OWNER.store(NOBODY, Ordering::Release);
}

/// Whether to count how long CPUs have the lock and wait for it. The kernel's option
/// `lock-times` turns this on.
static MEASURING: AtomicBool = AtomicBool::new(false);

/// What a CPU did with the lock since the last [`print_times`]. Only that CPU changes it, and
/// whoever prints it, which has the lock. All times are in [`timer::cycles`].
struct Times {
    /// When it got the lock, or 0 if it didn't have it since the start.
    since: AtomicU64,
    had: AtomicU64,
    waited: AtomicU64,
    longest_had: AtomicU64,
    longest_waited: AtomicU64,
    entries: AtomicU64,
    /// How many of these had to wait.
    waits: AtomicU64,
}

static TIMES: [Times; MAX_CPUS] = [const {
    Times {
        since: AtomicU64::new(0),
        had: AtomicU64::new(0),
        waited: AtomicU64::new(0),
        longest_had: AtomicU64::new(0),
        longest_waited: AtomicU64::new(0),
        entries: AtomicU64::new(0),
        waits: AtomicU64::new(0),
    }
}; MAX_CPUS];

impl Times {
    fn entered(&self, start: u64, waited: bool) {
        let now = timer::cycles();
        self.since.store(now, Ordering::Relaxed);
        self.entries.fetch_add(1, Ordering::Relaxed);
        if waited {
            let time = now.saturating_sub(start);
            self.waits.fetch_add(1, Ordering::Relaxed);
            self.waited.fetch_add(time, Ordering::Relaxed);
            self.longest_waited.fetch_max(time, Ordering::Relaxed);
        }
    }

    fn left(&self) {
        let since = self.since.swap(0, Ordering::Relaxed);
        if since != 0 {
            let time = timer::cycles().saturating_sub(since);
            self.had.fetch_add(time, Ordering::Relaxed);
            self.longest_had.fetch_max(time, Ordering::Relaxed);
        }
    }
}

pub fn measure_lock() {
    MEASURING.store(true, Ordering::Relaxed);
}

/// Prints how much time went into the lock since the last call, if someone wants to know.
pub fn print_times() {
    if !MEASURING.load(Ordering::Relaxed) {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(0);
    static LAST_IDLE: AtomicU64 = AtomicU64::new(0);
    let now = timer::cycles();
    let last = LAST.swap(now, Ordering::Relaxed);
    let idle = thread::idle_cycles();
    let last_idle = LAST_IDLE.swap(idle, Ordering::Relaxed);
    let sum = |value: fn(&Times) -> &AtomicU64| {
        let all = TIMES
            .iter()
            .map(|times| value(times).swap(0, Ordering::Relaxed));
        all.fold((0, 0), |(sum, most), time| (sum + time, time.max(most)))
    };
    let (had, _) = sum(|times| &times.had);
    let (waited, _) = sum(|times| &times.waited);
    let (_, longest_had) = sum(|times| &times.longest_had);
    let (_, longest_waited) = sum(|times| &times.longest_waited);
    let (entries, _) = sum(|times| &times.entries);
    let (waits, _) = sum(|times| &times.waits);
    if last == 0 {
        return;
    }
    let time = now - last;
    let all = time * count() as u64;
    let busy = all.saturating_sub(idle - last_idle);
    // In hundredths of a percent.
    let share = |part: u64, of: u64| {
        let share = u128::from(part) * 10_000 / u128::from(of.max(1));
        (share / 100, share % 100)
    };
    let (busy_share, had_share) = (share(busy, all), share(had, time));
    let waited_share = share(waited, busy);
    println!(
        "lock: CPUs busy {}.{:02}%, lock taken {}.{:02}%, waiting for it {}.{:02}% of the busy \
         time, {waits} of {entries} had to wait, longest wait {} us, longest use {} us",
        busy_share.0,
        busy_share.1,
        had_share.0,
        had_share.1,
        waited_share.0,
        waited_share.1,
        timer::microseconds(longest_waited),
        timer::microseconds(longest_had),
    );
}

/// Does what another CPU asked for. The caller must be outside of the kernel's lock.
pub fn answer() {
    let request = &REQUESTS[this_cpu()];
    match request.load(Ordering::Acquire) {
        NOTHING => {}
        FLUSH => {
            flush();
            request.store(NOTHING, Ordering::Release);
        }
        _ => {
            // SAFETY: the kernel's half is the same everywhere. Nothing on this stack
            // is needed again, since the thread is gone, and it doesn't hold the lock.
            unsafe {
                paging::activate(kernel_root());
                asm!(
                    "mov rsp, {}",
                    "call {}",
                    in(reg) thread::idle_stack(this_cpu()),
                    sym left,
                    options(noreturn),
                )
            }
        }
    }
}

/// Goes on from [`answer`] on this CPU's own stack. The thread's can go away now.
extern "C" fn left() -> ! {
    REQUESTS[this_cpu()].store(NOTHING, Ordering::Release);
    acquire();
    trap::finish_interrupt();
    thread::idle_loop()
}

/// Makes the CPU forget all cached page table entries.
pub fn flush() {
    // SAFETY: this activates the page tables that are active. None of the entries are
    // global, so they all go.
    unsafe {
        asm!("mov {0}, cr3", "mov cr3, {0}", out(reg) _, options(nostack, preserves_flags));
    }
}

/// Asks these CPUs for something, and waits until they have done it.
fn ask(cpus: impl Iterator<Item = usize> + Clone, what: u8) {
    assert_locked();
    let this = this_cpu();
    for cpu in cpus.clone() {
        assert!(cpu != this, "a CPU can't wait for itself");
        REQUESTS[cpu].store(what, Ordering::SeqCst);
        interrupt(cpu, trap::ATTENTION);
    }
    for cpu in cpus {
        while REQUESTS[cpu].load(Ordering::Acquire) != NOTHING {
            hint::spin_loop();
        }
    }
}

/// Makes other CPUs forget cached entries of the page tables they use.
pub fn flush_others(cpus: impl Iterator<Item = usize> + Clone) {
    ask(cpus, FLUSH);
}

/// Takes the current thread away from another CPU, which never touches it again.
pub fn make_leave(cpu: usize) {
    ask(core::iter::once(cpu), LEAVE);
}

/// Call this after removing something from the kernel's half of the address space.
pub fn kernel_unmapped() {
    let this = this_cpu();
    for cpu in (0..count()).filter(|cpu| *cpu != this) {
        STALE[cpu].store(true, Ordering::Relaxed);
    }
}

pub fn interrupt(cpu: usize, vector: u8) {
    apic::send(APICS[cpu].load(Ordering::Relaxed), vector);
}

/// Takes the other CPUs over from the bootloader. They wait for the lock then, so
/// nothing runs on them before this CPU lets go of it.
pub fn start_others(memory: &mut Memory) -> Result<(), SpawnError> {
    /// Far more than it takes, even on a busy computer.
    const PATIENCE: u64 = 20_000_000_000;
    assert_locked();
    thread::prepare_stacks(memory)?;
    thread::make_idle(memory, 0)?;
    if let Some(apic) = limine::first_apic() {
        APICS[0].store(apic, Ordering::Relaxed);
    }
    let mut count = 1;
    let mut started = 0;
    for info in limine::other_cpus() {
        // Even a CPU that isn't used must leave the bootloader's memory.
        let stack = if count < MAX_CPUS {
            thread::make_idle(memory, count)?;
            APICS[count].store(info.apic, Ordering::Relaxed);
            count += 1;
            let stack = thread::idle_stack(count - 1) - 24;
            // SAFETY: `make_idle` mapped the stack, and nothing uses it yet.
            unsafe { (stack as *mut u64).write(count as u64 - 1) };
            stack
        } else {
            0
        };
        info.start(enter, stack);
        started += 1;
    }
    COUNT.store(count, Ordering::Relaxed);
    let start = timer::cycles();
    while ARRIVED.load(Ordering::Acquire) != started {
        assert!(
            timer::cycles().wrapping_sub(start) < PATIENCE,
            "a CPU doesn't start"
        );
        hint::spin_loop();
    }
    println!("CPUs: {count}");
    Ok(())
}

/// Where the bootloader sends the other CPUs, with their information in `rdi`. It has
/// the address of a stack with the CPU's number on it, or 0 if this one isn't needed.
#[unsafe(naked)]
unsafe extern "C" fn enter() -> ! {
    naked_asm!(
        "mov rsi, [rdi + {argument}]",
        "mov rax, [rip + {root}]",
        "mov cr3, rax",
        "test rsi, rsi",
        "jz 2f",
        "mov rsp, rsi",
        "pop rdi",
        "call {main}",
        "2:",
        "lock inc dword ptr [rip + {arrived}]",
        "3:",
        "hlt", // interrupts are off, so this is for good
        "jmp 3b",
        argument = const limine::CPU_ARGUMENT,
        root = sym KERNEL_ROOT,
        main = sym other_main,
        arrived = sym ARRIVED,
    )
}

extern "C" fn other_main(cpu: usize) -> ! {
    // SAFETY: this is the only call on this CPU, in the order that these need. The
    // first one did what they share.
    unsafe {
        gdt::init(cpu);
        trap::init_cpu(cpu);
        cpu::init();
    }
    trap::accept_interrupts();
    ARRIVED.fetch_add(1, Ordering::Release);
    acquire();
    thread::idle_loop()
}
