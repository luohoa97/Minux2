/* Comes before every file from musl, and has what those expect from its headers. */
#pragma once

#include <locale.h>
#include <stddef.h>

#define hidden __attribute__((visibility("hidden")))
#define weak_alias(old, new) extern __typeof(old) new __attribute__((weak, alias(#old)))

/* In there, a locale says which of its categories know UTF-8. All text is UTF-8 here. */
struct minux_category {
    const char *name;
};
struct minux_locale {
    const struct minux_category *cat[6];
};
extern hidden const struct minux_locale minux_locale;
#define locale_t struct minux_locale *

#define __strchrnul strchrnul
#define __tm_gmtoff tm_gmtoff
#define __tm_zone tm_zone
