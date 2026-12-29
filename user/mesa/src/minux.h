/* What Mesa asks Linux for without a header of the C library. Every file starts with this. */
#pragma once

#if defined(__linux__) && !defined(__ASSEMBLER__)
/* It only wants to give a thread a lower priority, which can fail. */
#define SYS_gettid 186
/* Whether two descriptors are the same open file. */
#define SYS_kcmp 312
#ifdef __cplusplus
extern "C"
#endif
long syscall(long number, ...);
/* Only for statistics that nobody can turn on here. */
#define pthread_getcpuclockid(thread, clock) (*(clock) = CLOCK_MONOTONIC)
#endif
