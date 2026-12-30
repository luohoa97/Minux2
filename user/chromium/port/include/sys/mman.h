/* What Linux's header has and Minux has not. */
#pragma once
#include_next <sys/mman.h>
#include <errno.h>
#ifndef MREMAP_MAYMOVE
#define MREMAP_MAYMOVE 1
#define MREMAP_FIXED 2
#define MREMAP_DONTUNMAP 4
#ifdef __cplusplus
extern "C++" {
template <typename... More>
inline void* mremap(void*, size_t, size_t, int, More...) {
  errno = ENOSYS;
  return MAP_FAILED;
}
}
#else
static inline void *mremap(void *old, size_t length, size_t now, int how, ...) {
  (void)old, (void)length, (void)now, (void)how;
  errno = ENOSYS;
  return MAP_FAILED;
}
#endif
#endif

/* The C library takes these as hints, and refuses REMOVE and both POPULATE. */
#define MADV_REMOVE 9
#define MADV_DONTFORK 10
#define MADV_DOFORK 11
#define MADV_HUGEPAGE 14
#define MADV_NOHUGEPAGE 15
#define MADV_DONTDUMP 16
#define MADV_DODUMP 17
#define MADV_COLD 20
#define MADV_PAGEOUT 21
#define MADV_POPULATE_READ 22
#define MADV_POPULATE_WRITE 23
#define MAP_SHARED_VALIDATE 3
#define MAP_POPULATE 0x8000
#define MAP_NONBLOCK 0x10000
#define MAP_STACK 0x20000
#define MAP_HUGETLB 0x40000
#define MAP_GROWSDOWN 0x100
#define MAP_LOCKED 0x2000
#define MAP_DENYWRITE 0x800
#define MAP_EXECUTABLE 0x1000
#define MAP_32BIT 0x40
static inline int mincore(void *start, size_t size, unsigned char *result) {
  (void)start, (void)size, (void)result;
  errno = ENOSYS;
  return -1;
}

/* Minux's own header has these since PR 111. */
#ifdef __cplusplus
extern "C" {
#endif
int mlock(const void *start, size_t size);
int munlock(const void *start, size_t size);
#ifdef __cplusplus
}
#endif
