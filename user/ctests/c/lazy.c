/* Memory that a program reserves, and only takes once it uses it. */
#ifdef __linux__
#define _GNU_SOURCE
#endif
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#ifndef __linux__
#include <minux/jit.h>
#endif

#include "tests.h"

#define KB ((size_t)1 << 10)
#define MB (KB << 10)
#define GB (MB << 10)
#define PAGE (4 * KB)
#define RW (PROT_READ | PROT_WRITE)
#define ANYWHERE (MAP_PRIVATE | MAP_ANONYMOUS)

static unsigned char *map(void *where, size_t size, int protection, int flags) {
    return mmap(where, size, protection, ANYWHERE | flags, -1, 0);
}

static int fails(int result, int why) { return result == -1 && errno == why; }

/* Whether each page starts with this byte. */
static int is_all(const unsigned char *start, size_t size, unsigned char byte) {
    for (size_t i = 0; i < size; i += PAGE)
        if (start[i] != byte)
            return 0;
    return 1;
}

static void fill(unsigned char *start, size_t size, unsigned char byte) {
    for (size_t i = 0; i < size; i += PAGE) start[i] = byte;
}

/* As browsers do: a lot of addresses, aligned to their size, and memory here and there. */
static void reserve_much(void) {
    unsigned char *all = map(NULL, 64 * GB, PROT_NONE, MAP_NORESERVE);
    CHECK(all != MAP_FAILED);
    unsigned char *cage = (unsigned char *)(((uintptr_t)all + 32 * GB - 1) & ~(32 * GB - 1));
    if (cage != all)
        CHECK(munmap(all, (size_t)(cage - all)) == 0);
    CHECK(munmap(cage + 32 * GB, (size_t)(all + 32 * GB - cage)) == 0);

    for (size_t i = 0; i < 32; i++) {
        unsigned char *part = cage + i * GB + i * PAGE;
        CHECK(mprotect(part, 3 * PAGE, RW) == 0);
        CHECK(is_all(part, 3 * PAGE, 0));
        fill(part, 3 * PAGE, (unsigned char)(i + 1));
    }
    for (size_t i = 0; i < 32; i++)
        CHECK(is_all(cage + i * GB + i * PAGE, 3 * PAGE, (unsigned char)(i + 1)));
    /* What was there stays while nobody can use it. */
    CHECK(mprotect(cage, 32 * GB, PROT_NONE) == 0);
    CHECK(mprotect(cage + GB, 8 * PAGE, PROT_READ) == 0);
    CHECK(is_all(cage + GB + PAGE, 3 * PAGE, 2));
    CHECK(cage[GB] == 0 && cage[GB + 5 * PAGE] == 0);
    CHECK(munmap(cage, 32 * GB) == 0);
}

