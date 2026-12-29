/* What Cairo's meson.build finds out about a system, for Minux. */
#pragma once

/* A program has one thread. */
#define CAIRO_NO_MUTEX 1
#define HAS_PIXMAN_GLYPHS 1
/* The newer kinds pass pointers of the wrong type, which GCC 14 refuses. */
#define HAVE_GCC_LEGACY_ATOMICS 1
#define HAVE_CLOCK_GETTIME 1
#define HAVE_FCNTL_H 1
#define HAVE_FT_COLR_V1 1
#define HAVE_FT_LOAD_NO_SVG 1
#define HAVE_FT_SVG_DOCUMENT 1
#define HAVE_GETLINE 1
#define HAVE_GMTIME_R 1
#define HAVE_INTTYPES_H 1
#define HAVE_LIBGEN_H 1
#define HAVE_LOCALTIME_R 1
#define HAVE_SETJMP_H 1
#define HAVE_STDINT_H 1
#define HAVE_STRNDUP 1
#define HAVE_SYS_STAT_H 1
#define HAVE_TIME_H 1
#define HAVE_UINT64_T 1
#define HAVE_UNISTD_H 1
#define HAVE___UINT128_T 1
#define SIZEOF_INT 4
#define SIZEOF_LONG 8
#define SIZEOF_LONG_LONG 8
#define SIZEOF_SIZE_T 8
#define SIZEOF_VOID_P 8
#define WARN_UNUSED_RESULT __attribute__((__warn_unused_result__))
