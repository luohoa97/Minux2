/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

int strcasecmp(const char *a, const char *b);
int strncasecmp(const char *a, const char *b, size_t limit);

/* The compiler has this one built in. */
static inline int ffs(int number) {
    return __builtin_ffs(number);
}
