/* `threads.h` from C11, on top of `pthread.h`. */

#include <errno.h>
#include <sched.h>
#include <stdint.h>
#include <stdlib.h>
#include <threads.h>

static int answer(int error) {
    switch (error) {
    case 0: return thrd_success;
    case EBUSY: return thrd_busy;
    case ENOMEM: return thrd_nomem;
    case ETIMEDOUT: return thrd_timedout;
    default: return thrd_error;
    }
}

/* The function returns a number here, and not a pointer. */
struct start {
    thrd_start_t function;
    void *argument;
};

static void *begin(void *data) {
    struct start start = *(struct start *)data;

    free(data);
    return (void *)(intptr_t)start.function(start.argument);
}

int thrd_create(thrd_t *thread, thrd_start_t function, void *argument) {
    struct start *start = malloc(sizeof *start);
    int error;

    if (!start)
        return thrd_nomem;
    *start = (struct start){function, argument};
    error = pthread_create(thread, 0, begin, start);
    if (error)
        free(start);
    return answer(error);
}

void thrd_exit(int result) { pthread_exit((void *)(intptr_t)result); }
int thrd_detach(thrd_t thread) { return answer(pthread_detach(thread)); }

int thrd_join(thrd_t thread, int *result) {
    void *pointer;
    int error = pthread_join(thread, &pointer);

    if (!error && result)
        *result = (int)(intptr_t)pointer;
    return answer(error);
}

int thrd_sleep(const struct timespec *time, struct timespec *rest) {
    if (!nanosleep(time, rest))
        return 0;
    return errno == EINTR ? -1 : -2;
}

void thrd_yield(void) { sched_yield(); }
thrd_t thrd_current(void) { return pthread_self(); }
int thrd_equal(thrd_t a, thrd_t b) { return a == b; }

void call_once(once_flag *once, void (*function)(void)) { pthread_once(once, function); }

int mtx_init(mtx_t *mutex, int type) {
    pthread_mutexattr_t how = type & mtx_recursive ? PTHREAD_MUTEX_RECURSIVE : PTHREAD_MUTEX_NORMAL;

    return answer(pthread_mutex_init(mutex, &how));
}

void mtx_destroy(mtx_t *mutex) { pthread_mutex_destroy(mutex); }
int mtx_lock(mtx_t *mutex) { return answer(pthread_mutex_lock(mutex)); }
int mtx_timedlock(mtx_t *restrict mutex, const struct timespec *restrict end) {
    return answer(pthread_mutex_timedlock(mutex, end));
}
int mtx_trylock(mtx_t *mutex) { return answer(pthread_mutex_trylock(mutex)); }
int mtx_unlock(mtx_t *mutex) { return answer(pthread_mutex_unlock(mutex)); }

int cnd_init(cnd_t *condition) { return answer(pthread_cond_init(condition, 0)); }
void cnd_destroy(cnd_t *condition) { pthread_cond_destroy(condition); }
int cnd_signal(cnd_t *condition) { return answer(pthread_cond_signal(condition)); }
int cnd_broadcast(cnd_t *condition) { return answer(pthread_cond_broadcast(condition)); }
int cnd_wait(cnd_t *condition, mtx_t *mutex) { return answer(pthread_cond_wait(condition, mutex)); }
int cnd_timedwait(cnd_t *restrict condition, mtx_t *restrict mutex,
                  const struct timespec *restrict end) {
    return answer(pthread_cond_timedwait(condition, mutex, end));
}

int tss_create(tss_t *key, tss_dtor_t clean_up) {
    return answer(pthread_key_create(key, clean_up));
}
void tss_delete(tss_t key) { pthread_key_delete(key); }
void *tss_get(tss_t key) { return pthread_getspecific(key); }
int tss_set(tss_t key, void *value) { return answer(pthread_setspecific(key, value)); }
