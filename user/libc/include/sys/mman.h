/* Part of Minux's C library. */
#pragma once

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PROT_NONE 0
#define PROT_READ 1
#define PROT_WRITE 2
#define PROT_EXEC 4

#define MAP_SHARED 1
#define MAP_PRIVATE 2
#define MAP_FIXED 0x10
#define MAP_ANONYMOUS 0x20
#define MAP_ANON MAP_ANONYMOUS
#define MAP_NORESERVE 0x4000
#define MAP_STACK 0x20000
#define MAP_FIXED_NOREPLACE 0x100000
#define MAP_FAILED ((void *)-1)

#define MADV_NORMAL 0
#define MADV_RANDOM 1
#define MADV_SEQUENTIAL 2
#define MADV_WILLNEED 3
#define MADV_DONTNEED 4
#define MADV_FREE 8

#define MS_ASYNC 1
#define MS_SYNC 4

#define MFD_CLOEXEC 1u
#define MFD_ALLOW_SEALING 2u
/* Only on Minux: programs with windows share all other memory with the compositor. */
#define MFD_MINUX_OWN 0x40000000u

/* A mapped file is a copy, except for memory from memfd_create or shm_open. Other memory
 * only takes room once the program uses it. Nothing is writable and executable at once. */
void *mmap(void *hint, size_t size, int protection, int flags, int file, off_t offset);
int munmap(void *start, size_t size);
/* Memory never leaves, so there is nothing to do. */
int mlock(const void *start, size_t size);
int munlock(const void *start, size_t size);
int memfd_create(const char *name, unsigned flags);
/* Only this program sees the names. */
int shm_open(const char *name, int flags, mode_t mode);
int shm_unlink(const char *name);
int msync(void *start, size_t size, int flags);
int mprotect(void *start, size_t size, int protection);
int madvise(void *start, size_t size, int advice);

#ifdef __cplusplus
}
#endif
