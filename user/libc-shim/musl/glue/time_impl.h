#pragma once

#include <stdlib.h>
#include <time.h>

hidden int __month_to_secs(int month, int is_leap);
hidden long long __year_to_secs(long long year, int *is_leap);
hidden long long __tm_to_secs(const struct tm *date);
hidden int __secs_to_tm(long long seconds, struct tm *date);
hidden const char *__tm_to_tzname(const struct tm *date);
extern hidden const char __utc[];
char *__nl_langinfo_l(int item, locale_t locale);
hidden const char *__strftime_fmt_1(char (*to)[100], size_t *length, int format,
                                    const struct tm *date, locale_t locale, int padding);
size_t __strftime_l(char *restrict to, size_t size, const char *restrict format,
                    const struct tm *restrict date, locale_t locale);
hidden void __secs_to_zone(long long seconds, int is_local, int *is_dst, long *offset,
                           long *other_offset, const char **zone);
struct tm *__gmtime_r(const time_t *restrict time, struct tm *restrict result);
struct tm *__localtime_r(const time_t *restrict time, struct tm *restrict result);
const unsigned char *__map_file(const char *name, size_t *size);
