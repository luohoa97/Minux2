/* What Linux has and Minux has not. */
#pragma once
#include_next <pthread.h>

/* Signals between threads don't exist here. */
#ifndef MINUX_PTHREAD_KILL
#define MINUX_PTHREAD_KILL
static inline int pthread_kill(pthread_t thread, int number) {
    (void)thread, (void)number;
    return 38; /* ENOSYS */
}
#endif
#include <sched.h>
static inline int pthread_getaffinity_np(pthread_t thread, size_t size, cpu_set_t *result) {
  (void)thread, (void)size, (void)result;
  return ENOSYS;
}
static inline int pthread_setaffinity_np(pthread_t thread, size_t size, const cpu_set_t *to) {
  (void)thread, (void)size, (void)to;
  return ENOSYS;
}
