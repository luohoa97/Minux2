// The few functions of the C++ library that Mesa needs. Programs in C++ have the real ones,
// so all of these give way to others.

#include <pthread.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>

#define GIVES_WAY __attribute__((weak))

static void *allocate(size_t size) {
    void *memory = malloc(size ? size : 1);
    if (!memory)
        abort();
    return memory;
}

GIVES_WAY void *operator new(size_t size) { return allocate(size); }
GIVES_WAY void *operator new[](size_t size) { return allocate(size); }
GIVES_WAY void operator delete(void *memory) noexcept { free(memory); }
GIVES_WAY void operator delete[](void *memory) noexcept { free(memory); }
GIVES_WAY void operator delete(void *memory, size_t) noexcept { free(memory); }
GIVES_WAY void operator delete[](void *memory, size_t) noexcept { free(memory); }

extern "C" {

GIVES_WAY void __cxa_pure_virtual() { abort(); }

// Where there are no exceptions, a failure ends the program.
GIVES_WAY void give_up(const char *format, ...) __asm__(
    "_ZNSt3__122__libcpp_verbose_abortEPKcz");
void give_up(const char *, ...) { abort(); }

// For `static` variables in functions. The first byte says whether it's done, and the
// compiler looks at that itself.
static pthread_mutex_t guards = PTHREAD_MUTEX_INITIALIZER;

GIVES_WAY int __cxa_guard_acquire(uint8_t *done) {
    pthread_mutex_lock(&guards);
    if (!*done)
        return 1;
    pthread_mutex_unlock(&guards);
    return 0;
}

GIVES_WAY void __cxa_guard_release(uint8_t *done) {
    __atomic_store_n(done, 1, __ATOMIC_RELEASE);
    pthread_mutex_unlock(&guards);
}

// `std::mutex`, which is nothing but one from C there.
GIVES_WAY void mutex_lock(pthread_mutex_t *mutex) __asm__("_ZNSt3__15mutex4lockEv");
void mutex_lock(pthread_mutex_t *mutex) { pthread_mutex_lock(mutex); }
GIVES_WAY void mutex_unlock(pthread_mutex_t *mutex) __asm__("_ZNSt3__15mutex6unlockEv");
void mutex_unlock(pthread_mutex_t *mutex) { pthread_mutex_unlock(mutex); }
GIVES_WAY void mutex_end(pthread_mutex_t *mutex) __asm__("_ZNSt3__15mutexD1Ev");
void mutex_end(pthread_mutex_t *mutex) { pthread_mutex_destroy(mutex); }

// For the size of a hash table.
GIVES_WAY size_t next_prime(size_t from) __asm__("_ZNSt3__112__next_primeEm");
size_t next_prime(size_t from) {
    if (from <= 2)
        return from;
    for (size_t number = from | 1;; number += 2) {
        size_t factor = 3;
        while (factor * factor <= number && number % factor)
            factor += 2;
        if (factor * factor > number)
            return number;
    }
}

}
