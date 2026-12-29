//! The parts of the Limine boot protocol the kernel uses.
//!
//! Limine finds these statics by their magic numbers and fills in the
//! responses before it enters the kernel.
//! <https://github.com/limine-bootloader/limine-protocol/blob/trunk/PROTOCOL.md>

use core::{
    ffi::{CStr, c_char},
    ptr,
    sync::atomic::{AtomicPtr, AtomicU64, Ordering},
};

const COMMON_MAGIC: [u64; 2] = [0xc7b1_dd30_df4c_8b88, 0x0a82_e883_a194_f07b];
/// From revision 5 on, Limine masks the local APIC input that the legacy
/// interrupt controller uses, and the kernel can't unmask it until it can map
/// the APIC's registers. Revision 4 leaves it as the firmware set it up.
const BASE_REVISION: u64 = 4;

#[used]
#[unsafe(link_section = ".limine_requests_start")]
static START_MARKER: [u64; 4] = [
    0xf6b8_f4b3_9de7_d1ae,
    0xfab9_1a69_40fc_b9cf,
    0x785c_6ed0_15d3_e316,
    0x181e_920a_7852_b9d9,
];

#[used]
#[unsafe(link_section = ".limine_requests_end")]
static END_MARKER: [u64; 2] = [0xadc0_e053_1bb1_0d03, 0x9572_709f_3176_4c62];

// Atomics, because the bootloader writes to these behind the compiler's back.
#[used]
#[unsafe(link_section = ".limine_requests")]
static REVISION_TAG: [AtomicU64; 3] = [
    AtomicU64::new(0xf956_2b2d_5c95_a6c8),
    AtomicU64::new(0x6a7b_3849_4453_6bdc),
    AtomicU64::new(BASE_REVISION),
];

#[repr(C)]
struct Request<T> {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<T>,
}

#[repr(C)]
struct CmdlineResponse {
    revision: u64,
    cmdline: *const c_char,
}

#[used]
#[unsafe(link_section = ".limine_requests")]
static CMDLINE: Request<CmdlineResponse> = Request {
    id: [
        COMMON_MAGIC[0],
        COMMON_MAGIC[1],
        0x4b16_1536_e598_651e,
        0xb390_ad4a_2f1f_303a,
    ],
    revision: 0,
    response: AtomicPtr::new(ptr::null_mut()),
};

/// Limine sets the tag's last word to 0 when it supports the revision.
pub fn base_revision_supported() -> bool {
    REVISION_TAG[2].load(Ordering::Relaxed) == 0
}

/// The kernel command line, if Limine passed one that is valid UTF-8.
///
/// It lives in bootloader-reclaimable memory, so nothing may keep it once the
/// kernel starts reusing that memory.
pub fn cmdline() -> Option<&'static str> {
    let response = CMDLINE.response.load(Ordering::Relaxed);
    // SAFETY: Limine leaves this null or points it at a valid response.
    let text = unsafe { response.as_ref() }?.cmdline;
    if text.is_null() {
        return None;
    }
    // SAFETY: the protocol guarantees a 0-terminated string.
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}
