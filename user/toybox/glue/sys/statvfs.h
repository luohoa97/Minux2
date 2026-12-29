/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

#include <sys/types.h>

struct statvfs {
    unsigned long f_bsize, f_frsize, f_blocks, f_bfree, f_bavail, f_files, f_ffree, f_favail,
        f_fsid, f_flag, f_namemax;
};

struct statfs {
    long f_type, f_bsize;
    unsigned long f_blocks, f_bfree, f_bavail, f_files, f_ffree;
    struct {
        int __val[2];
    } f_fsid;
    long f_namelen, f_frsize, f_flags;
};

int statvfs(const char *path, struct statvfs *result);
int statfs(const char *path, struct statfs *result);
