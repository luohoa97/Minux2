/* What libxkbcommon's own build scripts would write. */
#pragma once

#define _GNU_SOURCE 1
#define LIBXKBCOMMON_VERSION "1.13.1"

#define DEFAULT_XKB_RULES "evdev"
#define DEFAULT_XKB_MODEL "pc105"
#define DEFAULT_XKB_LAYOUT "us"
#define DEFAULT_XKB_VARIANT NULL
#define DEFAULT_XKB_OPTIONS NULL

#define DFLT_XKB_CONFIG_ROOT "/usr/share/xkb"
#define DFLT_XKB_LEGACY_ROOT "/usr/share/xkb"
#define DFLT_XKB_CONFIG_EXTRA_PATH "/etc/xkb"
#define XLOCALEDIR "/usr/share/locale"

#define HAVE_ASPRINTF 1
#define HAVE_DIRENT_H 1
#define HAVE_EACCESS 1
#define HAVE_MMAP 1
#define HAVE_NEWLOCALE 1
#define HAVE_SECURE_GETENV 1
#define HAVE_STRNDUP 1
#define HAVE_UNISTD_H 1
#define HAVE___BUILTIN_EXPECT 1
