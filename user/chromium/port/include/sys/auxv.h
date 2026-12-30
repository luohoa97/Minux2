/* Minux starts programs without an auxiliary vector. */
#pragma once
#include <elf.h>
static inline unsigned long getauxval(unsigned long type) {
  (void)type;
  return 0;
}
