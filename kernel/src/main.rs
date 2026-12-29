#![no_std]
#![no_main]

mod gdt;
mod limine;
mod memory;
mod paging;
mod panic;
mod port;
mod qemu;
mod selftest;
mod serial;
mod timer;
mod trap;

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
        let mut memory = memory::init();
        timer::init(&mut memory);
        memory
    };

    if let Some(name) = limine::cmdline().and_then(|c| c.strip_prefix("test=")) {
        selftest::run(name, &mut memory);
    }

    while timer::ticks() < timer::TICKS_PER_SECOND {
        trap::wait_for_interrupt();
    }
    println!("the timer has ticked {} times, idling", timer::ticks());
    loop {
        trap::wait_for_interrupt();
    }
}

/// Stops the CPU for good.
fn halt() -> ! {
    loop {
        // SAFETY: masking interrupts and halting touches no memory.
        unsafe { core::arch::asm!("cli", "hlt", options(nomem, nostack)) };
    }
}
