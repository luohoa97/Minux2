/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#define alloca __builtin_alloca

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *block, size_t size);
void free(void *block);
int posix_memalign(void **result, size_t alignment, size_t size);

int atexit(void (*function)(void));
_Noreturn void exit(int code);
int mkstemp(char *path);
int mkostemp(char *path, int flags);
char *realpath(const char *path, char *result);
int system(const char *command);
_Noreturn void _exit(int code);
_Noreturn void abort(void);
int system(const char *command);

int abs(int number);
long labs(long number);
long long llabs(long long number);
int atoi(const char *text);
double atof(const char *text);
long atol(const char *text);
long strtol(const char *text, char **end, int base);
unsigned long strtoul(const char *text, char **end, int base);
long long strtoll(const char *text, char **end, int base);
unsigned long long strtoull(const char *text, char **end, int base);
double strtod(const char *text, char **end);
long double strtold(const char *text, char **end);
float strtof(const char *text, char **end);

char *getenv(const char *name);
char *realpath(const char *restrict path, char *restrict to);
int setenv(const char *name, const char *value, int replaces);
int unsetenv(const char *name);
char *secure_getenv(const char *name);

void qsort(void *items, size_t count, size_t size, int (*compare)(const void *, const void *));
void *bsearch(const void *key, const void *items, size_t count, size_t size,
              int (*compare)(const void *, const void *));

/* All text is UTF-8. */
#define MB_CUR_MAX 4
int mbtowc(wchar_t *restrict result, const char *restrict from, size_t size);
int mblen(const char *from, size_t size);
int wctomb(char *to, wchar_t c);
size_t mbstowcs(wchar_t *restrict to, const char *restrict from, size_t size);
size_t wcstombs(char *restrict to, const wchar_t *restrict from, size_t size);

/* Not good enough for secrets. */
#define RAND_MAX 2147483647
int rand(void);
void srand(unsigned seed);
long random(void);
void srandom(unsigned seed);
