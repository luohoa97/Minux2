/* Part of Minux's C library. Can be included again with another `NDEBUG`. */
#undef assert

#ifdef NDEBUG
#define assert(condition) ((void)0)
#else
#ifdef __cplusplus
extern "C"
#endif
void __assert_fail(const char *what, const char *file, unsigned line, const char *function)
    __attribute__((noreturn));
#define assert(condition) \
    ((condition) ? (void)0 : __assert_fail(#condition, __FILE__, __LINE__, __func__))
#endif

#ifndef __cplusplus
#undef static_assert
#define static_assert _Static_assert
#endif
