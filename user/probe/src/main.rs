//! Misbehaves on request, so the `tests` program can check that the kernel copes.

#![no_std]
#![no_main]

use abi::Error;
use core::arch::asm;
use rt::{Log, syscall};

rt::entry!(main);

const UNMAPPED: u64 = 0x1234_5000;
const KERNEL: u64 = 0xffff_ffff_8000_0000;
const NON_CANONICAL: u64 = 0x8000_0000_0000_0000;

/// The alignment check flag, which turns SMAP off in the kernel.
const AC: i32 = 1 << 18;

/// Arguments from here up ask for [`keep_sse_state`], with the rest as a seed.
const SSE: usize = 100;
/// And from here up for [`keep_thread_pointer`].
const THREAD_POINTER: usize = 200;

fn main(what: usize) -> u64 {
    // SAFETY: not sound, on purpose. Each of these must end the program, or
    // else leave its state as it was.
    unsafe {
        match what {
            0 => return 7,
            1 => asm!("mov {0}, [{0}]", inout(reg) KERNEL => _),
            2 => asm!("mov byte ptr [{}], 0", in(reg) main as fn(usize) -> u64),
            3 => asm!("jmp rsp"),
            4 => asm!("cli"),
            // The kernel checks by itself that it starts without the AC flag.
            5 => asm!("pushfq", "or qword ptr [rsp], {ac}", "popfq", "ud2", ac = const AC),
            6 => asm!("int 32"), // the timer's vector
            7 => asm!("in al, 0x60", out("al") _),
            8 => asm!("xor edx, edx", "div edx", out("eax") _, out("edx") _),
            9 => return bad_syscalls(),
            10 => asm!("pushfq", "or qword ptr [rsp], {ac}", "popfq", "2:", "pause", "jmp 2b",
                       ac = const AC),
            11 => asm!("2:", "push 0", "jmp 2b"),
            // The kernel must not touch this stack pointer.
            12 => asm!("mov rsp, {}", "mov eax, {number}", "syscall", "push 0",
                       in(reg) NON_CANONICAL, number = const abi::YIELD, options(noreturn)),
            13 => return odd_flags(),
            14 => return log_without_capability(),
            15 => asm!("rdmsr", in("ecx") 0x1b, out("eax") _, out("edx") _),
            16 => return u64::from(Log(0).write("hello from userspace\n").is_err()),
            17 => asm!("mov {}, fs:[0]", out(reg) _),
            18 => asm!("mov byte ptr [{}], 0", in(reg) rt::loader::WINDOW),
            THREAD_POINTER.. => return keep_thread_pointer(what as u64),
            SSE.. => return keep_sse_state(what as u64),
            _ => {}
        }
    }
    1
}

fn bad_syscalls() -> u64 {
    let log = Log(0);
    let text = "x".as_ptr() as u64;
    let cases = [
        (u64::MAX, [0, 0, 0], Error::UnknownSyscall),
        (0x1_0000_0000 + abi::EXIT, [0, 0, 0], Error::UnknownSyscall),
        (abi::LOG, [1, text, 1], Error::BadHandle),
        (abi::LOG, [u64::MAX, text, 1], Error::BadHandle),
        (abi::LOG, [0, UNMAPPED, 1], Error::BadAddress),
        (abi::LOG, [0, KERNEL, 1], Error::BadAddress),
        (abi::LOG, [0, NON_CANONICAL, 1], Error::BadAddress),
        (abi::LOG, [0, u64::MAX, 2], Error::BadAddress),
        (abi::LOG, [0, text, abi::MAX_LOG as u64 + 1], Error::TooLong),
        (abi::LOG, [0, text, u64::MAX], Error::TooLong),
    ];
    for (i, (number, [a, b, c], error)) in cases.into_iter().enumerate() {
        // SAFETY: each of these must fail and change nothing.
        if unsafe { syscall(number, [a, b, c, 0, 0, 0]) } != Err(error) {
            return 10 + i as u64;
        }
    }
    // The good case still works, also with no text at all.
    match (log.write(""), log.write("bad syscalls were refused\n")) {
        (Ok(()), Ok(())) => 0,
        _ => 1,
    }
}

/// Makes a syscall with flags set that would trip up a careless kernel, and
/// checks that they and the registers survive.
fn odd_flags() -> u64 {
    const DIRECTION: u64 = 1 << 10;
    const NESTED: u64 = 1 << 14;
    const ALIGNMENT: u64 = 1 << 18;
    const ODD: u64 = DIRECTION | NESTED | ALIGNMENT;
    let flags: u64;
    let kept: u64;
    // SAFETY: the flags are cleared again before Rust code runs.
    unsafe {
        asm!(
            "push {odd}",
            "popfq",
            "syscall",
            "pushfq",
            "pop {flags}",
            "push 2",
            "popfq",
            odd = in(reg) ODD | 2,
            flags = out(reg) flags,
            inout("rax") abi::YIELD => _,
            inout("rdx") 0x1234_u64 => kept,
            out("rcx") _,
            out("r11") _,
        );
    }
    u64::from(flags & ODD != ODD || kept != 0x1234)
}

