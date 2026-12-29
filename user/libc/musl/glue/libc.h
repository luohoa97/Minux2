#pragma once

#define PAGE_SIZE 4096
#define __libc_malloc malloc
#define __munmap munmap

/* No program runs with more rights than whoever started it. */
struct minux_libc {
    int secure;
};
static const struct minux_libc libc;

#ifdef MINUX_ZONES
/* After `strings.h`, which has a function of that name. */
#define index zone_index
#endif
