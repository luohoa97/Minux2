/* Rust's finished standard library is made for glibc, where some functions have a second name
 * for files over 2 GB. Ours always take 64 bits, with the same layouts as Linux. */
#include <fcntl.h>
#include <stdarg.h>
#include <sys/mman.h>
#include <sys/stat.h>
int open64(const char *path, int flags, ...) {
    va_list rest;
    va_start(rest, flags);
    mode_t mode = flags & O_CREAT ? va_arg(rest, mode_t) : 0;
    va_end(rest);
    return open(path, flags, mode);
}
void *mmap64(void *at, size_t size, int rights, int flags, int file, off_t start) {
    return mmap(at, size, rights, flags, file, start);
}
int fstat64(int file, struct stat *result) { return fstat(file, result); }
