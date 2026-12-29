/* Part of Minux's C library. */
#pragma once

#include <time.h>
#include <fcntl.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TFD_TIMER_ABSTIME 1
#define TFD_NONBLOCK O_NONBLOCK
#define TFD_CLOEXEC O_CLOEXEC

int timerfd_create(clockid_t clock, int flags);
int timerfd_settime(int timer, int flags, const struct itimerspec *next, struct itimerspec *old);

#ifdef __cplusplus
}
#endif
