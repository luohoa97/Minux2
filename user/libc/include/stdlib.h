/* Part of Minux's C library. */
#pragma once

#include <features.h>
#include <bits/alltypes.h>
#include <locale.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#ifndef alloca
#define alloca __builtin_alloca
#endif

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
int setenv(const char *name, const char *value, int replaces);
int unsetenv(const char *name);
char *secure_getenv(const char *name);

void qsort(void *items, size_t count, size_t size, int (*compare)(const void *, const void *));
void *bsearch(const void *key, const void *items, size_t count, size_t size,
              int (*compare)(const void *, const void *));

/* All text is UTF-8. */
#define MB_CUR_MAX 4
int mbtowc(wchar_t *__restrict result, const char *__restrict from, size_t size);
int mblen(const char *from, size_t size);
int wctomb(char *to, wchar_t c);
size_t mbstowcs(wchar_t *__restrict to, const char *__restrict from, size_t size);
size_t wcstombs(char *__restrict to, const wchar_t *__restrict from, size_t size);

/* Not good enough for secrets. */
#define RAND_MAX 2147483647
int rand(void);
void srand(unsigned seed);
long random(void);
void srandom(unsigned seed);
char *initstate(unsigned seed, char *state, size_t size);
char *setstate(char *state);
int rand_r(unsigned *seed);
double drand48(void);
double erand48(unsigned short state[3]);
long lrand48(void);
long nrand48(unsigned short state[3]);
long mrand48(void);
long jrand48(unsigned short state[3]);
void srand48(long seed);
unsigned short *seed48(unsigned short *seed);
void lcong48(unsigned short values[7]);
/* These are good enough. */
uint32_t arc4random(void);
uint32_t arc4random_uniform(uint32_t limit);
void arc4random_buf(void *to, size_t size);

typedef struct { int quot, rem; } div_t;
typedef struct { long quot, rem; } ldiv_t;
typedef struct { long long quot, rem; } lldiv_t;
div_t div(int a, int b);
ldiv_t ldiv(long a, long b);
lldiv_t lldiv(long long a, long long b);
long long atoll(const char *text);
long a64l(const char *text);
char *l64a(long number);
char *ecvt(double number, int digits, int *point, int *sign);
char *fcvt(double number, int digits, int *point, int *sign);
char *gcvt(double number, int digits, char *to);
double strtod_l(const char *__restrict text, char **__restrict end, locale_t locale);
float strtof_l(const char *__restrict text, char **__restrict end, locale_t locale);
long double strtold_l(const char *__restrict text, char **__restrict end, locale_t locale);

void *aligned_alloc(size_t alignment, size_t size);
void *memalign(size_t alignment, size_t size);
void *valloc(size_t size);
void *reallocarray(void *block, size_t count, size_t size);
_Noreturn void _Exit(int code);
_Noreturn void quick_exit(int code);
int at_quick_exit(void (*function)(void));
int putenv(char *text);
int clearenv(void);
int getsubopt(char **text, char *const *names, char **value);
int getloadavg(double *to, int count);

char *mktemp(char *path);
char *mkdtemp(char *path);
int mkstemps(char *path, int suffix);
int mkostemps(char *path, int suffix, int flags);

#ifdef __cplusplus
}
#endif
