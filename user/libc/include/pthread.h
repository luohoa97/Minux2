/* Part of Minux's C library. */
#pragma once

#include <sched.h>
#include <signal.h>
#include <stddef.h>
#include <sys/types.h>
#include <time.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Only programs that start with a first thread for this can have more, see threads.rs.
 * In others, pthread_create fails, and everything else works for the one thread. */

typedef unsigned long pthread_t;
typedef unsigned pthread_key_t;
typedef int pthread_once_t;
typedef struct { unsigned long all[5]; } pthread_mutex_t;
typedef int pthread_mutexattr_t;
typedef struct { unsigned long all[6]; } pthread_cond_t;
typedef int pthread_condattr_t;
typedef struct { unsigned long all[7]; } pthread_rwlock_t;
typedef int pthread_rwlockattr_t;
typedef struct { unsigned long all[7]; } pthread_attr_t;
typedef struct { unsigned all[8]; } pthread_barrier_t;
typedef int pthread_barrierattr_t;
typedef unsigned pthread_spinlock_t;

#define PTHREAD_ONCE_INIT 0
#define PTHREAD_MUTEX_INITIALIZER {{0}}
#define PTHREAD_COND_INITIALIZER {{0}}
#define PTHREAD_RWLOCK_INITIALIZER {{0}}

#define PTHREAD_MUTEX_NORMAL 0
#define PTHREAD_MUTEX_DEFAULT 0
#define PTHREAD_MUTEX_RECURSIVE 1
#define PTHREAD_MUTEX_ERRORCHECK 2

#define PTHREAD_CREATE_JOINABLE 0
#define PTHREAD_CREATE_DETACHED 1
#define PTHREAD_BARRIER_SERIAL_THREAD (-1)

/* Only the first of each pair works. The functions for the other one fail. */
#define PTHREAD_PROCESS_PRIVATE 0
#define PTHREAD_PROCESS_SHARED 1
#define PTHREAD_MUTEX_STALLED 0
#define PTHREAD_MUTEX_ROBUST 1
#define PTHREAD_PRIO_NONE 0
#define PTHREAD_PRIO_INHERIT 1
#define PTHREAD_PRIO_PROTECT 2
#define PTHREAD_SCOPE_SYSTEM 0
#define PTHREAD_SCOPE_PROCESS 1

int pthread_create(pthread_t *thread, const pthread_attr_t *how, void *(*function)(void *),
                   void *argument);
int pthread_join(pthread_t thread, void **result);
int pthread_detach(pthread_t thread);
void pthread_exit(void *result) __attribute__((noreturn));
pthread_t pthread_self(void);
/* Nothing can cancel a thread. */
#define PTHREAD_CANCEL_ENABLE 0
#define PTHREAD_CANCEL_DISABLE 1
#define PTHREAD_CANCEL_DEFERRED 0
#define PTHREAD_CANCEL_ASYNCHRONOUS 1
#define PTHREAD_CANCELED ((void *)-1)
/* Threads can't be cancelled here, so this fails. */
int pthread_cancel(pthread_t thread);
int pthread_setcancelstate(int state, int *old);
int pthread_setcanceltype(int type, int *old);
void pthread_testcancel(void);

/* What to do if the thread ends between these two, which must be in the same block. */
struct minux_cleanup {
    void (*function)(void *);
    void *argument;
    struct minux_cleanup *next;
};
void _pthread_cleanup_push(struct minux_cleanup *cleanup);
void _pthread_cleanup_pop(struct minux_cleanup *cleanup, int run);
#define pthread_cleanup_push(wanted, with)            \
    do {                                              \
        struct minux_cleanup minux_this_cleanup;      \
        minux_this_cleanup.function = (wanted);       \
        minux_this_cleanup.argument = (with);         \
        _pthread_cleanup_push(&minux_this_cleanup)
#define pthread_cleanup_pop(run)                      \
        _pthread_cleanup_pop(&minux_this_cleanup, (run)); \
    } while (0)
int pthread_equal(pthread_t a, pthread_t b);
int pthread_setname_np(pthread_t thread, const char *name);
int pthread_getschedparam(pthread_t thread, int *kind, struct sched_param *result);
int pthread_setschedparam(pthread_t thread, int kind, const struct sched_param *priority);
int pthread_getname_np(pthread_t thread, char *result, size_t size);
int pthread_atfork(void (*prepare)(void), void (*parent)(void), void (*child)(void));

int pthread_attr_init(pthread_attr_t *how);
int pthread_attr_destroy(pthread_attr_t *how);
int pthread_attr_setstacksize(pthread_attr_t *how, size_t size);
int pthread_attr_getstacksize(const pthread_attr_t *how, size_t *size);
int pthread_attr_setdetachstate(pthread_attr_t *how, int state);
int pthread_attr_getdetachstate(const pthread_attr_t *how, int *state);
int pthread_attr_setguardsize(pthread_attr_t *how, size_t size);
int pthread_attr_setscope(pthread_attr_t *how, int scope);
int pthread_attr_getscope(const pthread_attr_t *how, int *scope);
int pthread_attr_getguardsize(const pthread_attr_t *how, size_t *size);
int pthread_attr_getstack(const pthread_attr_t *how, void **start, size_t *size);
int pthread_getattr_np(pthread_t thread, pthread_attr_t *how);

