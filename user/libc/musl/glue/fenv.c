/* The CPU's settings for fractions. All of them are in SSE's register, because nothing here
   uses the older x87 unit: a `long double` is a double. */

#include <fenv.h>

static unsigned get(void) { return __builtin_ia32_stmxcsr(); }
static void set(unsigned value) { __builtin_ia32_ldmxcsr(value); }

int feclearexcept(int which) {
    set(get() & ~(which & FE_ALL_EXCEPT));
    return 0;
}

int feraiseexcept(int which) {
    set(get() | (which & FE_ALL_EXCEPT));
    return 0;
}

int fetestexcept(int which) { return get() & which & FE_ALL_EXCEPT; }

/* The numbers for how to round are the x87's, three bits lower. */
int fegetround(void) { return get() >> 3 & FE_TOWARDZERO; }

hidden int __fesetround(int how) {
    set((get() & ~(FE_TOWARDZERO << 3)) | how << 3);
    return 0;
}

int fegetenv(fenv_t *result) {
    *result = (fenv_t){.__mxcsr = get()};
    return 0;
}

int fesetenv(const fenv_t *from) {
    set(from == FE_DFL_ENV ? 0x1f80 : from->__mxcsr);
    return 0;
}
