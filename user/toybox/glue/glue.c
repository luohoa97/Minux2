/* What toybox wants from Linux and Minux doesn't have, such as mounted disks. */

#include <errno.h>
#include <fcntl.h>
#include <mntent.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/xattr.h>
#include <unistd.h>

static int unknown(void) {
    errno = ENOSYS;
    return -1;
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