static void places(void) {
    unsigned char *start = map(NULL, 16 * PAGE, RW, 0);
    fill(start, 16 * PAGE, 1);
    /* In the middle, with new memory. */
    CHECK(map(start + 4 * PAGE, 4 * PAGE, RW, MAP_FIXED) == start + 4 * PAGE);
    CHECK(is_all(start, 4 * PAGE, 1));
    CHECK(is_all(start + 4 * PAGE, 4 * PAGE, 0));
    CHECK(is_all(start + 8 * PAGE, 8 * PAGE, 1));
    CHECK(map(start + 4 * PAGE, PAGE, RW, MAP_FIXED_NOREPLACE) == MAP_FAILED && errno == EEXIST);
    CHECK(map(start + 1, PAGE, RW, MAP_FIXED) == MAP_FAILED && errno == EINVAL);
    CHECK(map(NULL, 0, RW, 0) == MAP_FAILED && errno == EINVAL);

    CHECK(munmap(start + 4 * PAGE, 4 * PAGE) == 0);
    /* It's fine if there is nothing. */
    CHECK(munmap(start + 4 * PAGE, 4 * PAGE) == 0);
    CHECK(fails(mprotect(start, 16 * PAGE, PROT_READ), ENOMEM));
    CHECK(map(start + 5 * PAGE, PAGE, RW, MAP_FIXED_NOREPLACE) == start + 5 * PAGE);
    /* A hint counts if it's free, and something else if it isn't. */
    CHECK(map(start + 6 * PAGE, PAGE, RW, 0) == start + 6 * PAGE);
    unsigned char *other = map(start, PAGE, RW, 0);
    CHECK(other != MAP_FAILED && other != start);
    CHECK(munmap(other, PAGE) == 0);
    CHECK(is_all(start + 8 * PAGE, 8 * PAGE, 1));
    CHECK(munmap(start, 16 * PAGE) == 0);

    /* The same place is free again, and has nothing from before. */
    CHECK(map(start, 16 * PAGE, RW, 0) == start);
    CHECK(is_all(start, 16 * PAGE, 0));
    fill(start, 16 * PAGE, 2);
    CHECK(madvise(start + PAGE, 2 * PAGE, MADV_DONTNEED) == 0);
    CHECK(fails(madvise(start, PAGE, -1), EINVAL));
    CHECK(start[0] == 2 && is_all(start + PAGE, 2 * PAGE, 0) && start[3 * PAGE] == 2);
    CHECK(munmap(start, 16 * PAGE) == 0);
}

/* Writes a function and runs it, over and over in the same place. */
static void compile(void) {
#ifndef __linux__
    CHECK(map(NULL, PAGE, RW | PROT_EXEC, 0) == MAP_FAILED && errno == EACCES);
#endif
    unsigned char *code = map(NULL, 2 * PAGE, RW, 0);
    for (int i = 0; i < 100; i++) {
        /* mov eax, i; ret */
        const unsigned char function[] = {0xb8, (unsigned char)i, 0, 0, 0, 0xc3};
        CHECK(mprotect(code, 2 * PAGE, RW) == 0);
        memcpy(code + PAGE - 3, function, sizeof function);
        CHECK(mprotect(code, 2 * PAGE, PROT_READ | PROT_EXEC) == 0);
        int (*run)(void) = (int (*)(void))(uintptr_t)(code + PAGE - 3);
        CHECK(run() == i);
    }
    CHECK(munmap(code, 2 * PAGE) == 0);
}

#ifndef __linux__
#define COUNT 50

static unsigned char *code_memory;
static atomic_int runs;

/* mov eax, i; ret */
static void write_function(unsigned char *place, int i) {
    const unsigned char function[] = {0xb8, (unsigned char)i, 0, 0, 0, 0xc3};
    memcpy(place, function, sizeof function);
}

static int run(const unsigned char *place) { return ((int (*)(void))(uintptr_t)place)(); }

/* Runs the first function while the other thread writes the next ones. */
static void *run_first(void *stop) {
    while (!atomic_load((atomic_int *)stop)) {
        CHECK(run(code_memory) == 7);
        atomic_fetch_add(&runs, 1);
    }
    return NULL;
}

