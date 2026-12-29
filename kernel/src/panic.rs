use crate::{println, qemu};
use core::{
    panic::PanicInfo,
    sync::atomic::{AtomicBool, Ordering},
};

static PANICKING: AtomicBool = AtomicBool::new(false);

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // A panic while printing a panic would otherwise recurse forever.
    if !PANICKING.swap(true, Ordering::Relaxed) {
        println!("KERNEL PANIC: {info}");
    }
    qemu::exit(qemu::ExitCode::Failure)
}
