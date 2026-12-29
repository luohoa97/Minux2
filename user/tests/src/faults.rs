//! Pages whose access changes, and threads that handle their own page faults.

use crate::{LOG, Tests, check, ok};
use abi::{Error, FRAME_SIZE, access, init, kind, rights};
use core::{
    arch::{asm, naked_asm},
    cell::UnsafeCell,
    mem::transmute,
    sync::atomic::{AtomicU64, Ordering::SeqCst},
};
use rt::{
    Notification,
    loader::{WINDOW, write_shared},
    object::{
        Status, copy, delete, make, make_region, map, move_pages, protect, reset, status, unmap,
        unmap_pages, watch,
    },
    syscall,
};

/// Bits of the CPU's error code.
const MAPPED: u64 = 1;
const WRITE: u64 = 2;
const PROGRAM: u64 = 4;
const EXECUTE: u64 = 16;

/// These have page tables, since they are next to the window that loading programs uses.
const PAGES: u64 = WINDOW + 8 * FRAME_SIZE;
const TO: u64 = WINDOW + 16 * FRAME_SIZE;
/// There are no page tables here.
const FAR: u64 = 0x40_0000_0000;

#[repr(align(16))]
struct Stack(UnsafeCell<[u8; 8192]>);
// SAFETY: each is only used by one thread.
unsafe impl Sync for Stack {}
impl Stack {
    const NEW: Self = Self(UnsafeCell::new([0; 8192]));
    fn end(&self) -> u64 {
        self.0.get() as u64 + 8192
    }
}
static HANDLER: Stack = Stack::NEW;

/// What to do about the next fault: an access for the page, or one of these.
static PLAN: AtomicU64 = AtomicU64::new(0);
const GIVE_UP: u64 = 10;
const FAULT_AGAIN: u64 = 11;

/// What the last fault said.
static COUNT: AtomicU64 = AtomicU64::new(0);
static ADDRESS: AtomicU64 = AtomicU64::new(0);
static ERROR: AtomicU64 = AtomicU64::new(0);

/// Where faults go. This keeps the registers that the kernel doesn't.
#[unsafe(naked)]
extern "C" fn on_fault() -> ! {
    naked_asm!(
        "sub rsp, 512",
        "fxsave64 [rsp]",
        "call {handle}",
        "fxrstor64 [rsp]",
        "mov rdi, rax",
        "mov eax, {done}",
        "syscall",
        "ud2",
        handle = sym handle,
        done = const abi::FAULT_DONE,
    )
}

extern "C" fn handle(address: u64, error: u64) -> u64 {
    COUNT.fetch_add(1, SeqCst);
    ADDRESS.store(address, SeqCst);
    ERROR.store(error, SeqCst);
    // SAFETY: this clears registers that the function may change anyway.
    unsafe { asm!("xorps xmm0, xmm0", "xorps xmm7, xmm7", out("xmm0") _, out("xmm7") _) };
    match PLAN.load(SeqCst) {
        GIVE_UP => 1,
        FAULT_AGAIN => {
            // SAFETY: nothing is there, so this ends the thread.
            unsafe { (FAR as *const u8).read_volatile() };
            0
        }
        access => {
            let page = address & !(FRAME_SIZE - 1);
            // SAFETY: only the code that faulted uses the page.
            u64::from(unsafe { protect(init::SPACE, page, 1, access) }.is_err())
        }
    }
}

fn set_handler(entry: u64, stack: u64) -> Result<(), Error> {
    // SAFETY: the handler has a stack of its own.
    unsafe { syscall(abi::ON_FAULT, [entry, stack, 0, 0, 0, 0]) }.map(|_| ())
}

fn change(address: u64, count: u64, access: u64) -> Result<(), Error> {
    // SAFETY: these tests only use such pages through raw pointers.
    unsafe { protect(init::SPACE, address, count, access) }
}

fn move_to(from: u64, to: u64, count: u64, access: u64) -> Result<(), Error> {
    // SAFETY: as above.
    unsafe { move_pages(init::SPACE, from, to, count, access) }
}

/// Runs `f`, which must fault once, and is then allowed this access.
#[track_caller]
fn faults_once<T>(address: u64, error: u64, access: u64, f: impl FnOnce() -> T) -> T {
    COUNT.store(0, SeqCst);
    PLAN.store(access, SeqCst);
    let result = f();
    check(COUNT.load(SeqCst), 1);
    check(ADDRESS.load(SeqCst), address);
    check(ERROR.load(SeqCst), error);
    result
}

