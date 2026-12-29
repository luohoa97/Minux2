/* Comes before every file from musl, and has what those expect from its headers. */
#pragma once

#include <locale.h>
#include <stddef.h>

#define hidden __attribute__((visibility("hidden")))
#if defined MINUX_INNER_FILE
/* Those would be second names for functions that only work inside. */
#define weak_alias(old, new) extern int minux_no_alias
#elif defined MINUX_MATH_ALIAS
/* `math.h` gives functions other names for the linker. */
#define weak_alias(old, new) extern __typeof(old) new __attribute__((weak, alias("c_" #old)))
#else
#define weak_alias(old, new) extern __typeof(old) new __attribute__((weak, alias(#old)))
#endif

/* In there, a locale says which of its categories know UTF-8. All text is UTF-8 here. */
struct minux_category {
    const char *name;
};
struct __locale_struct {
    const struct minux_category *cat[6];
};
extern const struct __locale_struct minux_locale;

/* What musl calls its own functions inside. */
#define __strchrnul strchrnul
#define __clock_gettime clock_gettime
#define __tm_gmtoff tm_gmtoff
#define __tm_zone tm_zone

char *__randname(char *text);
int __mkostemps(char *path, int suffix, int flags);
struct tm;
struct in_addr;
int __inet_aton(const char *text, struct in_addr *result);
char *__asctime_r(const struct tm *__restrict date, char *__restrict to);
void *__memrchr(const void *from, int byte, size_t size);