fn log_without_capability() -> u64 {
    u64::from(Log(0).write("x") != Err(Error::BadHandle))
}

/// Fills the SSE and x87 registers from the seed, lets other threads run, and
/// checks them, again and again.
fn keep_sse_state(seed: u64) -> u64 {
    for round in 0..200 {
        let seed = seed << 32 | round;
        let wrong: u64;
        // SAFETY: Rust code for this target never uses these registers.
        unsafe {
            asm!(
                // A rounding mode of its own, in the SSE and x87 control words.
                "push {control}",
                "ldmxcsr [rsp]",
                "fninit",
                "push {seed}",
                "fild qword ptr [rsp]",
                "movq xmm0, {seed}",
                "punpcklqdq xmm0, xmm0",
                "movdqa xmm1, xmm0", "movdqa xmm2, xmm0", "movdqa xmm3, xmm0",
                "movdqa xmm4, xmm0", "movdqa xmm5, xmm0", "movdqa xmm6, xmm0",
                "movdqa xmm7, xmm0", "movdqa xmm8, xmm0", "movdqa xmm9, xmm0",
                "movdqa xmm10, xmm0", "movdqa xmm11, xmm0", "movdqa xmm12, xmm0",
                "movdqa xmm13, xmm0", "movdqa xmm14, xmm0", "movdqa xmm15, xmm0",
                // Half the rounds yield. The others wait to be preempted.
                "test {seed}, 1",
                "jz 2f",
                "mov eax, {number}",
                "syscall",
                "jmp 3f",
                "2:",
                "mov ecx, 100000",
                "4:", "dec ecx", "jnz 4b",
                "3:",
                // Collect every difference in xmm0.
                "movq xmm0, {seed}",
                "punpcklqdq xmm0, xmm0",
                "pxor xmm1, xmm0", "pxor xmm2, xmm0", "pxor xmm3, xmm0",
                "pxor xmm4, xmm0", "pxor xmm5, xmm0", "pxor xmm6, xmm0",
                "pxor xmm7, xmm0", "pxor xmm8, xmm0", "pxor xmm9, xmm0",
                "pxor xmm10, xmm0", "pxor xmm11, xmm0", "pxor xmm12, xmm0",
                "pxor xmm13, xmm0", "pxor xmm14, xmm0", "pxor xmm15, xmm0",
                "pxor xmm0, xmm0",
                "por xmm0, xmm1", "por xmm0, xmm2", "por xmm0, xmm3",
                "por xmm0, xmm4", "por xmm0, xmm5", "por xmm0, xmm6",
                "por xmm0, xmm7", "por xmm0, xmm8", "por xmm0, xmm9",
                "por xmm0, xmm10", "por xmm0, xmm11", "por xmm0, xmm12",
                "por xmm0, xmm13", "por xmm0, xmm14", "por xmm0, xmm15",
                "movq {wrong}, xmm0",
                "psrldq xmm0, 8",
                "movq {other}, xmm0",
                "or {wrong}, {other}",
                "fistp qword ptr [rsp]",
                "pop {other}",
                "xor {other}, {seed}",
                "or {wrong}, {other}",
                "stmxcsr [rsp]",
                "pop {other}",
                "xor {other:e}, {control:e}",
                "or {wrong}, {other}",
                seed = in(reg) seed,
                control = in(reg) 0x1f80 | (seed >> 32 & 3) << 13,
                wrong = out(reg) wrong,
                other = out(reg) _,
                number = const abi::YIELD,
                out("rax") _,
                out("rcx") _,
                out("r11") _,
            );
        }
        if wrong != 0 {
            return 1;
        }
    }
    0
}

/// Reads its own memory through `fs` while other threads do the same.
fn keep_thread_pointer(seed: u64) -> u64 {
    let set = |address: u64| {
        // SAFETY: this program doesn't use `fs` for anything else.
        unsafe { syscall(abi::SET_THREAD_POINTER, [address, 0, 0, 0, 0, 0]) }.map(|_| ())
    };
    let read = || {
        let value: u64;
        // SAFETY: `fs` points to `mine` whenever this is called.
        unsafe { asm!("mov {}, fs:[0]", out(reg) value) };
        value
    };
    for bad in [NON_CANONICAL, KERNEL, 0x8000_0000_0000] {
        if set(bad) != Err(Error::BadArgument) {
            return 1;
        }
    }
    let mine = core::hint::black_box([seed]);
    if set(mine.as_ptr() as u64).is_err() || read() != seed {
        return 2;
    }
    for round in 0..200 {
        if round % 2 == 0 {
            rt::yield_now();
        } else {
            // Long enough to get interrupted now and then.
            // `spin_loop` would take QEMU a hundred times as long.
            for i in 0..1_000_000 {
                core::hint::black_box(i);
            }
        }
        if read() != seed {
            return 3;
        }
    }
    0
}
