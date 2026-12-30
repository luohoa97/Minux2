/* What Linux has and Minux has not. */
#pragma once
#include_next <sched.h>
#include <errno.h>
#include <linux/sched.h>
#ifdef __cplusplus
extern "C" {
#endif
static inline int unshare(int what) {
  (void)what;
  errno = ENOSYS;
  return -1;
}
static inline int setns(int which, int what) {
  (void)which, (void)what;
  errno = ENOSYS;
  return -1;
}
static inline int clone(int (*start)(void *), void *stack, int flags, void *argument, ...) {
  (void)start, (void)stack, (void)flags, (void)argument;
  errno = ENOSYS;
  return -1;
}
/* Which cores a thread may run on is up to the kernel. */
typedef struct {
  unsigned long bits[16];
} cpu_set_t;
#define CPU_SETSIZE 1024
#define CPU_ALLOC_SIZE(count) sizeof(cpu_set_t)
#define CPU_ALLOC(count) ((cpu_set_t *)__builtin_calloc(1, sizeof(cpu_set_t)))
#define CPU_FREE(set) __builtin_free(set)
#define CPU_ZERO(set) ((void)(*(set) = (cpu_set_t){{0}}))
#define CPU_SET(core, set) ((void)((set)->bits[(core) / 64] |= 1ul << (core) % 64))
#define CPU_ISSET(core, set) ((int)((set)->bits[(core) / 64] >> (core) % 64 & 1))
static inline int CPU_COUNT_S(size_t size, const cpu_set_t *set) {
  int count = 0;
  (void)size;
  for (int i = 0; i < 16; i++) count += __builtin_popcountl(set->bits[i]);
  return count;
}
#define CPU_COUNT(set) CPU_COUNT_S(sizeof(cpu_set_t), set)
static inline int sched_getaffinity(int thread, size_t size, cpu_set_t *result) {
  (void)thread, (void)size, (void)result;
  errno = ENOSYS;
  return -1;
}
static inline int sched_setaffinity(int thread, size_t size, const cpu_set_t *to) {
  (void)thread, (void)size, (void)to;
  errno = ENOSYS;
  return -1;
}
#ifdef __cplusplus
}
#endif
