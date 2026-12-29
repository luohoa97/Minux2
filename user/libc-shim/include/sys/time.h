/* Part of Minux's C library. */
#pragma once

#include <bits/times.h>
#include <sys/types.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

int gettimeofday(struct timeval *now, void *zone);

#ifdef __cplusplus
}
#endif
