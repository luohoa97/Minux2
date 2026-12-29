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
#define MAP_FAILED ((void *)-1)

#define MS_ASYNC 1
#define MS_SYNC 4

#define MFD_CLOEXEC 1u
#define MFD_ALLOW_SEALING 2u

/* A mapped file is a copy, except for memory from memfd_create or shm_open. */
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

#ifdef __cplusplus
}
#endif
