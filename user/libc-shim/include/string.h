/* Part of Minux's C library. */
#pragma once

#include <stddef.h>
#include <strings.h>

void *memcpy(void *to, const void *from, size_t size);
void *memmove(void *to, const void *from, size_t size);
void *memset(void *to, int byte, size_t size);
int memcmp(const void *a, const void *b, size_t size);
void *memchr(const void *from, int byte, size_t size);

size_t strlen(const char *text);
int strcmp(const char *a, const char *b);
int strcoll(const char *a, const char *b);
size_t strxfrm(char *restrict to, const char *restrict from, size_t size);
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
