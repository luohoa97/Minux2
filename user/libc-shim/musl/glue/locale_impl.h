#pragma once

#define CURRENT_LOCALE ((locale_t)&minux_locale)
#define LCTRANS(text, category, locale) (text)
#define LCTRANS_CUR(text) (text)
