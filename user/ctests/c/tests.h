/* These tests also run on Linux, to see what a full C library and other builds of
 * the same libraries do:
 *
 *   cc -fno-builtin -DTEST=test_pictures c/main_linux.c c/pictures.c -lpixman-1 -lm
 */
#pragma once

#include <stdio.h>
#include <string.h>

/* Each returns 0 if it passed. */
int test_library(void);
int test_general(void);
int test_trees(void);
int test_pictures(void);
int test_drawing(void);
int test_files(void);
int test_fonts(void);
int test_layout(void);
int test_keyboard(void);
int test_memory(void);
int test_lazy(void);
int test_guard(void);
int test_own_guard(void);
int test_trap(void);
int test_code_guard(void);
int test_unicode_and_dates(void);
int test_waiting(void);
int test_threads(void);
int test_programs(void);
int test_internet(void);
int test_wayland(void);
int test_desktop(void);
int test_rights(unsigned rights, unsigned least);

static int failures;

#define CHECK(condition) \
    do { \
        if (!(condition)) { \
            printf("FAILED at %s:%d: %s\n", __FILE__, __LINE__, #condition); \
            failures++; \
        } \
    } while (0)

/* Formats something, and compares the text. */
#define CHECK_TEXT(expected, ...) \
    do { \
        char got[200]; \
        int length = snprintf(got, sizeof got, __VA_ARGS__); \
        if (strcmp(got, expected) != 0 || length != (int)strlen(expected)) { \
            printf("FAILED at %s:%d: got %s, expected %s\n", __FILE__, __LINE__, got, \
                   expected); \
            failures++; \
        } \
    } while (0)
