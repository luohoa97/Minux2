/* Part of Minux's C library. */
#pragma once

#include <bits/alltypes.h>
#include <stddef.h>
#include <strings.h>

#ifdef __cplusplus
extern "C" {
#endif

void *memcpy(void *to, const void *from, size_t size);
void *memmove(void *to, const void *from, size_t size);
void *memset(void *to, int byte, size_t size);
int memcmp(const void *a, const void *b, size_t size);
void *memchr(const void *from, int byte, size_t size);

size_t strlen(const char *text);
int strcmp(const char *a, const char *b);
int strcoll(const char *a, const char *b);
size_t strxfrm(char *__restrict to, const char *__restrict from, size_t size);
int strncmp(const char *a, const char *b, size_t limit);
char *strchr(const char *text, int c);
char *strrchr(const char *text, int c);
char *strstr(const char *text, const char *part);
char *strcasestr(const char *text, const char *part);
void *memmem(const void *all, size_t length, const void *part, size_t part_length);
char *strncpy(char *to, const char *from, size_t size);
char *strdup(const char *text);
char *strndup(const char *text, size_t limit);
size_t strnlen(const char *text, size_t limit);
char *strcpy(char *to, const char *from);
char *stpcpy(char *to, const char *from);
char *strcat(char *to, const char *from);
size_t strspn(const char *text, const char *of);
size_t strcspn(const char *text, const char *of);
char *strpbrk(const char *text, const char *of);
char *strtok(char *text, const char *separators);
char *strchrnul(const char *text, int c);
char *strtok_r(char *text, const char *of, char **rest);
char *strerror(int error);
int strerror_r(int error, char *to, size_t size);
char *strsignal(int number);
char *strerror_l(int error, locale_t locale);
int strcoll_l(const char *a, const char *b, locale_t locale);
size_t strxfrm_l(char *__restrict to, const char *__restrict from, size_t size, locale_t locale);
char *strncat(char *__restrict to, const char *__restrict from, size_t limit);
char *stpncpy(char *__restrict to, const char *__restrict from, size_t size);
size_t strlcpy(char *to, const char *from, size_t size);
size_t strlcat(char *to, const char *from, size_t size);
char *strsep(char **text, const char *of);
int strverscmp(const char *a, const char *b);
void *memccpy(void *__restrict to, const void *__restrict from, int until, size_t size);
void *mempcpy(void *to, const void *from, size_t size);
void *memrchr(const void *from, int byte, size_t size);
void explicit_bzero(void *to, size_t size);
void swab(const void *__restrict from, void *__restrict to, ssize_t size);

#ifdef __cplusplus
}
#endif
