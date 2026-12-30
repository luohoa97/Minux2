/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* For programs that write code while they run it, such as JavaScript engines. Memory is never
 * writable and executable for the same thread, but each thread can switch, as on Apple's
 * computers: it either writes such code or runs it, while the others go on. */

/* Addresses for code. Nothing can use them before `mprotect` allows it. With all three of
 * PROT_READ, PROT_WRITE and PROT_EXEC, which only works here, a thread can do what
 * `minux_jit_write` says. All else is as with memory from `mmap`. Returns null with ENOMEM, or
 * ENOSYS if Minux is too old for this. */
void *minux_jit_reserve(size_t size);

/* With 1, this thread can write to such memory from now on, but not run what is there. With 0,
 * it's the other way round, which is how each thread starts. Call minux_jit_reserve first. */
void minux_jit_write(int may_write);

#ifdef __cplusplus
}
#endif
