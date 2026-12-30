/* Files have no extra attributes here. */
#pragma once
#include <errno.h>
#include <sys/types.h>
#define XATTR_CREATE 1
#define XATTR_REPLACE 2
#define MINUX_NO_ATTRIBUTES(type, name, ...) \
    static inline type name(__VA_ARGS__) { errno = ENOTSUP; return -1; }
#ifdef __clang__
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wunused-parameter"
#endif
MINUX_NO_ATTRIBUTES(int, setxattr, const char *p, const char *n, const void *v, size_t s, int f)
MINUX_NO_ATTRIBUTES(int, fsetxattr, int p, const char *n, const void *v, size_t s, int f)
MINUX_NO_ATTRIBUTES(ssize_t, getxattr, const char *p, const char *n, void *v, size_t s)
MINUX_NO_ATTRIBUTES(ssize_t, fgetxattr, int p, const char *n, void *v, size_t s)
MINUX_NO_ATTRIBUTES(ssize_t, listxattr, const char *p, char *v, size_t s)
MINUX_NO_ATTRIBUTES(ssize_t, flistxattr, int p, char *v, size_t s)
MINUX_NO_ATTRIBUTES(int, removexattr, const char *p, const char *n)
MINUX_NO_ATTRIBUTES(int, fremovexattr, int p, const char *n)
#ifdef __clang__
#pragma clang diagnostic pop
#endif
#undef MINUX_NO_ATTRIBUTES