fn read(address: u64) -> u8 {
    // SAFETY: the page is mapped by the time that this goes on.
    unsafe { (address as *const u8).read_volatile() }
}

fn write(address: u64, value: u8) {
    // SAFETY: as above.
    unsafe { (address as *mut u8).write_volatile(value) };
}

pub fn page_faults(t: &mut Tests) {
    rules();
    ok(set_handler(on_fault as *const () as u64, HANDLER.end()));
    changing(t);
    moving(t);
    registers(t);
    ending(t);
}

/// What the new syscalls refuse.
fn rules() {
    let done = |how| {
        // SAFETY: there is no fault to go on from.
        unsafe { syscall(abi::FAULT_DONE, [how, 0, 0, 0, 0, 0]) }.map(|_| ())
    };
    for how in [0, 1, 2] {
        check(done(how), Err(Error::BadArgument));
    }
    for bad in [0x8000_0000_0000, 0xffff_ffff_8000_0000, 1 << 63] {
        check(set_handler(bad, HANDLER.end()), Err(Error::BadArgument));
        check(set_handler(0x40_0000, bad), Err(Error::BadArgument));
    }
    for (address, count) in [
        (PAGES, 0),
        (PAGES, abi::MOST_PAGES + 1),
        (PAGES, u64::MAX),
        (PAGES + 1, 1),
        (0x7fff_ffff_f000, 2),
        (u64::MAX - FRAME_SIZE + 1, 2),
        (0xffff_8000_0000_0000, 1),
    ] {
        let bad = Err(Error::BadArgument);
        check(change(address, count, access::READ), bad);
        check(move_to(address, TO, count, access::READ), bad);
        // SAFETY: this must fail.
        let result = unsafe { syscall(abi::UNMAP, [init::SPACE, address, count, 0, 0, 0]) };
        check(result.map(|_| ()), bad);
    }
    check(change(PAGES, 1, 4), Err(Error::BadArgument));
    let read_only = ok(copy(init::SPACE, rights::READ, 0));
    // SAFETY: these must fail.
    unsafe {
        let error = protect(read_only, PAGES, 1, access::READ);
        check(error, Err(Error::MissingRight));
        let error = move_pages(read_only, PAGES, TO, 1, access::READ);
        check(error, Err(Error::MissingRight));
    }
    ok(delete(read_only));
}

