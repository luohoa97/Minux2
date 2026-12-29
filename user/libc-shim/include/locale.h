/* Part of Minux's C library. There is only the `C` locale. */
#pragma once

#include <stddef.h>

#define LC_CTYPE 0
#define LC_NUMERIC 1
#define LC_TIME 2
#define LC_COLLATE 3
#define LC_MONETARY 4
#define LC_MESSAGES 5
#define LC_ALL 6
#define LC_ALL_MASK 0x1fbf

typedef void *locale_t;

char *setlocale(int category, const char *name);
locale_t newlocale(int categories, const char *name, locale_t base);
void freelocale(locale_t locale);
