#![no_std]
#![no_main]

mod cpu;
mod gdt;
mod ipc;
mod limine;
mod memory;
mod paging;
mod panic;
mod port;
mod process;
mod qemu;
mod selftest;
mod serial;
mod syscall;
mod thread;
mod timer;
mod trap;

use kcore::capability::{Capability, Object, Rights};

/// Entry point. Limine enters here in 64-bit mode with interrupts off, on a
/// 64 KiB stack.
#[unsafe(no_mangle)]
extern "C" fn kmain() -> ! {
    // If COM1 is broken there is nowhere to report it, so the exit code is the
    // only signal.
    if serial::init().is_err() {
        qemu::exit(qemu::ExitCode::Failure);
    }

    println!("Minux {}", env!("CARGO_PKG_VERSION"));
    assert!(
        limine::base_revision_supported(),
        "bootloader does not support the requested Limine base revision"
    );

    // SAFETY: this is the only call to each, in the order they need, and Limine
    // enters the kernel with interrupts off.
    let mut memory = unsafe {
        gdt::init();
        trap::init();
        cpu::init();
        let mut memory = memory::init();
        timer::init(&mut memory);
        memory
    };
    thread::spawn(&mut memory, main_thread, 0).expect("starting the main thread");
    let root = memory.space.root();
    let boot = Boot {
        memory,
        programs: Programs::collect(),
        cmdline: limine::cmdline().map(Cmdline::copy),
    };
    // SAFETY: nothing else runs yet, so this is the only access.
    unsafe { (&raw mut BOOT).write(Some(boot)) };
    // SAFETY: the main thread is the only one so far.
    unsafe { thread::run_first(root) }
}

/// What the boot code hands to the main thread.
struct Boot {
    memory: memory::Memory,
    programs: Programs,
    cmdline: Option<Cmdline>,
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

/// The program files loaded with the kernel.
pub struct Programs([Option<(Name, &'static [u8])>; 8]);

type Name = [u8; 16];

impl Programs {
    /// Copies the list out of the bootloader's memory. The files stay in place.
    fn collect() -> Self {
        let mut programs = [None; 8];
        for (i, (name, file)) in limine::modules().enumerate() {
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
    } = boot.expect("the boot code filled this in");
    // SAFETY: the boot stack is gone and the command line was copied. The
    // kernel asks the bootloader for nothing after this.
    unsafe { memory.reclaim_bootloader() };
    println!("{} MiB free", memory.frames.count_free() / 256);

    if let Some(name) = cmdline
        .as_ref()
        .and_then(|c| c.as_str().strip_prefix("test="))
    {
        selftest::run(name, &mut memory, &programs);
    }

    let log = Capability {
        object: Object::Log,
        rights: Rights::WRITE,
        badge: 0,
    };
    let hello = process::start(&mut memory, programs.get("hello"), 0, &[log]);
    let status = thread::wait(&mut memory, hello.expect("starting hello"));
    println!("hello ended: {status:?}");

    // A server that adds numbers, and a client that asks it to.
    let endpoint = ipc::create_endpoint().expect("creating an endpoint");
    let endpoint = |rights, badge| Capability {
        object: Object::Endpoint(endpoint),
        rights,
        badge,
    };
    let file = programs.get("adder");
    let server = process::start(&mut memory, file, 0, &[log, endpoint(Rights::RECV, 0)]);
    let client = process::start(&mut memory, file, 1, &[log, endpoint(Rights::SEND, 7)]);
    for program in [client, server] {
        let status = thread::wait(&mut memory, program.expect("starting adder"));
        println!("adder ended: {status:?}");
    }

    println!("nothing left to do, idling");
    loop {
        thread::idle();
    }
}

/// Stops the CPU for good.
fn halt() -> ! {
    loop {
        // SAFETY: masking interrupts and halting touches no memory.
        unsafe { core::arch::asm!("cli", "hlt", options(nomem, nostack)) };
    }
}