/// Pages allow what they should, and nobody gets more rights than they had.
fn changing(t: &mut Tests) {
    let frame = ok(make(t.memory, kind::FRAME));
    let place = |frame, access| {
        // SAFETY: nothing uses the page.
        ok(unsafe { map(init::SPACE, frame, PAGES, access) });
    };
    let remove = || {
        // SAFETY: as above.
        ok(unsafe { unmap(init::SPACE, PAGES) });
    };
    place(frame, access::READ_WRITE);
    write(PAGES, 1);

    ok(change(PAGES, 1, access::READ));
    check(read(PAGES), 1);
    let error = MAPPED | WRITE | PROGRAM;
    faults_once(PAGES + 5, error, access::READ_WRITE, || write(PAGES + 5, 2));
    check(read(PAGES + 5), 2);

    ok(change(PAGES, 1, access::NONE));
    // The kernel doesn't read it for the program either.
    // SAFETY: it only reads.
    let result = unsafe { syscall(abi::LOG, [LOG.0, PAGES, 1, 0, 0, 0]) };
    check(result.map(|_| ()), Err(Error::BadAddress));
    let error = MAPPED | PROGRAM;
    let value = faults_once(PAGES + 5, error, access::READ, || read(PAGES + 5));
    check(value, 2);

    // A compiler that runs what it wrote, but never both at once.
    const RETURN_7: [u8; 6] = [0xb8, 7, 0, 0, 0, 0xc3];
    ok(write_shared(init::SPACE, frame, &RETURN_7));
    // SAFETY: that's a function, and it's there once it can run.
    let function = unsafe { transmute::<*const u8, extern "C" fn() -> u32>(PAGES as *const u8) };
    ok(change(PAGES, 1, access::READ_WRITE));
    let error = MAPPED | PROGRAM | EXECUTE;
    check(faults_once(PAGES, error, access::EXECUTE, function), 7);
    let error = MAPPED | WRITE | PROGRAM;
    faults_once(PAGES + 1, error, access::READ_WRITE, || write(PAGES + 1, 8));
    ok(change(PAGES, 1, access::EXECUTE));
    check(function(), 8);
    remove();

    // It counts what the capability allowed when the page was mapped.
    place(frame, access::READ);
    ok(change(PAGES, 1, access::READ_WRITE));
    write(PAGES, 3);
    remove();
    let read_only = ok(copy(frame, rights::READ, 0));
    place(read_only, access::READ);
    for now in [access::READ, access::NONE, access::EXECUTE] {
        ok(change(PAGES, 1, now));
        let error = change(PAGES, 1, access::READ_WRITE);
        check(error, Err(Error::MissingRight));
        let error = move_to(PAGES, TO, 1, access::READ_WRITE);
        check(error, Err(Error::MissingRight));
    }
    // Moving it there and back doesn't change that.
    ok(move_to(PAGES, TO, 1, access::READ));
    let error = change(TO, 1, access::READ_WRITE);
    check(error, Err(Error::MissingRight));
    ok(move_to(TO, PAGES, 1, access::READ));

    // One page that can't be changed keeps the others from it. Gaps don't matter.
    let other = ok(make(t.memory, kind::FRAME));
    let second = PAGES + 2 * FRAME_SIZE;
    // SAFETY: nothing uses that page.
    ok(unsafe { map(init::SPACE, other, second, access::READ_WRITE) });
    ok(change(PAGES, 3, access::READ));
    let error = change(PAGES, 3, access::READ_WRITE);
    check(error, Err(Error::MissingRight));
    let error = MAPPED | WRITE | PROGRAM;
    faults_once(second, error, access::READ_WRITE, || write(second, 1));
    // Taking pages away stops at the gap.
    // SAFETY: nothing uses them.
    let result = unsafe { unmap_pages(init::SPACE, PAGES, 3) };
    check(result, Err(Error::BadArgument));
    check(read(second), 1);
    // SAFETY: as above.
    ok(unsafe { unmap(init::SPACE, second) });
    let error = unsafe { unmap(init::SPACE, PAGES) };
    check(error, Err(Error::BadArgument));
    for handle in [read_only, frame, other] {
        ok(delete(handle));
    }
}

/// Pages go somewhere else with what is in them, even if nothing names them any more.
fn moving(t: &mut Tests) {
    const COUNT: u64 = 4;
    let region = ok(make_region(t.memory, COUNT + 1));
    let page = |start, i| start + i * FRAME_SIZE;
    for i in 0..COUNT {
        let frame = ok(make(region, kind::FRAME));
        // SAFETY: nothing uses the page.
        ok(unsafe { map(init::SPACE, frame, page(PAGES, i), access::READ_WRITE) });
        ok(delete(frame));
        write(page(PAGES, i), i as u8 + 1);
    }
    check(
        move_to(PAGES, FAR, 1, access::READ),
        Err(Error::NoPageTable),
    );
    // Onto each other, and with a gap at the end.
    for to in [PAGES, PAGES + FRAME_SIZE] {
        let error = move_to(PAGES, to, COUNT, access::READ);
        check(error, Err(Error::AlreadyMapped));
    }
    let error = move_to(PAGES, TO, COUNT + 1, access::READ);
    check(error, Err(Error::BadArgument));
    // None of that moved anything.
    for i in 0..COUNT {
        check(read(page(PAGES, i)), i as u8 + 1);
    }
    ok(move_to(PAGES, TO, COUNT, access::READ));
    for i in 0..COUNT {
        check(read(page(TO, i)), i as u8 + 1);
    }
    let error = change(PAGES, COUNT, access::READ);
    check(error, Ok(()));
    let error = move_to(PAGES, TO, 1, access::READ);
    check(error, Err(Error::BadArgument));
    // They still count as used, exactly once.
    check(reset(region), Err(Error::InUse));
    // SAFETY: nothing uses them.
    ok(unsafe { unmap_pages(init::SPACE, TO, COUNT) });
    ok(reset(region));
    ok(delete(region));
}

