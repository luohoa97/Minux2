/* What Minux has, for libdbus. See `cmake/config.h.cmake` in its source. */
#pragma once

#define VERSION "1.16.4"
#define _GNU_SOURCE 1
#define DBUS_UNIX

/* The launcher says in the environment where the bus is, so these are never used. */
#define DBUS_SYSTEM_BUS_DEFAULT_ADDRESS "unix:path=/var/run/bus"
#define DBUS_SESSION_BUS_CONNECT_ADDRESS "unix:path=/var/run/bus"
#define DBUS_MACHINE_UUID_FILE "/etc/machine-id"
#define DBUS_PREFIX "/usr"
#define DBUS_BINDIR "/usr/bin"
#define DBUS_DATADIR "/usr/share"
#define DBUS_RUNSTATEDIR "/var/run"
#define DBUS_SYSTEM_CONFIG_FILE "/usr/share/dbus-1/system.conf"
#define DBUS_SESSION_CONFIG_FILE "/usr/share/dbus-1/session.conf"

#define DBUS_DISABLE_ASSERT 1
#define DBUS_ENABLE_CHECKS 1
#define DBUS_USE_SYNC 1

#define HAVE_ALLOCA_H 1
#define HAVE_DIRENT_H 1
#define HAVE_ERRNO_H 1
#define HAVE_INTTYPES_H 1
#define HAVE_LOCALE_H 1
#define HAVE_SIGNAL_H 1
#define HAVE_STDIO_H 1
#define HAVE_STDATOMIC_H 1
#define HAVE_SYS_TIME_H 1
#define HAVE_SYS_RANDOM_H 1
#define HAVE_UNISTD_H 1

#define HAVE_POLL 1
#define HAVE_NANOSLEEP 1
#define HAVE_GETPWNAM_R 1
#define HAVE_SOCKETPAIR 1
#define HAVE_SETENV 1
#define HAVE_UNSETENV 1
#define HAVE_WRITEV 1
#define HAVE_SOCKLEN_T 1
#define HAVE_SETLOCALE 1
#define HAVE_LOCALECONV 1
#define HAVE_PIPE2 1
#define HAVE_GETRANDOM 1
#define HAVE_RAISE 1
/* The bus refuses it, but some of the source only compiles with it. */
#define HAVE_UNIX_FD_PASSING 1

#define HAVE_DECL_ENVIRON 1
#define HAVE_DECL_LOG_PERROR 0
#define HAVE_DECL_MSG_NOSIGNAL 1
#define HAVE_DECL_SYS_PIDFD_OPEN 0
