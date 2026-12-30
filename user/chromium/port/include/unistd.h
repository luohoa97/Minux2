/* What Linux has and Minux has not. */
#pragma once
#include_next <unistd.h>
#include <errno.h>
static inline ssize_t copy_file_range(int from, off_t *from_at, int to, off_t *to_at,
                                      size_t size, unsigned flags) {
  (void)from, (void)from_at, (void)to, (void)to_at, (void)size, (void)flags;
  errno = ENOSYS;
  return -1;
}
static inline int chroot(const char *path) {
  (void)path;
  errno = EPERM;
  return -1;
}
#define ftruncate64 ftruncate
#define pread64 pread
#define pwrite64 pwrite
#define lseek64 lseek
static inline int setresuid(uid_t real, uid_t now, uid_t saved) {
  (void)real, (void)now, (void)saved;
  errno = EPERM;
  return -1;
}
static inline int setresgid(gid_t real, gid_t now, gid_t saved) {
  (void)real, (void)now, (void)saved;
  errno = EPERM;
  return -1;
}
