/* More than one thread in a program. */
#include <errno.h>
#include <poll.h>
#include <pthread.h>
#include <semaphore.h>
#include <stdint.h>
#include <stdlib.h>
#include <sys/eventfd.h>
#include <unistd.h>

#include "tests.h"

#define THREADS 8
#define ROUNDS 2000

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

int test_threads(void) {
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
    return failures;
}