/* Writes code while other code from the same memory runs, even the same page. */
static void compile_together(void) {
    code_memory = minux_jit_reserve(64 * MB);
    CHECK(code_memory != NULL);
    if (!code_memory)
        return;
    CHECK(mprotect(code_memory, 32 * MB, RW | PROT_EXEC) == 0);
    unsigned char *heap = map(NULL, 256 * MB, RW, MAP_NORESERVE);
    minux_jit_write(1);
    write_function(code_memory, 7);
    minux_jit_write(0);
    CHECK(run(code_memory) == 7);
    atomic_int stop = 0;
    pthread_t thread;
    CHECK(pthread_create(&thread, NULL, run_first, &stop) == 0);
    for (int i = 0; i < COUNT; i++) {
        unsigned char *place = code_memory + 64 + (size_t)i * 5 * PAGE / 4;
        minux_jit_write(1);
        /* All else is still there, with what it had, and what is new stays. */
        unsigned char *other = heap + (size_t)i * 5 * MB;
        CHECK(other[0] == 0);
        other[0] = (unsigned char)i;
        write_function(place, i);
        /* Pages come and go in both views. */
        CHECK(mprotect(other, PAGE, PROT_READ) == 0 && other[0] == i);
        minux_jit_write(0);
        CHECK(run(place) == i && other[0] == i);
        CHECK(munmap(other, PAGE) == 0);
    }
    int before = atomic_load(&runs);
    while (atomic_load(&runs) == before) usleep(1000);
    atomic_store(&stop, 1);
    CHECK(pthread_join(thread, NULL) == 0);
    for (int i = 0; i < COUNT; i++) CHECK(run(code_memory + 64 + (size_t)i * 5 * PAGE / 4) == i);
    CHECK(madvise(code_memory, 32 * MB, MADV_DONTNEED) == 0);
    CHECK(code_memory[0] == 0);
    CHECK(munmap(heap, 256 * MB) == 0 && munmap(code_memory, 64 * MB) == 0);
}
#endif

/* Altogether that's more than the computer has. */
static void give_back(void) {
    for (int i = 0; i < 5; i++) {
        unsigned char *block = map(NULL, 40 * MB, RW, 0);
        CHECK(block != MAP_FAILED);
        if (block == MAP_FAILED)
            return;
        CHECK(is_all(block, 40 * MB, 0));
        fill(block, 40 * MB, 0xaa);
        /* Both ways to give it up. */
        if (i % 2)
            CHECK(madvise(block, 40 * MB, MADV_DONTNEED) == 0);
        if (i % 4 != 3)
            CHECK(munmap(block, 40 * MB) == 0);
    }
    /* `malloc` can have it now. */
    void *large = malloc(40 * MB);
    CHECK(large != NULL);
    free(large);
#ifndef __linux__
    CHECK(map(NULL, 4 * GB, RW, 0) == MAP_FAILED && errno == ENOMEM);
#endif
}

#define THREADS 6
#define SHARED (128 * PAGE)
static unsigned char *shared_memory;
static pthread_barrier_t barrier;

/* All use new pages at the same moment, and each also changes its own all the time. */
static void *use(void *argument) {
    size_t number = (size_t)(uintptr_t)argument;
    for (int round = 0; round < 8; round++) {
        pthread_barrier_wait(&barrier);
        for (size_t i = 0; i < SHARED; i += PAGE)
            __atomic_add_fetch(&shared_memory[i], 1, __ATOMIC_SEQ_CST);
        unsigned char *own = map(NULL, 40 * PAGE, RW, 0);
        double sum = 0;
        for (size_t i = 0; i < 40; i++) {
            /* The number is in a register while the page comes. */
            double value = (double)(number * 100 + i);
            *(double *)(void *)(own + i * PAGE) = value;
            sum += value;
        }
        CHECK(sum == (double)(number * 4000 + 780));
        CHECK(mprotect(own + 10 * PAGE, 10 * PAGE, PROT_READ) == 0);
        CHECK(*(double *)(void *)(own + 15 * PAGE) == (double)(number * 100 + 15));
        CHECK(munmap(own, 40 * PAGE) == 0);
        pthread_barrier_wait(&barrier);
        if (number == 0) {
            CHECK(is_all(shared_memory, SHARED, THREADS));
            CHECK(madvise(shared_memory, SHARED, MADV_DONTNEED) == 0);
        }
    }
    return NULL;
}

static void together(void) {
    shared_memory = map(NULL, SHARED, RW, 0);
    pthread_barrier_init(&barrier, NULL, THREADS);
    pthread_t threads[THREADS];
    for (size_t i = 0; i < THREADS; i++)
        CHECK(pthread_create(&threads[i], NULL, use, (void *)(uintptr_t)i) == 0);
    for (size_t i = 0; i < THREADS; i++) CHECK(pthread_join(threads[i], NULL) == 0);
    CHECK(munmap(shared_memory, SHARED) == 0);
}

