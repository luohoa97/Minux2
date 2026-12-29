/* What fontconfig's meson.build finds out about a system, for Minux. */
#pragma once
#define ALIGNOF_DOUBLE 8
#define ALIGNOF_VOID_P 8
#define CONFIGDIR "/etc/fonts/conf.d"
/* See `use_fonts` in src/lib.rs. */
#define FC_CACHEDIR "/var/cache/fontconfig"
#define FC_DEFAULT_FONTS "<dir>/usr/share/fonts</dir>"
#define FC_FONTPATH ""
#define FC_GPERF_SIZE_T size_t
#define FC_TEMPLATEDIR "/usr/share/fontconfig/conf.avail"
#define FLEXIBLE_ARRAY_MEMBER /**/
#define FONTCONFIG_PATH "/etc/fonts"
#define HAVE_DIRENT_H 1
#define HAVE_FCNTL_H 1
#define HAVE_FT_DONE_MM_VAR 1
#define HAVE_FT_GET_BDF_PROPERTY 1
#define HAVE_FT_GET_PS_FONT_INFO 1
#define HAVE_FT_GET_X11_FONT_FORMAT 1
#define HAVE_FT_HAS_PS_GLYPH_NAMES 1
#define HAVE_GETPAGESIZE 1
#define HAVE_GETPID 1
#define HAVE_INTEL_ATOMIC_PRIMITIVES 1
#define HAVE_INTTYPES_H 1
#define HAVE_LINK 1
#define HAVE_LOCALTIME_R 1
#define HAVE_LSTAT 1
#define HAVE_MKSTEMP 1
#define HAVE_PTHREAD 1
#define HAVE_RAND 1
#define HAVE_READLINK 1
#define HAVE_STDINT_H 1
#define HAVE_STDIO_H 1
#define HAVE_STDLIB_H 1
#define HAVE_STRERROR 1
#define HAVE_STRINGS_H 1
#define HAVE_STRING_H 1
#define HAVE_STRUCT_DIRENT_D_TYPE 1
#define HAVE_STRUCT_STAT_ST_MTIM 1
#define HAVE_SYS_STAT_H 1
#define HAVE_SYS_TYPES_H 1
#define HAVE_TIME_H 1
#define HAVE_UNISTD_H 1
#define HAVE_VPRINTF 1
#define HAVE_VSNPRINTF 1
#define HAVE_WCHAR_H 1
#define PACKAGE_VERSION "2.17.1"
#define SIZEOF_VOID_P 8
#define USE_ICONV 0
#define _GNU_SOURCE

#include "config-fixups.h"
