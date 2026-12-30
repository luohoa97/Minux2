/* What Linux has and Minux has not. */
#pragma once
#include <errno.h>
#define ADDR_NO_RANDOMIZE 0x0040000
static inline int personality(unsigned long which) {
  (void)which;
  errno = ENOSYS;
  return -1;
}