int pthread_once(pthread_once_t *once, void (*function)(void));
int pthread_key_create(pthread_key_t *key, void (*clean_up)(void *));
int pthread_key_delete(pthread_key_t key);
void *pthread_getspecific(pthread_key_t key);
int pthread_setspecific(pthread_key_t key, const void *value);

int pthread_mutexattr_init(pthread_mutexattr_t *how);
int pthread_mutexattr_destroy(pthread_mutexattr_t *how);
int pthread_mutexattr_settype(pthread_mutexattr_t *how, int type);
int pthread_mutexattr_gettype(const pthread_mutexattr_t *how, int *type);
int pthread_mutexattr_setpshared(pthread_mutexattr_t *how, int shared);
int pthread_mutexattr_getpshared(const pthread_mutexattr_t *how, int *shared);
int pthread_mutexattr_setrobust(pthread_mutexattr_t *how, int robust);
int pthread_mutexattr_getrobust(const pthread_mutexattr_t *how, int *robust);
int pthread_mutexattr_setprotocol(pthread_mutexattr_t *how, int protocol);
int pthread_mutexattr_getprotocol(const pthread_mutexattr_t *how, int *protocol);
int pthread_mutex_init(pthread_mutex_t *mutex, const pthread_mutexattr_t *how);
int pthread_mutex_destroy(pthread_mutex_t *mutex);
int pthread_mutex_lock(pthread_mutex_t *mutex);
int pthread_mutex_trylock(pthread_mutex_t *mutex);
int pthread_mutex_clocklock(pthread_mutex_t *mutex, clockid_t clock, const struct timespec *end);
int pthread_cond_clockwait(pthread_cond_t *condition, pthread_mutex_t *mutex, clockid_t clock,
                           const struct timespec *end);
int pthread_mutex_timedlock(pthread_mutex_t *mutex, const struct timespec *end);
int pthread_mutex_unlock(pthread_mutex_t *mutex);

int pthread_condattr_init(pthread_condattr_t *how);
int pthread_condattr_destroy(pthread_condattr_t *how);
int pthread_condattr_setclock(pthread_condattr_t *how, clockid_t clock);
int pthread_condattr_getclock(const pthread_condattr_t *how, clockid_t *clock);
int pthread_condattr_setpshared(pthread_condattr_t *how, int shared);
int pthread_condattr_getpshared(const pthread_condattr_t *how, int *shared);
int pthread_cond_init(pthread_cond_t *condition, const pthread_condattr_t *how);
int pthread_cond_destroy(pthread_cond_t *condition);
int pthread_cond_signal(pthread_cond_t *condition);
int pthread_cond_broadcast(pthread_cond_t *condition);
int pthread_cond_wait(pthread_cond_t *condition, pthread_mutex_t *mutex);
int pthread_cond_timedwait(pthread_cond_t *condition, pthread_mutex_t *mutex,
                           const struct timespec *end);

int pthread_rwlock_init(pthread_rwlock_t *lock, const pthread_rwlockattr_t *how);
int pthread_rwlock_destroy(pthread_rwlock_t *lock);
int pthread_rwlock_rdlock(pthread_rwlock_t *lock);
int pthread_rwlock_tryrdlock(pthread_rwlock_t *lock);
int pthread_rwlock_wrlock(pthread_rwlock_t *lock);
int pthread_rwlock_trywrlock(pthread_rwlock_t *lock);
int pthread_rwlock_timedrdlock(pthread_rwlock_t *lock, const struct timespec *end);
int pthread_rwlock_timedwrlock(pthread_rwlock_t *lock, const struct timespec *end);
int pthread_rwlock_unlock(pthread_rwlock_t *lock);
int pthread_rwlockattr_init(pthread_rwlockattr_t *how);
int pthread_rwlockattr_destroy(pthread_rwlockattr_t *how);
int pthread_rwlockattr_setpshared(pthread_rwlockattr_t *how, int shared);
int pthread_rwlockattr_getpshared(const pthread_rwlockattr_t *how, int *shared);

int pthread_barrier_init(pthread_barrier_t *barrier, const pthread_barrierattr_t *how,
                         unsigned count);
int pthread_barrier_destroy(pthread_barrier_t *barrier);
int pthread_barrier_wait(pthread_barrier_t *barrier);
int pthread_barrierattr_init(pthread_barrierattr_t *how);
int pthread_barrierattr_destroy(pthread_barrierattr_t *how);
int pthread_barrierattr_setpshared(pthread_barrierattr_t *how, int shared);
int pthread_barrierattr_getpshared(const pthread_barrierattr_t *how, int *shared);

int pthread_spin_init(pthread_spinlock_t *lock, int shared);
int pthread_spin_destroy(pthread_spinlock_t *lock);
int pthread_spin_lock(pthread_spinlock_t *lock);
int pthread_spin_trylock(pthread_spinlock_t *lock);
int pthread_spin_unlock(pthread_spinlock_t *lock);

#ifdef __cplusplus
}
#endif
