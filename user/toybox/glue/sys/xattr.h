/* For toybox. Minux has no notes that are attached to files. `glue.c` has those that the
   commands use, and they always fail. */
#pragma once

#include <sys/types.h>

ssize_t getxattr(const char *path, const char *name, void *to, size_t size);
ssize_t lgetxattr(const char *path, const char *name, void *to, size_t size);
ssize_t fgetxattr(int file, const char *name, void *to, size_t size);
ssize_t listxattr(const char *path, char *to, size_t size);
ssize_t llistxattr(const char *path, char *to, size_t size);
ssize_t flistxattr(int file, char *to, size_t size);
int setxattr(const char *path, const char *name, const void *from, size_t size, int flags);
int lsetxattr(const char *path, const char *name, const void *from, size_t size, int flags);
int fsetxattr(int file, const char *name, const void *from, size_t size, int flags);
