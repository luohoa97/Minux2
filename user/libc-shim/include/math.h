/* Part of Minux's C library. */
#pragma once

/* These have another name for the linker. `float.rs` says why. */
#define MINUX_MATH(result, name, ...) result name(__VA_ARGS__) __asm__("c_" #name)
#define MINUX_BOTH(name) \
    MINUX_MATH(double, name, double x); \
    MINUX_MATH(float, name##f, float x)
#define MINUX_BOTH_PAIRS(name) \
    MINUX_MATH(double, name, double x, double y); \
    MINUX_MATH(float, name##f, float x, float y)

MINUX_BOTH(sin);
MINUX_BOTH(cos);
MINUX_BOTH(tan);
MINUX_BOTH(asin);
MINUX_BOTH(acos);
MINUX_BOTH(atan);
MINUX_BOTH(exp);
MINUX_BOTH(exp2);
MINUX_BOTH(log);
MINUX_BOTH(log2);
MINUX_BOTH(log10);
MINUX_BOTH(sqrt);
MINUX_BOTH(cbrt);
MINUX_BOTH(fabs);
MINUX_BOTH(floor);
MINUX_BOTH(ceil);
MINUX_BOTH(round);
MINUX_BOTH(trunc);
MINUX_BOTH(rint);
MINUX_BOTH_PAIRS(pow);
MINUX_BOTH_PAIRS(atan2);
MINUX_BOTH_PAIRS(fmod);
MINUX_BOTH_PAIRS(hypot);
MINUX_BOTH_PAIRS(copysign);
MINUX_BOTH_PAIRS(fmin);
MINUX_BOTH_PAIRS(fmax);

MINUX_MATH(double, sinh, double x);
MINUX_MATH(double, cosh, double x);
MINUX_MATH(double, tanh, double x);
MINUX_MATH(double, expm1, double x);
MINUX_MATH(double, log1p, double x);
MINUX_MATH(double, ldexp, double x, int power);
MINUX_MATH(double, frexp, double x, int *power);
MINUX_MATH(double, modf, double x, double *whole);
MINUX_MATH(long, lround, double x);
MINUX_MATH(long, lroundf, float x);
MINUX_MATH(long, lrint, double x);
MINUX_MATH(long, lrintf, float x);

void sincos(double x, double *sin, double *cos);
void sincosf(float x, float *sin, float *cos);

#undef MINUX_BOTH_PAIRS
#undef MINUX_BOTH
#undef MINUX_MATH

#define HUGE_VAL __builtin_huge_val()
#define HUGE_VALF __builtin_huge_valf()
#define INFINITY __builtin_inff()
#define NAN __builtin_nanf("")

#define isnan(x) __builtin_isnan(x)
#define isinf(x) __builtin_isinf_sign(x)
#define isfinite(x) __builtin_isfinite(x)
#define isnormal(x) __builtin_isnormal(x)
#define signbit(x) __builtin_signbit(x)

#define M_E 2.7182818284590452354
#define M_LOG2E 1.4426950408889634074
#define M_LOG10E 0.43429448190325182765
#define M_LN2 0.69314718055994530942
#define M_LN10 2.30258509299404568402
#define M_PI 3.14159265358979323846
#define M_PI_2 1.57079632679489661923
#define M_PI_4 0.78539816339744830962
#define M_1_PI 0.31830988618379067154
#define M_2_PI 0.63661977236758134308
#define M_SQRT2 1.41421356237309504880
#define M_SQRT1_2 0.70710678118654752440
