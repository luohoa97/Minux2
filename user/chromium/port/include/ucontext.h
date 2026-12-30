/* The registers of an interrupted thread, as Linux names them. Handlers on Minux get a null
 * pointer instead, which all users of this check for. */
#pragma once
#include <signal.h>
enum {
  REG_R8, REG_R9, REG_R10, REG_R11, REG_R12, REG_R13, REG_R14, REG_R15, REG_RDI, REG_RSI,
  REG_RBP, REG_RBX, REG_RDX, REG_RAX, REG_RCX, REG_RSP, REG_RIP, REG_EFL, REG_CSGSFS,
  REG_ERR, REG_TRAPNO, REG_OLDMASK, REG_CR2, NGREG
};
typedef long long greg_t;
typedef greg_t gregset_t[NGREG];
typedef struct {
  gregset_t gregs;
  void *fpregs;
} mcontext_t;
typedef struct ucontext_t {
  unsigned long uc_flags;
  struct ucontext_t *uc_link;
  stack_t uc_stack;
  mcontext_t uc_mcontext;
  sigset_t uc_sigmask;
} ucontext_t;
