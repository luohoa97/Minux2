/* Part of Minux's C library. */
#pragma once

#include <time.h>

struct timeval {
    time_t tv_sec;
    long tv_usec;
};

int gettimeofday(struct timeval *now, void *zone);
