/* Minux has no prctl. Thread names are set with pthread_setname_np. */
#pragma once
#include <errno.h>
#include <linux/prctl.h>
static inline int prctl(int option, ...) {
  (void)option;
  errno = EINVAL;
  return -1;
}
