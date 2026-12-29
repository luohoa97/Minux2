/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <stdio.h>
#include <time.h>
#include <wctype.h>

#ifdef __cplusplus
extern "C" {
#endif

#define WCHAR_MIN (-2147483647 - 1)
#define WCHAR_MAX 2147483647

/* Between UTF-8 and characters. */
int mbsinit(const mbstate_t *state);
size_t mbrtowc(wchar_t *result, const char *from, size_t size, mbstate_t *state);
size_t mbrlen(const char *from, size_t size, mbstate_t *state);
size_t wcrtomb(char *to, wchar_t c, mbstate_t *state);
size_t mbsrtowcs(wchar_t *to, const char **from, size_t size, mbstate_t *state);
size_t wcsrtombs(char *to, const wchar_t **from, size_t size, mbstate_t *state);
wint_t btowc(int c);
int wctob(wint_t c);

/* How many columns it takes up in a terminal. */
int wcwidth(wchar_t c);
int wcswidth(const wchar_t *text, size_t size);

size_t wcslen(const wchar_t *text);
wchar_t *wcschr(const wchar_t *text, wchar_t c);
wchar_t *wcsrchr(const wchar_t *text, wchar_t c);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, size_t limit);
wchar_t *wcscpy(wchar_t *__restrict to, const wchar_t *__restrict from);
wchar_t *wcsncpy(wchar_t *__restrict to, const wchar_t *__restrict from, size_t size);
wchar_t *wmemcpy(wchar_t *__restrict to, const wchar_t *__restrict from, size_t size);
wchar_t *wmemmove(wchar_t *to, const wchar_t *from, size_t size);
wchar_t *wmemset(wchar_t *to, wchar_t c, size_t size);
wchar_t *wmemchr(const wchar_t *from, wchar_t c, size_t size);
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t size);
size_t wcsnlen(const wchar_t *text, size_t limit);
wchar_t *wcscat(wchar_t *__restrict to, const wchar_t *__restrict from);
wchar_t *wcsncat(wchar_t *__restrict to, const wchar_t *__restrict from, size_t limit);
wchar_t *wcpcpy(wchar_t *__restrict to, const wchar_t *__restrict from);
wchar_t *wcpncpy(wchar_t *__restrict to, const wchar_t *__restrict from, size_t size);
wchar_t *wcsdup(const wchar_t *text);
size_t wcsspn(const wchar_t *text, const wchar_t *of);
size_t wcscspn(const wchar_t *text, const wchar_t *of);
wchar_t *wcspbrk(const wchar_t *text, const wchar_t *of);
wchar_t *wcsstr(const wchar_t *__restrict text, const wchar_t *__restrict part);
wchar_t *wcswcs(const wchar_t *text, const wchar_t *part);
wchar_t *wcstok(wchar_t *__restrict text, const wchar_t *__restrict of, wchar_t **__restrict rest);
int wcscasecmp(const wchar_t *a, const wchar_t *b);
int wcscasecmp_l(const wchar_t *a, const wchar_t *b, locale_t locale);
int wcsncasecmp(const wchar_t *a, const wchar_t *b, size_t limit);
int wcsncasecmp_l(const wchar_t *a, const wchar_t *b, size_t limit, locale_t locale);
int wcscoll(const wchar_t *a, const wchar_t *b);
int wcscoll_l(const wchar_t *a, const wchar_t *b, locale_t locale);
size_t wcsxfrm(wchar_t *__restrict to, const wchar_t *__restrict from, size_t size);
size_t wcsxfrm_l(wchar_t *__restrict to, const wchar_t *__restrict from, size_t size,
                 locale_t locale);
size_t mbsnrtowcs(wchar_t *__restrict to, const char **__restrict from, size_t length, size_t size,
                  mbstate_t *__restrict state);
size_t wcsnrtombs(char *__restrict to, const wchar_t **__restrict from, size_t length, size_t size,
                  mbstate_t *__restrict state);
size_t wcsftime(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format,
                const struct tm *__restrict date);
size_t wcsftime_l(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format,
                  const struct tm *__restrict date, locale_t locale);

long wcstol(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
unsigned long wcstoul(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
long long wcstoll(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
unsigned long long wcstoull(const wchar_t *__restrict text, wchar_t **__restrict end, int base);
float wcstof(const wchar_t *__restrict text, wchar_t **__restrict end);
double wcstod(const wchar_t *__restrict text, wchar_t **__restrict end);
long double wcstold(const wchar_t *__restrict text, wchar_t **__restrict end);

/* Files with wide characters are files with UTF-8. Both kinds of functions work on every
   file, at any time. */
wint_t fgetwc(FILE *file);
wint_t getwc(FILE *file);
wint_t getwchar(void);
wint_t ungetwc(wint_t c, FILE *file);
wchar_t *fgetws(wchar_t *__restrict to, int size, FILE *__restrict file);
wint_t fputwc(wchar_t c, FILE *file);
wint_t putwc(wchar_t c, FILE *file);
wint_t putwchar(wchar_t c);
int fputws(const wchar_t *__restrict text, FILE *__restrict file);
int fwide(FILE *file, int mode);
int wprintf(const wchar_t *__restrict format, ...);
int fwprintf(FILE *__restrict file, const wchar_t *__restrict format, ...);
int swprintf(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format, ...);
int vwprintf(const wchar_t *__restrict format, va_list arguments);
int vfwprintf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments);
int vswprintf(wchar_t *__restrict to, size_t size, const wchar_t *__restrict format,
              va_list arguments);
int wscanf(const wchar_t *__restrict format, ...);
int fwscanf(FILE *__restrict file, const wchar_t *__restrict format, ...);
int swscanf(const wchar_t *__restrict from, const wchar_t *__restrict format, ...);
int vwscanf(const wchar_t *__restrict format, va_list arguments);
int vfwscanf(FILE *__restrict file, const wchar_t *__restrict format, va_list arguments);
int vswscanf(const wchar_t *__restrict from, const wchar_t *__restrict format, va_list arguments);

#ifdef __cplusplus
}
#endif
