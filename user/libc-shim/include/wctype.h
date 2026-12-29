/* Part of Minux's C library. */
#pragma once

#include <locale.h>
#include <bits/alltypes.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifndef WEOF
#define WEOF 0xffffffffu
#endif

int iswalnum(wint_t c);
int iswalpha(wint_t c);
int iswblank(wint_t c);
int iswcntrl(wint_t c);
int iswdigit(wint_t c);
int iswgraph(wint_t c);
int iswlower(wint_t c);
int iswprint(wint_t c);
int iswpunct(wint_t c);
int iswspace(wint_t c);
int iswupper(wint_t c);
int iswxdigit(wint_t c);
int iswctype(wint_t c, wctype_t type);
wctype_t wctype(const char *name);
wint_t towlower(wint_t c);
wint_t towupper(wint_t c);
wint_t towctrans(wint_t c, wctrans_t change);
wctrans_t wctrans(const char *name);

#ifdef __cplusplus
}
#endif
