/* Part of Minux's C library. */
#pragma once

#include <bits/times.h>
#include <sys/types.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

int gettimeofday(struct timeval *now, void *zone);
/* Files only know when they changed, and only the present, a null pointer, is possible. */
int utimes(const char *path, const struct timeval times[2]);
int futimes(int file, const struct timeval times[2]);

#define timercmp(a, b, how) \
    ((a)->tv_sec == (b)->tv_sec ? (a)->tv_usec how (b)->tv_usec : (a)->tv_sec how (b)->tv_sec)

#ifdef __cplusplus
}
#endif
