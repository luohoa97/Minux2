/* Handlers on a stack of their own, which Minux doesn't have: every thread says that it
 * already has one. */
#pragma once
#include_next <signal.h>
#ifndef SS_DISABLE
#define SA_ONSTACK 0
#define SS_ONSTACK 1
#define SS_DISABLE 2
#define MINSIGSTKSZ 2048
#define SIGSTKSZ 8192
typedef struct {
  void *ss_sp;
  int ss_flags;
  size_t ss_size;
} stack_t;
static inline int sigaltstack(const stack_t *stack, stack_t *old) {
  (void)stack;
  if (old) {
    old->ss_sp = 0;
    old->ss_flags = 0;
    old->ss_size = 0;
  }
  return 0;
}
#endif
#include <ucontext.h>
/* Nothing sends these. */
#define si_call_addr si_addr
#define si_syscall si_errno
#define si_arch si_errno
#ifndef SI_TIMER
#define SI_TIMER (-2)
#define SI_MESGQ (-3)
#define SI_ASYNCIO (-4)
#define SI_SIGIO (-5)
#define SI_TKILL (-6)
#endif
