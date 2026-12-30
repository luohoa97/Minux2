/* More than one thread in a program. */
#ifdef __linux__
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <sched.h>
#include <semaphore.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/eventfd.h>
#include <sys/socket.h>
#include <threads.h>
#include <unistd.h>

#include "tests.h"

#define THREADS 8
#define ROUNDS 2000
/* Code for Linux makes this call by its number. */
#define LINUX_GETRANDOM 318
long syscall(long number, ...);

static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t condition = PTHREAD_COND_INITIALIZER;
static pthread_rwlock_t shared = PTHREAD_RWLOCK_INITIALIZER;
static pthread_once_t once = PTHREAD_ONCE_INIT;
static pthread_key_t key;
static sem_t semaphore;
static int count, once_count, cleaned, turn;
static __thread int own = 5;
/* This one starts at zero, also for a thread that gets the place of an earlier one. */
static __thread int left;

static void run_once(void) { once_count++; }

static void clean_up(void *value) { __atomic_add_fetch(&cleaned, (int)(long)value, __ATOMIC_SEQ_CST); }

/* Everyone counts, with memory from the heap in between. */
static void *work(void *argument) {
    long number = (long)argument;
    pthread_once(&once, run_once);
    pthread_setspecific(key, argument);
    CHECK(own == 5);
    own = (int)number;
    errno = (int)number;
    for (int i = 0; i < ROUNDS; i++) {
        char *memory = malloc(16 + (size_t)i % 500);
        memory[0] = (char)number;
        pthread_mutex_lock(&mutex);
        int old = count;
        if (i % 100 == 0) sched_yield();
        count = old + 1;
        pthread_mutex_unlock(&mutex);
        CHECK(memory[0] == (char)number);
        free(memory);
    }
    CHECK(own == number);
    CHECK(errno == number);
    CHECK(pthread_getspecific(key) == argument);
    return (void *)(number * 10);
}

static void *take_turns(void *argument) {
    int mine = (int)(long)argument;
    for (int i = 0; i < 100; i++) {
        pthread_mutex_lock(&mutex);
        while (turn % 2 != mine) pthread_cond_wait(&condition, &mutex);
        turn++;
        pthread_cond_broadcast(&condition);
        pthread_mutex_unlock(&mutex);
    }
    return NULL;
}

static void *write_shared(void *argument) {
    for (int i = 0; i < 100; i++) {
        pthread_rwlock_wrlock(&shared);
        int *pair = argument;
        pair[0]++;
        sched_yield();
        pair[1]++;
        pthread_rwlock_unlock(&shared);
    }
    return NULL;
}

static void *read_until_end(void *argument) {
    char text[4];
    return (void *)read((int)(long)argument, text, sizeof text);
}

static void *post_later(void *argument) {
    poll(NULL, 0, 20);
    uint64_t one = 1;
    CHECK(write((int)(long)argument, &one, sizeof one) == sizeof one);
    poll(NULL, 0, 20);
    sem_post(&semaphore);
    return NULL;
}

/* Memory has to come back, or this runs out. */
static void *nothing(void *argument) { return left++ == 0 ? argument : NULL; }

/* All of them meet, again and again, and only one of them hears that it was the last. */
#define MEETINGS 50
static int arrived[MEETINGS], lasts;

static void *meet(void *barrier) {
    for (int i = 0; i < MEETINGS; i++) {
        __atomic_add_fetch(&arrived[i], 1, __ATOMIC_SEQ_CST);
        int result = pthread_barrier_wait(barrier);
        CHECK(result == 0 || result == PTHREAD_BARRIER_SERIAL_THREAD);
        CHECK(arrived[i] == 4);
        if (result) __atomic_add_fetch(&lasts, 1, __ATOMIC_SEQ_CST);
    }
    return NULL;
}

/* The last one to push is the first to run. */
static int order;
static void note(void *digit) { order = order * 10 + (int)(long)digit; }

