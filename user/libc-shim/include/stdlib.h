/* Part of Minux's C library. */
#pragma once

#include <stddef.h>

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *block, size_t size);
void free(void *block);
int posix_memalign(void **result, size_t alignment, size_t size);

int atexit(void (*function)(void));
_Noreturn void exit(int code);
_Noreturn void _exit(int code);
_Noreturn void abort(void);
int system(const char *command);

int abs(int number);
int atoi(const char *text);
double atof(const char *text);
long strtol(const char *text, char **end, int base);
double strtod(const char *text, char **end);
float strtof(const char *text, char **end);

char *getenv(const char *name);
