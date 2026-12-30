/* Part of Minux's C library. */
#pragma once

#include <bits/times.h>
#include <locale.h>
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif


struct itimerspec {
    struct timespec it_interval;
    struct timespec it_value;
};

/* Those with "MONOTONIC" in their names start at boot. */
#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 1
#define CLOCK_PROCESS_CPUTIME_ID 2
#define CLOCK_THREAD_CPUTIME_ID 3
#define CLOCK_MONOTONIC_RAW 4
#define CLOCK_REALTIME_COARSE 5
#define CLOCK_MONOTONIC_COARSE 6
#define CLOCK_BOOTTIME 7

/* There is one time zone, UTC. */
struct tm {
    int tm_sec;
    int tm_min;
    int tm_hour;
    int tm_mday;
    int tm_mon;
    int tm_year;
    int tm_wday;
    int tm_yday;
    int tm_isdst;
    long tm_gmtoff;
    const char *tm_zone;
};

time_t time(time_t *result);
void tzset(void);
struct tm *gmtime(const time_t *time);
struct tm *gmtime_r(const time_t *time, struct tm *result);
struct tm *localtime(const time_t *time);
struct tm *localtime_r(const time_t *time, struct tm *result);
time_t mktime(struct tm *date);
time_t timegm(struct tm *date);
size_t strftime(char *__restrict to, size_t size, const char *__restrict format,
                const struct tm *__restrict date);
char *strptime(const char *__restrict from, const char *__restrict format,
               struct tm *__restrict result);

int clock_gettime(clockid_t clock, struct timespec *now);
int clock_getres(clockid_t clock, struct timespec *resolution);
int nanosleep(const struct timespec *time, struct timespec *left);
int clock_nanosleep(clockid_t clock, int flags, const struct timespec *time,
                    struct timespec *left);
#define TIMER_ABSTIME 1

/* Counts from the first call, because nobody measures how long a program really ran. */
#define CLOCKS_PER_SEC 1000000l
clock_t clock(void);

double difftime(time_t end, time_t start);
char *asctime(const struct tm *date);
char *asctime_r(const struct tm *__restrict date, char *__restrict to);
char *ctime(const time_t *time);
char *ctime_r(const time_t *time, char *to);
size_t strftime_l(char *__restrict to, size_t size, const char *__restrict format,
                  const struct tm *__restrict date, locale_t locale);
#define TIME_UTC 1
int timespec_get(struct timespec *now, int base);

extern char *tzname[2];
extern long timezone;
extern int daylight;

#ifdef __cplusplus
}
#endif
