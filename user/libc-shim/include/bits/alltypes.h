/* Part of Minux's C library. The headers from musl ask for single types here, and get all
   of them. */
#pragma once

#include <stdarg.h>
#include <stddef.h>

#define __BYTE_ORDER 1234
#define __LONG_MAX 0x7fffffffffffffffL

typedef signed char int8_t;
typedef unsigned char uint8_t;
typedef short int16_t;
typedef unsigned short uint16_t;
typedef int int32_t;
typedef unsigned int uint32_t;
typedef long int64_t;
typedef unsigned long uint64_t;
typedef long intptr_t;
typedef unsigned long uintptr_t;
typedef long intmax_t;
typedef unsigned long uintmax_t;

typedef float float_t;
typedef double double_t;

typedef long ssize_t;
typedef long off_t;
typedef long time_t;
typedef long clock_t;
typedef int clockid_t;
typedef long suseconds_t;
typedef unsigned useconds_t;
typedef int pid_t;
typedef unsigned id_t;
typedef unsigned uid_t;
typedef unsigned gid_t;
typedef int key_t;
typedef unsigned mode_t;
typedef unsigned long dev_t;
typedef unsigned long ino_t;
typedef unsigned long nlink_t;
typedef long blksize_t;
typedef long blkcnt_t;
typedef unsigned long fsblkcnt_t;
typedef unsigned long fsfilcnt_t;

typedef unsigned wint_t;
typedef unsigned long wctype_t;
typedef const int *wctrans_t;
typedef struct {
    unsigned __opaque1, __opaque2;
} mbstate_t;
