/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <wctype.h>

#define WCHAR_MIN (-2147483647 - 1)
#define WCHAR_MAX 2147483647

typedef struct {
    unsigned __opaque1, __opaque2;
} mbstate_t;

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
wchar_t *wcscpy(wchar_t *restrict to, const wchar_t *restrict from);
wchar_t *wcsncpy(wchar_t *restrict to, const wchar_t *restrict from, size_t size);
wchar_t *wmemcpy(wchar_t *restrict to, const wchar_t *restrict from, size_t size);
wchar_t *wmemmove(wchar_t *to, const wchar_t *from, size_t size);
wchar_t *wmemset(wchar_t *to, wchar_t c, size_t size);
wchar_t *wmemchr(const wchar_t *from, wchar_t c, size_t size);
int wmemcmp(const wchar_t *a, const wchar_t *b, size_t size);
