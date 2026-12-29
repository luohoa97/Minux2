/* Part of Minux's C library. The functions come from musl. */
#pragma once

#include <bits/alltypes.h>

/* In programs that are written in Rust, these have another name for the linker, `c_sin`
 * instead of `sin`. Rust's own library can have functions with the usual names, and passes
 * them numbers in another way. Everyone else gets a C library where they have those names. */
#ifdef MINUX_IN_RUST
#define MINUX_MATH(result, name, ...) result name(__VA_ARGS__) __asm__("c_" #name)
#else
#define MINUX_MATH(result, name, ...) result name(__VA_ARGS__)
#endif
#define MINUX_ALL(name) \
    MINUX_MATH(double, name, double x); \
    MINUX_MATH(float, name##f, float x); \
    MINUX_MATH(long double, name##l, long double x)
#define MINUX_ALL_PAIRS(name) \
    MINUX_MATH(double, name, double x, double y); \
    MINUX_MATH(float, name##f, float x, float y); \
    MINUX_MATH(long double, name##l, long double x, long double y)
/* With an integer or a pointer besides the fraction, or as the result. */
#define MINUX_ALL_WITH(name, type) \
    MINUX_MATH(double, name, double x, type y); \
    MINUX_MATH(float, name##f, float x, type y); \
    MINUX_MATH(long double, name##l, long double x, type y)
#define MINUX_ALL_TO(type, name) \
    MINUX_MATH(type, name, double x); \
    MINUX_MATH(type, name##f, float x); \
    MINUX_MATH(type, name##l, long double x)

#ifdef __cplusplus
extern "C" {
#endif

MINUX_ALL(sin);
MINUX_ALL(cos);
MINUX_ALL(tan);
MINUX_ALL(asin);
MINUX_ALL(acos);
MINUX_ALL(atan);
MINUX_ALL(sinh);
MINUX_ALL(cosh);
MINUX_ALL(tanh);
MINUX_ALL(asinh);
MINUX_ALL(acosh);
MINUX_ALL(atanh);
MINUX_ALL(exp);
MINUX_ALL(exp2);
MINUX_ALL(exp10);
MINUX_ALL(expm1);
MINUX_ALL(log);
MINUX_ALL(log2);
MINUX_ALL(log10);
MINUX_ALL(log1p);
MINUX_ALL(logb);
MINUX_ALL(sqrt);
MINUX_ALL(cbrt);
MINUX_ALL(fabs);
MINUX_ALL(floor);
MINUX_ALL(ceil);
MINUX_ALL(round);
MINUX_ALL(trunc);
MINUX_ALL(rint);
MINUX_ALL(nearbyint);
MINUX_ALL(erf);
MINUX_ALL(erfc);
MINUX_ALL(lgamma);
MINUX_ALL(tgamma);

MINUX_ALL_PAIRS(pow);
MINUX_ALL_PAIRS(atan2);
MINUX_ALL_PAIRS(fmod);
MINUX_ALL_PAIRS(remainder);
MINUX_ALL_PAIRS(hypot);
MINUX_ALL_PAIRS(copysign);
MINUX_ALL_PAIRS(fmin);
MINUX_ALL_PAIRS(fmax);
MINUX_ALL_PAIRS(fdim);
MINUX_ALL_PAIRS(nextafter);

MINUX_ALL_WITH(ldexp, int);
MINUX_ALL_WITH(scalbn, int);
MINUX_ALL_WITH(scalbln, long);
MINUX_ALL_WITH(frexp, int *);
MINUX_ALL_WITH(nexttoward, long double);
MINUX_MATH(double, modf, double x, double *whole);
MINUX_MATH(float, modff, float x, float *whole);
MINUX_MATH(long double, modfl, long double x, long double *whole);
MINUX_MATH(double, remquo, double x, double y, int *part);
MINUX_MATH(float, remquof, float x, float y, int *part);
MINUX_MATH(long double, remquol, long double x, long double y, int *part);
MINUX_MATH(double, fma, double x, double y, double z);
MINUX_MATH(float, fmaf, float x, float y, float z);
MINUX_MATH(long double, fmal, long double x, long double y, long double z);

MINUX_ALL_TO(int, ilogb);
MINUX_ALL_TO(long, lround);
MINUX_ALL_TO(long, lrint);
MINUX_ALL_TO(long long, llround);
MINUX_ALL_TO(long long, llrint);

double nan(const char *text);
float nanf(const char *text);
long double nanl(const char *text);

/* From older standards. */
extern int signgam;
double lgamma_r(double x, int *sign);
long double lgammal_r(long double x, int *sign);
float lgammaf_r(float x, int *sign);
MINUX_MATH(double, j0, double x);
MINUX_MATH(float, j0f, float x);
MINUX_MATH(double, j1, double x);
MINUX_MATH(float, j1f, float x);
MINUX_MATH(double, y0, double x);
MINUX_MATH(float, y0f, float x);
MINUX_MATH(double, y1, double x);
MINUX_MATH(float, y1f, float x);
MINUX_MATH(double, significand, double x);
MINUX_MATH(float, significandf, float x);
MINUX_MATH(double, jn, int n, double x);
MINUX_MATH(float, jnf, int n, float x);
MINUX_MATH(double, yn, int n, double x);
MINUX_MATH(float, ynf, int n, float x);
MINUX_MATH(double, scalb, double x, double y);
MINUX_MATH(float, scalbf, float x, float y);
MINUX_MATH(double, drem, double x, double y);
MINUX_MATH(float, dremf, float x, float y);
MINUX_MATH(double, pow10, double x);
MINUX_MATH(float, pow10f, float x);

/* GCC calls these by their real names instead of a sine and a cosine, and Rust never does. */
void sincos(double x, double *sin, double *cos);
void sincosf(float x, float *sin, float *cos);
void sincosl(long double x, long double *sin, long double *cos);

#ifdef __cplusplus
}
#endif

#undef MINUX_ALL_TO
#undef MINUX_ALL_WITH
#undef MINUX_ALL_PAIRS
#undef MINUX_ALL
#undef MINUX_MATH

#define HUGE_VAL __builtin_huge_val()
#define HUGE_VALF __builtin_huge_valf()
#define HUGE_VALL __builtin_huge_vall()
#define INFINITY __builtin_inff()
#define NAN __builtin_nanf("")

#define MATH_ERRNO 1
#define MATH_ERREXCEPT 2
#define math_errhandling MATH_ERREXCEPT

#define FP_ILOGBNAN (-1 - 0x7fffffff)
#define FP_ILOGB0 FP_ILOGBNAN

#define FP_NAN 0
#define FP_INFINITE 1
#define FP_ZERO 2
#define FP_SUBNORMAL 3
#define FP_NORMAL 4
#define fpclassify(x) \
    __builtin_fpclassify(FP_NAN, FP_INFINITE, FP_NORMAL, FP_SUBNORMAL, FP_ZERO, x)

#define isnan(x) __builtin_isnan(x)
#define isinf(x) __builtin_isinf_sign(x)
#define isfinite(x) __builtin_isfinite(x)
#define isnormal(x) __builtin_isnormal(x)
#define signbit(x) __builtin_signbit(x)
#define isless(x, y) __builtin_isless(x, y)
#define islessequal(x, y) __builtin_islessequal(x, y)
#define islessgreater(x, y) __builtin_islessgreater(x, y)
#define isgreater(x, y) __builtin_isgreater(x, y)
#define isgreaterequal(x, y) __builtin_isgreaterequal(x, y)
#define isunordered(x, y) __builtin_isunordered(x, y)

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
#define M_2_SQRTPI 1.12837916709551257390

#define MAXFLOAT 3.40282346638528859812e+38F
