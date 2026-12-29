#pragma once

/* `iconv` declares two of them at once, which a macro can't do, and switches to UTF-8 while
   it runs. That's what there always is. */
#undef locale_t
typedef const struct minux_locale *minux_locale_t;
#define locale_t minux_locale_t

extern hidden locale_t minux_current_locale;
#define CURRENT_LOCALE minux_current_locale
#define UTF8_LOCALE (&minux_locale)
#define LCTRANS(text, category, locale) (text)
#define LCTRANS_CUR(text) (text)
#define __lctrans_cur(text) (text)
