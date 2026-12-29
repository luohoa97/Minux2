/* The clock, and what musl keeps in files that don't fit here. */

#include "locale_impl.h"
#include "time_impl.h"
#include <errno.h>
#include <stdlib.h>
#include <wchar.h>

static const struct minux_category utf8 = {"C.UTF-8"};
const struct __locale_struct minux_locale = {{&utf8, &utf8, &utf8, &utf8, &utf8, &utf8}};
locale_t minux_current_locale = &minux_locale;

time_t time(time_t *result) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    if (result)
        *result = now.tv_sec;
    return now.tv_sec;
}

/* Time zones only come from TZ, never from files, because a program can only open those
   that it was handed. */
const unsigned char *__map_file(const char *name, size_t *size) {
    return 0;
}
