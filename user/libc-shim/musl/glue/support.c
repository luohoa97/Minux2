/* The clock, and what musl keeps in files that don't fit here. There is one time zone,
   UTC. */

#include "locale_impl.h"
#include "time_impl.h"
#include <errno.h>
#include <stdlib.h>
#include <wchar.h>

static const struct minux_category utf8 = {"C.UTF-8"};
const struct __locale_struct minux_locale = {{&utf8, &utf8, &utf8, &utf8, &utf8, &utf8}};
locale_t minux_current_locale = &minux_locale;
const char __utc[] = "UTC";

const char *__tm_to_tzname(const struct tm *date) {
    return date->tm_zone ? date->tm_zone : "";
}

time_t time(time_t *result) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    if (result)
        *result = now.tv_sec;
    return now.tv_sec;
}

char *tzname[2] = {(char *)__utc, (char *)__utc};
long timezone;
int daylight;
void tzset(void) {}

struct tm *gmtime_r(const time_t *time, struct tm *result) {
    if (__secs_to_tm(*time, result) < 0) {
        errno = EOVERFLOW;
        return 0;
    }
    result->tm_isdst = 0;
    result->tm_gmtoff = 0;
    result->tm_zone = __utc;
    return result;
}

struct tm *localtime_r(const time_t *time, struct tm *result) {
    return gmtime_r(time, result);
}

struct tm *gmtime(const time_t *time) {
    static struct tm result;
    return gmtime_r(time, &result);
}

struct tm *localtime(const time_t *time) {
    return gmtime(time);
}

time_t mktime(struct tm *date) {
    return timegm(date);
}

/* It's the same as a double here. */
long double strtold(const char *text, char **end) {
    return strtod(text, end);
}
