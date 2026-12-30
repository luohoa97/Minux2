#pragma once

#include <stdio.h>

/* How much of the output is still waiting. It's only for telling whether a failed `fclose`
   lost something, and with this, it always counts as that. */
static inline size_t __fpending(FILE *file) {
    return 1;
}
