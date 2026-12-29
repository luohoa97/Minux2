/* What Weston's build scripts would find out about Minux. */

#pragma once

#define _GNU_SOURCE 1
#define _ALL_SOURCE 1
#define _FILE_OFFSET_BITS 64

#define EGL_NO_X11 1
#define EGL_NO_PLATFORM_SPECIFIC_TYPES 1

#define HAVE_BUILTIN_BSWAP32 1
#define HAVE_BUILTIN_CLZ 1
#define HAVE_BUILTIN_POPCOUNT 1
#define HAVE_COMPOSE_AND_KANA 1
#define HAVE_MEMFD_CREATE 1
#define HAVE_POSIX_FALLOCATE 1
#define HAVE_STRCHRNUL 1

#define PACKAGE_STRING "weston 16.0.2"
#define PACKAGE_VERSION "16.0.2"
#define VERSION "16.0.2"
#define PACKAGE_URL "https://wayland.freedesktop.org"
#define PACKAGE_BUGREPORT "https://gitlab.freedesktop.org/wayland/weston/issues/"

/* Nothing is loaded from these. See src/modules.c. */
#define BINDIR "/usr/bin"
#define DATADIR "/usr/share"
#define LIBEXECDIR "/usr/libexec"
#define MODULEDIR "/usr/lib/weston"
#define LIBWESTON_MODULEDIR "/usr/lib/libweston-16"

#define WESTON_NATIVE_BACKEND "headless"
#define WESTON_SHELL_CLIENT "weston-desktop-shell"
