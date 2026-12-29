//! Random numbers that nobody can guess, from the CPU. Keys for encryption need these.

use core::arch::x86_64::{__cpuid, _rdrand64_step};

/// This CPU can't make any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unavailable;

/// A failure is rare, and more in a row mean that something is broken.
const TRIES: usize = 10;

fn next() -> Result<u64, Unavailable> {
    for _ in 0..TRIES {
        let mut number = 0;
        // SAFETY: `fill` checked that the CPU has the instruction.
        if unsafe { _rdrand64_step(&mut number) } == 1 {
            return Ok(number);
        }
    }
    Err(Unavailable)
}

/// Fills all of it. There is no weaker replacement: if this fails, do without.
pub fn fill(to: &mut [u8]) -> Result<(), Unavailable> {
    const RDRAND: u32 = 1 << 30;
    if __cpuid(1).ecx & RDRAND == 0 {
        return Err(Unavailable);
    }
    // Some broken CPUs always say the same, and claim that it's random.
    let mut last = next()?;
    for part in to.chunks_mut(8) {
        let number = next()?;
        if number == last {
            return Err(Unavailable);
        }
        part.copy_from_slice(&number.to_le_bytes()[..part.len()]);
        last = number;
    }
    Ok(())
}
