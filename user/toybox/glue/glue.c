/* What toybox wants from Linux and Minux doesn't have: users, mounted disks and settings of
   the terminal. */

#include <errno.h>
#include <fcntl.h>
#include <grp.h>
#include <mntent.h>
#include <pwd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/statvfs.h>
#include <sys/xattr.h>
#include <termios.h>
#include <unistd.h>

static int unknown(void) {
    errno = ENOSYS;
    return -1;
}

/* Users. Files belong to nobody, and C code sees that as user and group 0. */

static char nobody[] = "-";
static char empty[] = "";

uid_t geteuid(void) {
    return 0;
}

int getpwuid_r(uid_t user, struct passwd *to, char *space, size_t size,
               struct passwd **result) {
    *to = (struct passwd){nobody, empty, 0, 0, empty, empty, empty};
    *result = user == 0 ? to : 0;
    return 0;
}

int getgrgid_r(gid_t group, struct group *to, char *space, size_t size,
               struct group **result) {
    *to = (struct group){nobody, empty, 0, 0};
    *result = group == 0 ? to : 0;
    return 0;
}

int getpwnam_r(const char *name, struct passwd *to, char *space, size_t size,
               struct passwd **result) {
    *result = 0;
    return 0;
}

int getgrnam_r(const char *name, struct group *to, char *space, size_t size,
               struct group **result) {
    *result = 0;
    return 0;
}

struct passwd *getpwnam(const char *name) {
    return 0;
}

struct group *getgrnam(const char *name) {
    return 0;
}

/* Notes that Linux can attach to files. */

ssize_t fgetxattr(int file, const char *name, void *to, size_t size) {
    errno = ENOTSUP;
    return -1;
}

ssize_t flistxattr(int file, char *to, size_t size) {
    errno = ENOTSUP;
    return -1;
}

int fsetxattr(int file, const char *name, const void *from, size_t size, int flags) {
    errno = ENOTSUP;
    return -1;
}

/* Disks. Nobody but the file service knows about those. */

int statfs(const char *path, struct statfs *result) {
    return unknown();
}

int statvfs(const char *path, struct statvfs *result) {
    return unknown();
}

FILE *setmntent(const char *path, const char *mode) {
    return 0;
}

struct mntent *getmntent(FILE *file) {
    return 0;
}

int endmntent(FILE *file) {
    return 0;
}

int inotify_init(void) {
    return unknown();
}

int inotify_add_watch(int file, const char *path, unsigned mask) {
    return unknown();
}

/* The terminal. */

int tcgetattr(int file, struct termios *result) {
    errno = ENOTTY;
    return -1;
}

int tcsetattr(int file, int when, const struct termios *settings) {
    errno = ENOTTY;
    return -1;
}

int tcflush(int file, int what) {
    errno = ENOTTY;
    return -1;
}

/* Settings. */

long pathconf(const char *path, int what) {
    return what == _PC_NAME_MAX ? 255 : -1;
}

long sysconf(int what) {
    return what == _SC_ARG_MAX ? 4096 : unknown();
}

/* There is only one that knows UTF-8. */
locale_t uselocale(locale_t locale) {
    return locale;
}

long long atoll(const char *text) {
    return strtoll(text, 0, 10);
}
