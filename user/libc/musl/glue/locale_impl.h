#pragma once

#include <locale.h>

/* `iconv` switches to UTF-8 while it runs. That's what there always is. */
extern hidden locale_t minux_current_locale;
#define CURRENT_LOCALE minux_current_locale
#define UTF8_LOCALE (&minux_locale)
#define C_LOCALE (&minux_locale)
#define LCTRANS(text, category, locale) (text)
#define LCTRANS_CUR(text) (text)
#define __lctrans_cur(text) (text)

char *__nl_langinfo_l(int item, locale_t locale);