static _Alignas(PAGE) unsigned char own_data[3 * PAGE] = {1};
static _Alignas(PAGE) const unsigned char own_constant[PAGE] = {1};

/* What the program was loaded with, not from mmap. */
static void own(void) {
    own_data[PAGE] = 2;
    CHECK(mprotect(own_data + PAGE, PAGE, PROT_READ) == 0);
    CHECK(own_data[0] == 1 && own_data[PAGE] == 2);
    own_data[0] = own_data[2 * PAGE] = 3;
    CHECK(mprotect(own_data + PAGE, PAGE, RW) == 0);
    own_data[PAGE] = 4;
    CHECK(own_data[0] == 3 && own_data[PAGE] == 4 && own_data[2 * PAGE] == 3);
    CHECK(fails(mprotect(own_data + 1, PAGE, PROT_READ), EINVAL));
    /* Constants are the program's own copy, so as on Linux, it may change even those. */
    unsigned char *constant = (unsigned char *)(uintptr_t)own_constant;
    CHECK(mprotect(constant, PAGE, RW) == 0);
    *(volatile unsigned char *)constant = 5;
    CHECK(*(volatile unsigned char *)constant == 5);
    CHECK(fails(mprotect(own_data, PAGE, RW | PROT_EXEC), EACCES));
}

#ifndef __linux__
#define LOADED 64
static _Alignas(PAGE) const volatile unsigned char loaded[LOADED * PAGE] = {1};

/* Threads that write code need what the program was loaded with, all at the same moment. */
static void *use_loaded(void *argument) {
    int sum = 0;
    minux_jit_write(1);
    for (size_t i = 0; i < LOADED; i++) {
        pthread_barrier_wait(&barrier);
        sum += loaded[i * PAGE];
    }
    minux_jit_write(0);
    CHECK(sum == 1);
    return argument;
}

static void load_together(void) {
    pthread_barrier_init(&barrier, NULL, THREADS);
    pthread_t threads[THREADS];
    for (size_t i = 0; i < THREADS; i++)
        CHECK(pthread_create(&threads[i], NULL, use_loaded, NULL) == 0);
    for (size_t i = 0; i < THREADS; i++) CHECK(pthread_join(threads[i], NULL) == 0);
}
#endif

int test_lazy(void) {
    own();
    reserve_much();
    places();
    compile();
#ifndef __linux__
    compile_together();
    load_together();
#endif
    give_back();
    together();
    return failures;
}

#ifndef __linux__
/* Ends the program: a thread that runs code can't write to it. */
int test_code_guard(void) {
    unsigned char *code = minux_jit_reserve(PAGE);
    CHECK(mprotect(code, PAGE, RW | PROT_EXEC) == 0);
    minux_jit_write(1);
    code[0] = 0xc3;
    minux_jit_write(0);
    ((void (*)(void))(uintptr_t)code)();
    printf("the protected code is next\n");
    fflush(stdout);
    code[0] = 0;
    return 1;
}
#endif

/* Ends the program. */
int test_guard(void) {
    unsigned char *start = map(NULL, 3 * PAGE, RW, 0);
    CHECK(mprotect(start + PAGE, PAGE, PROT_NONE) == 0);
    start[0] = 1;
    start[2 * PAGE] = 1;
    printf("the guard page is next\n");
    fflush(stdout);
    start[PAGE] = 1;
    return 1;
}

/* Programs stop themselves like this when something is wrong. */
int test_trap(void) {
    printf("the trap is next\n");
    fflush(stdout);
    __builtin_trap();
}

/* The same with a variable, which a program may protect once it is set. */
int test_own_guard(void) {
    CHECK(mprotect(own_data + PAGE, PAGE, PROT_READ) == 0);
    own_data[0] = 1;
    own_data[2 * PAGE] = own_data[PAGE];
    printf("the protected variable is next\n");
    fflush(stdout);
    own_data[PAGE] = 1;
    return 1;
}
