#pragma once
#include_next <sys/time.h>
#include <errno.h>
struct timezone {
    int tz_minuteswest, tz_dsttime;
};
#define ITIMER_REAL 0
#define ITIMER_VIRTUAL 1
#define ITIMER_PROF 2
struct itimerval {
    struct timeval it_interval, it_value;
};
static inline int setitimer(int which, const struct itimerval *to, struct itimerval *old) {
    (void)which, (void)to, (void)old;
    errno = ENOSYS;
    return -1;
}
#define timerclear(time) ((void)((time)->tv_sec = (time)->tv_usec = 0))
#define timerisset(time) ((time)->tv_sec || (time)->tv_usec)
#define timeradd(a, b, to) \
    do { \
        (to)->tv_sec = (a)->tv_sec + (b)->tv_sec; \
        (to)->tv_usec = (a)->tv_usec + (b)->tv_usec; \
        if ((to)->tv_usec >= 1000000) (to)->tv_sec++, (to)->tv_usec -= 1000000; \
    } while (0)
#define timersub(a, b, to) \
    do { \
        (to)->tv_sec = (a)->tv_sec - (b)->tv_sec; \
        (to)->tv_usec = (a)->tv_usec - (b)->tv_usec; \
        if ((to)->tv_usec < 0) (to)->tv_sec--, (to)->tv_usec += 1000000; \
    } while (0)