/// The code that faulted notices nothing.
fn registers(t: &mut Tests) {
    let frame = ok(make(t.memory, kind::FRAME));
    // SAFETY: nothing uses the page.
    ok(unsafe { map(init::SPACE, frame, PAGES, access::READ) });
    let wrong: u64;
    let (xmm0, xmm7): (u64, u64);
    COUNT.store(0, SeqCst);
    PLAN.store(access::READ_WRITE, SeqCst);
    // SAFETY: this only writes to that page. `rbx` and `rbp` are put back.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            "mov eax, 1",
            "mov ebx, 2",
            "mov ecx, 3",
            "mov edx, 4",
            "mov esi, 5",
            "mov ebp, 6",
            "mov r8d, 8",
            "mov r9d, 9",
            "mov r10d, 10",
            "mov r11d, 11",
            "mov r12d, 12",
            "mov r13d, 13",
            "mov r14d, 14",
            "mov r15d, 15",
            "movq xmm0, rdi",
            "movq xmm7, r15",
            "stc",
            "mov [rdi], r9",
            // The flags too.
            "sbb rax, 0", // 0 if carry survived
            "sub rbx, 2",
            "or rax, rbx",
            "sub rcx, 3",
            "or rax, rcx",
            "sub rdx, 4",
            "or rax, rdx",
            "sub rsi, 5",
            "or rax, rsi",
            "sub rbp, 6",
            "or rax, rbp",
            "sub r8, 8",
            "or rax, r8",
            "sub r9, [rdi]",
            "or rax, r9",
            "sub r10, 10",
            "or rax, r10",
            "sub r11, 11",
            "or rax, r11",
            "sub r12, 12",
            "or rax, r12",
            "sub r13, 13",
            "or rax, r13",
            "sub r14, 14",
            "or rax, r14",
            "sub r15, 15",
            "or rax, r15",
            "pop rbp",
            "pop rbx",
            "movq rcx, xmm0",
            "movq rdx, xmm7",
            in("rdi") PAGES,
            out("rax") wrong,
            out("rcx") xmm0,
            out("rdx") xmm7,
            out("rsi") _,
            out("r8") _, out("r9") _, out("r10") _, out("r11") _,
            out("r12") _, out("r13") _, out("r14") _, out("r15") _,
            out("xmm0") _, out("xmm7") _,
        );
    }
    check(wrong, 0);
    check([xmm0, xmm7], [PAGES, 15]);
    check(COUNT.load(SeqCst), 1);
    // SAFETY: nothing uses it any more.
    ok(unsafe { unmap(init::SPACE, PAGES) });
    ok(delete(frame));
}

/// Threads end if they can't handle a fault, and the status says which one it was.
fn ending(t: &mut Tests) {
    static STACK: Stack = Stack::NEW;
    static HANDLER: Stack = Stack::NEW;
    const NO_HANDLER: u64 = 100;
    const TOOK_IT_BACK: u64 = 101;
    const BAD_STACK: u64 = 102;
    const PLACE: u64 = PAGES + 0x123;

    extern "C" fn thread(what: u64) -> ! {
        let entry = on_fault as *const () as u64;
        let result = match what {
            // Handlers are for one thread. The one of the first doesn't count here.
            NO_HANDLER => Ok(()),
            TOOK_IT_BACK => set_handler(entry, HANDLER.end()).and_then(|()| set_handler(0, 0)),
            BAD_STACK => set_handler(entry, FAR),
            _ => set_handler(entry, HANDLER.end()),
        };
        if result.is_ok() {
            read(PLACE);
        }
        rt::exit(1)
    }

    for (what, address) in [
        (NO_HANDLER, PLACE),
        (TOOK_IT_BACK, PLACE),
        (GIVE_UP, PLACE),
        (FAULT_AGAIN, FAR),
        // Where the handler keeps registers first.
        (BAD_STACK, FAR - 512),
    ] {
        PLAN.store(what, SeqCst);
        let region = ok(make_region(t.memory, 32));
        let handle = ok(make(region, kind::THREAD));
        ok(watch(handle, t.ended));
        let entry = thread as *const () as u64;
        let arguments = [
            handle,
            init::SPACE,
            abi::OWN_TABLE,
            entry,
            STACK.end() - 8,
            what,
        ];
        // SAFETY: the function only uses its own stacks.
        ok(unsafe { syscall(abi::START, arguments) });
        ok(Notification(t.events).wait());
        let Status::Killed {
            vector: 14,
            address: got,
            ..
        } = ok(status(handle))
        else {
            crate::fail(format_args!("{what} didn't end the thread"));
        };
        check(got, address);
        ok(reset(region));
        ok(delete(handle));
        ok(delete(region));
    }
}
