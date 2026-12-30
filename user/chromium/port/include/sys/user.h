/* The registers of a stopped program, as Linux gives them to debuggers. */
#pragma once
#include <stdint.h>
struct user_fpregs_struct {
    uint16_t cwd, swd, ftw, fop;
    uint64_t rip, rdp;
    uint32_t mxcsr, mxcr_mask, st_space[32], xmm_space[64], padding[24];
};
struct user_regs_struct {
    unsigned long r15, r14, r13, r12, rbp, rbx, r11, r10, r9, r8, rax, rcx, rdx, rsi, rdi;
    unsigned long orig_rax, rip, cs, eflags, rsp, ss, fs_base, gs_base, ds, es, fs, gs;
};