static void *leave_early(void *argument) {
    pthread_cleanup_push(note, (void *)1);
    pthread_cleanup_push(note, (void *)2);
    pthread_cleanup_push(note, (void *)3);
    pthread_cleanup_pop(1);
    pthread_cleanup_push(note, (void *)4);
    pthread_cleanup_pop(0);
    pthread_exit(argument);
    pthread_cleanup_pop(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *hold_shared(void *argument) {
    pthread_rwlock_wrlock(&shared);
    sem_post(&semaphore);
    sem_wait(argument);
    pthread_rwlock_unlock(&shared);
    return NULL;
}

static struct timespec soon(void) {
    struct timespec end;
    clock_gettime(CLOCK_REALTIME, &end);
    end.tv_nsec += 30 * 1000000;
    if (end.tv_nsec >= 1000000000) {
        end.tv_nsec -= 1000000000;
        end.tv_sec++;
    }
    return end;
}

static void test_rare_parts(void) {
    pthread_t threads[4];
    void *result;
    int value;

    pthread_barrier_t barrier;
    CHECK(pthread_barrier_init(&barrier, NULL, 0) == EINVAL);
    CHECK(pthread_barrier_init(&barrier, NULL, 4) == 0);
    for (int i = 0; i < 4; i++) pthread_create(&threads[i], NULL, meet, &barrier);
    for (int i = 0; i < 4; i++) pthread_join(threads[i], NULL);
    CHECK(lasts == MEETINGS);
    CHECK(pthread_barrier_destroy(&barrier) == 0);

    pthread_create(&threads[0], NULL, leave_early, &order);
    CHECK(pthread_join(threads[0], &result) == 0 && result == &order);
    CHECK(order == 321);

    sem_t done;
    sem_init(&done, 0, 0);
    pthread_create(&threads[0], NULL, hold_shared, &done);
    sem_wait(&semaphore);
    struct timespec end = soon();
    CHECK(pthread_rwlock_timedrdlock(&shared, &end) == ETIMEDOUT);
    end = soon();
    CHECK(pthread_rwlock_timedwrlock(&shared, &end) == ETIMEDOUT);
    sem_post(&done);
    pthread_join(threads[0], NULL);
    end = soon();
    CHECK(pthread_rwlock_timedwrlock(&shared, &end) == 0 && pthread_rwlock_unlock(&shared) == 0);
    sem_post(&done);
    sem_post(&done);
    CHECK(sem_getvalue(&done, &value) == 0 && value == 2);

    pthread_spinlock_t spin;
    pthread_spin_init(&spin, PTHREAD_PROCESS_PRIVATE);
    CHECK(pthread_spin_lock(&spin) == 0 && pthread_spin_trylock(&spin) == EBUSY);
    CHECK(pthread_spin_unlock(&spin) == 0 && pthread_spin_trylock(&spin) == 0);

    pthread_mutexattr_t how;
    pthread_mutexattr_init(&how);
    CHECK(pthread_mutexattr_gettype(&how, &value) == 0 && value == PTHREAD_MUTEX_DEFAULT);
    pthread_mutexattr_settype(&how, PTHREAD_MUTEX_ERRORCHECK);
    CHECK(pthread_mutexattr_gettype(&how, &value) == 0 && value == PTHREAD_MUTEX_ERRORCHECK);
    pthread_condattr_t clock;
    clockid_t which;
    pthread_condattr_init(&clock);
    CHECK(pthread_condattr_getclock(&clock, &which) == 0 && which == CLOCK_REALTIME);
    CHECK(pthread_condattr_setclock(&clock, CLOCK_MONOTONIC) == 0);
    CHECK(pthread_condattr_getclock(&clock, &which) == 0 && which == CLOCK_MONOTONIC);
    CHECK(pthread_condattr_setclock(&clock, CLOCK_PROCESS_CPUTIME_ID) == EINVAL);
#ifndef __linux__
    /* No memory is shared with other programs like that, and it says so. */
    CHECK(pthread_mutexattr_setpshared(&how, PTHREAD_PROCESS_SHARED) != 0);
    CHECK(pthread_mutexattr_setrobust(&how, PTHREAD_MUTEX_ROBUST) != 0);
#endif
}

/* The same things by the names that C11 has for them. */
static once_flag c11_once = ONCE_FLAG_INIT;
static mtx_t c11_mutex;
static cnd_t c11_condition;
static tss_t c11_key;
static int c11_count, c11_cleaned;
static void c11_clean_up(void *value) { c11_cleaned += value == &c11_count; }

static int c11_work(void *argument) {
    call_once(&c11_once, run_once);
    tss_set(c11_key, &c11_count);
    CHECK(tss_get(c11_key) == &c11_count);
    mtx_lock(&c11_mutex);
    c11_count++;
    cnd_signal(&c11_condition);
    mtx_unlock(&c11_mutex);
    if (argument) thrd_exit(-7);
    return 7;
}

static void test_c11(void) {
    thrd_t a, b;
    int one, other, before = once_count;
    struct timespec end = soon();

    CHECK(mtx_init(&c11_mutex, mtx_timed) == thrd_success);
    CHECK(cnd_init(&c11_condition) == thrd_success);
    CHECK(tss_create(&c11_key, c11_clean_up) == thrd_success);
    mtx_lock(&c11_mutex);
    CHECK(mtx_trylock(&c11_mutex) == thrd_busy);
    CHECK(cnd_timedwait(&c11_condition, &c11_mutex, &end) == thrd_timedout);
    CHECK(thrd_create(&a, c11_work, NULL) == thrd_success);
    CHECK(thrd_create(&b, c11_work, &one) == thrd_success);
    while (c11_count < 2) cnd_wait(&c11_condition, &c11_mutex);
    mtx_unlock(&c11_mutex);
    CHECK(thrd_join(a, &one) == thrd_success && one == 7);
    CHECK(thrd_join(b, &other) == thrd_success && other == -7);
    CHECK(once_count == before + 1 && c11_cleaned == 2);
    CHECK(thrd_equal(thrd_current(), thrd_current()) && !thrd_equal(thrd_current(), a));
    CHECK(thrd_sleep(&(struct timespec){0, 1000000}, NULL) == 0);
}

/* More threads at once than the whole system could have before. */
#define MANY 120

static void *wait_for_all(void *barrier) {
    pthread_barrier_wait(barrier);
    return barrier;
}

static void have_many(void) {
    pthread_t threads[MANY];
    pthread_barrier_t barrier;
    pthread_attr_t small;
    pthread_attr_init(&small);
    pthread_attr_setstacksize(&small, 16384);
    CHECK(pthread_barrier_init(&barrier, NULL, MANY + 1) == 0);
    for (int i = 0; i < MANY; i++)
        CHECK(pthread_create(&threads[i], &small, wait_for_all, &barrier) == 0);
    pthread_barrier_wait(&barrier);
    for (int i = 0; i < MANY; i++) {
        void *result;
        CHECK(pthread_join(threads[i], &result) == 0 && result == &barrier);
    }
    pthread_attr_destroy(&small);
    pthread_barrier_destroy(&barrier);
}

/* Threads are all of one kind, and the calls that ask for another say no. */
static void test_kinds(void) {
    cpu_set_t cpus;
    CHECK(sched_getaffinity(0, sizeof cpus, &cpus) == 0);
    CHECK(CPU_COUNT(&cpus) == sysconf(_SC_NPROCESSORS_ONLN) && CPU_ISSET(0, &cpus));
    CHECK(sched_getaffinity(0, 1, &cpus) == -1 && errno == EINVAL);
    struct sched_param priority = {5};
    int kind = -1;
    CHECK(pthread_getschedparam(pthread_self(), &kind, &priority) == 0);
    CHECK(kind == SCHED_OTHER && priority.sched_priority == 0);
    CHECK(pthread_setschedparam(pthread_self(), kind, &priority) == 0);
    priority.sched_priority = 1;
    CHECK(pthread_setschedparam(pthread_self(), SCHED_RR, &priority) == EPERM);

    unsigned char random[1000] = {0};
    int filled = 0;
    CHECK(syscall(LINUX_GETRANDOM, random, sizeof random, 0) == sizeof random);
    for (size_t i = 0; i < sizeof random; i++) filled += random[i] != 0;
    CHECK(filled > 900);
}

int test_threads(void) {
    have_many();
    pthread_t threads[THREADS];
    void *result;
    CHECK(pthread_key_create(&key, clean_up) == 0);
    for (long i = 0; i < THREADS; i++) {
        CHECK(pthread_create(&threads[i], NULL, work, (void *)(i + 1)) == 0);
    }
    for (long i = 0; i < THREADS; i++) {
        CHECK(pthread_join(threads[i], &result) == 0);
        CHECK(result == (void *)((i + 1) * 10));
    }
    CHECK(count == THREADS * ROUNDS);
    CHECK(once_count == 1);
    CHECK(cleaned == THREADS * (THREADS + 1) / 2);

    for (long i = 0; i < 2; i++) pthread_create(&threads[i], NULL, take_turns, (void *)i);
    for (int i = 0; i < 2; i++) pthread_join(threads[i], NULL);
    CHECK(turn == 200);

    int pair[2] = {0, 0};
    for (int i = 0; i < 2; i++) pthread_create(&threads[i], NULL, write_shared, pair);
    for (int i = 0; i < 100; i++) {
        pthread_rwlock_rdlock(&shared);
        CHECK(pair[0] == pair[1]);
        pthread_rwlock_unlock(&shared);
        sched_yield();
    }
    for (int i = 0; i < 2; i++) pthread_join(threads[i], NULL);
    CHECK(pair[0] == 200 && pair[1] == 200);

    /* One waits for what another does. */
    int event = eventfd(0, 0);
    CHECK(sem_init(&semaphore, 0, 0) == 0);
    CHECK(sem_trywait(&semaphore) == -1 && errno == EAGAIN);
    pthread_create(&threads[0], NULL, post_later, (void *)(long)event);
    struct pollfd wanted = {event, POLLIN, 0};
    CHECK(poll(&wanted, 1, 5) == 0);
    CHECK(poll(&wanted, 1, 5000) == 1 && wanted.revents == POLLIN);
    CHECK(sem_wait(&semaphore) == 0);
    pthread_join(threads[0], NULL);
    close(event);

    /* The end of a connection wakes who still reads from it. */
    int ends[2];
    void *count = (void *)1;
    CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, ends) == 0);
    pthread_create(&threads[0], NULL, read_until_end, (void *)(long)ends[0]);
    poll(NULL, 0, 20);
    CHECK(shutdown(ends[0], SHUT_RDWR) == 0);
    pthread_join(threads[0], &count);
    CHECK(count == NULL);
    close(ends[0]);
    close(ends[1]);

    /* Nobody signals, so this ends in time. */
    struct timespec start, end;
    clock_gettime(CLOCK_REALTIME, &start);
    end = start;
    end.tv_nsec += 50 * 1000000;
    if (end.tv_nsec >= 1000000000) {
        end.tv_nsec -= 1000000000;
        end.tv_sec++;
    }
    pthread_mutex_lock(&mutex);
    CHECK(pthread_cond_timedwait(&condition, &mutex, &end) == ETIMEDOUT);
    CHECK(pthread_mutex_trylock(&mutex) == EBUSY);
    pthread_mutex_unlock(&mutex);
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    long passed = (now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
    CHECK(passed >= 49 && passed < 2000);

    pthread_mutexattr_t how;
    pthread_mutex_t again;
    pthread_mutexattr_init(&how);
    pthread_mutexattr_settype(&how, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_init(&again, &how);
    CHECK(pthread_mutex_lock(&again) == 0 && pthread_mutex_lock(&again) == 0);
    CHECK(pthread_mutex_unlock(&again) == 0 && pthread_mutex_unlock(&again) == 0);

    pthread_attr_t detached;
    pthread_attr_init(&detached);
    pthread_attr_setdetachstate(&detached, PTHREAD_CREATE_DETACHED);
    for (long i = 0; i < 200; i++) {
        CHECK(pthread_create(&threads[0], NULL, nothing, (void *)i) == 0);
        CHECK(pthread_join(threads[0], &result) == 0 && result == (void *)i);
        CHECK(pthread_create(&threads[0], &detached, nothing, NULL) == 0);
    }
    test_rare_parts();
    test_c11();
    test_kinds();
    return failures;
}
