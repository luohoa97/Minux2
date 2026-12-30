#![no_std]
#![no_main]

mod apic;
mod bochs;
mod cpu;
mod gdt;
mod interrupts;
mod ipc;
mod kernel;
mod limine;
mod memory;
mod paging;
mod panic;
mod port;
mod process;
mod qemu;
mod selftest;
mod serial;
mod smp;
mod syscall;
mod thread;
mod timer;
mod trap;

use kernel::Files;
use thread::ExitStatus;

/// Entry point. Limine enters here in 64-bit mode with interrupts off, on a
/// 64 KiB stack.
#[unsafe(no_mangle)]
extern "C" fn kmain() -> ! {
    // If COM1 is broken there is nowhere to report it, so the exit code is the
    // only signal.
    if serial::init().is_err() {
        qemu::exit(qemu::ExitCode::Failure);
    }

    println!("Minux {}", abi::VERSION);
    assert!(
        limine::base_revision_supported(),
        "bootloader does not support the requested Limine base revision"
    );

    // SAFETY: this is the only call to each, in the order they need, and Limine
    // enters the kernel with interrupts off.
    let mut memory = unsafe {
        gdt::init(0);
        trap::init();
        trap::init_cpu(0);
        cpu::init();
        thread::init();
        smp::acquire();
        let mut memory = memory::init();
        apic::init(&mut memory);
        trap::accept_interrupts();
        timer::init();
        memory
    };
    smp::set_kernel_root(memory.space.root());
    thread::spawn(&mut memory, main_thread, 0).expect("starting the main thread");
    let boot = Boot {
        memory,
        programs: Programs::collect(),
        cmdline: limine::cmdline().map(Cmdline::copy),
        screen: limine::screen(),
    };
    // SAFETY: nothing else runs yet, so this is the only access.
    unsafe { (&raw mut BOOT).write(Some(boot)) };
    // SAFETY: the main thread is the only one so far.
    unsafe { thread::run_first() }
}

/// What the boot code hands to the main thread.
struct Boot {
    memory: memory::Memory,
    programs: Programs,
    cmdline: Option<Cmdline>,
    screen: Option<kernel::Screen>,
}

static mut BOOT: Option<Boot> = None;

/// A copy of the command line that outlives the bootloader's memory.
struct Cmdline {
    bytes: [u8; 64],
    length: usize,
}

impl Cmdline {
    fn copy(text: &str) -> Self {
        let mut bytes = [0; 64];
        assert!(text.len() <= bytes.len(), "kernel command line is too long");
        bytes[..text.len()].copy_from_slice(text.as_bytes());
        Self {
            bytes,
            length: text.len(),
        }
    }

    fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).expect("copied from a string")
    }
}

/// The files loaded with the kernel. Some are programs.
pub struct Programs(Files);

type Name = [u8; abi::FILE_NAME];

impl Programs {
    /// Copies the list out of the bootloader's memory. The files stay in place.
    fn collect() -> Self {
        let mut programs: Files = [const { None }; _];
        for (i, (name, file)) in limine::modules().enumerate() {
            assert!(i < programs.len(), "too many files to load with the kernel");
            let mut copy = Name::default();
            copy[..name.len()].copy_from_slice(name.as_bytes());
            programs[i] = Some((copy, file));
        }
        Self(programs)
    }

    pub fn get(&self, name: &str) -> &'static [u8] {
        let mut wanted = Name::default();
        wanted[..name.len()].copy_from_slice(name.as_bytes());
        let found = self.0.iter().flatten().find(|(name, _)| *name == wanted);
        found.unwrap_or_else(|| panic!("no program {name:?}")).1
    }
}

/// The first thread. It has its own stack, so the bootloader's memory is free.
extern "C" fn main_thread(_: usize) {
    let boot = &raw mut BOOT;
    // SAFETY: the boot code is done with this, and no other thread uses it.
    let boot = unsafe { (*boot).take() };
    let Boot {
        mut memory,
        programs,
        cmdline,
        screen,
    } = boot.expect("the boot code filled this in");
    // Before that memory is used again, because they wait in there.
    smp::start_others(&mut memory).expect("starting the other CPUs");
    // SAFETY: the boot stack is gone and the command line was copied. The
    // kernel asks the bootloader for nothing after this.
    unsafe { memory.reclaim_bootloader() };
    println!("{} MiB free", memory.frames.count_free() / 256);

    let options = || cmdline.iter().flat_map(|c| c.as_str().split(' '));
    let option = |key| options().find_map(|o| o.strip_prefix(key));
    if let Some(name) = option("test=") {
        selftest::run(name, &mut memory);
    }
    ipc::use_fast_path(options().all(|o| o != "slow-ipc"));
    if options().any(|o| o == "lock-times") {
        smp::measure_lock();
    }

    let file = programs.get(option("init=").unwrap_or("init"));
    let argument = option("argument=").map_or(0, |a| a.parse().expect("a number"));
    let init = process::start_init(memory, screen, programs.0, file, argument);
    let status = thread::wait_for_end(init);
    println!("the first program ended: {status:?}");
    println!("{} fast switches", ipc::fast_switches());
    if options().any(|o| o == "exit") {
        qemu::exit(match status {
            ExitStatus::Exited(0) => qemu::ExitCode::Success,
            _ => qemu::ExitCode::Failure,
        });
    }
    // Other programs may still run.
    loop {
        let _ = thread::block(thread::NEVER);
    }
}

/// Stops the CPU for good.
fn halt() -> ! {
    loop {
        // SAFETY: masking interrupts and halting touches no memory.
        unsafe { core::arch::asm!("cli", "hlt", options(nomem, nostack)) };
    }
}
