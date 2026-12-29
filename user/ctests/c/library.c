/* Mostly fractions, which are what can go wrong between C and Rust. */

#ifdef __linux__
#define _GNU_SOURCE
#endif
#include "tests.h"

#include <math.h>
#include <stdarg.h>
#include <stdlib.h>

/* The compiler can't know what is in here. */
static volatile double one = 1, half = 0.5, big = 1234.5678;
static volatile float onef = 1, halff = 0.5f;

static void test_math(void) {
    CHECK_TEXT("0.8414709848 0.5403023059 1.557407725", "%.10g %.10g %.10g", sin(one), cos(one),
               tan(one));
    CHECK_TEXT("0.5235987756 1.047197551 0.463647609", "%.10g %.10g %.10g", asin(half), acos(half),
               atan(half));
    CHECK_TEXT("1.175201194 1.543080635 0.761594156", "%.10g %.10g %.10g", sinh(one), cosh(one),
               tanh(one));
    CHECK_TEXT("2.718281828 2 1.718281828", "%.10g %.10g %.10g", exp(one), exp2(one), expm1(one));
    CHECK_TEXT("7.118476228 10.26979035 3.091514946 0.4054651081", "%.10g %.10g %.10g %.10g",
               log(big), log2(big), log10(big), log1p(half));
    CHECK(sqrt(big * big) == big);
    CHECK_TEXT("10.7276595", "%.9g", cbrt(big));
    CHECK(floor(-half) == -1 && ceil(half) == 1 && round(half) == 1 && trunc(-big) == -1234);
    CHECK(rint(half) == 0 && rint(3 * half) == 2 && fabs(-big) == big);
    /* The order of the arguments. */
    CHECK(pow(2 * one, 10 * one) == 1024 && fmod(big, 1000 * one) == big - 1000);
    CHECK_TEXT("0.4636476090 1.1071487178", "%.10f %.10f", atan2(one, 2 * one),
               atan2(2 * one, one));
    CHECK(hypot(3 * one, 4 * one) == 5 && copysign(big, -one) == -big);
    CHECK(fmin(one, half) == half && fmax(one, half) == one && fmin(NAN, one) == 1);
    CHECK(lround(-5 * half) == -3 && lrint(5 * half) == 2);
    CHECK(ldexp(half, 4) == 8);
    int power;
    CHECK(frexp(8 * one, &power) == 0.5 && power == 4);
    double whole;
    CHECK(modf(-5 * half, &whole) == -0.5 && whole == -2);
    double sine, cosine;
    sincos(one, &sine, &cosine);
    CHECK(sine == sin(one) && cosine == cos(one));
    float sinef, cosinef;
    sincosf(onef, &sinef, &cosinef);
    CHECK(sinef == sinf(onef) && cosinef == cosf(onef));

    CHECK_TEXT("0.841471 0.707107 2.71828 -0.693147", "%g %g %g %g", sinf(onef), sqrtf(halff),
               expf(onef), logf(halff));
    CHECK(powf(3 * onef, 4 * onef) == 81 && fmodf(7 * onef, 4 * onef) == 3);
    CHECK(floorf(-halff) == -1 && roundf(halff) == 1 && lroundf(3 * halff) == 2);
    CHECK_TEXT("0.463648", "%f", atan2f(onef, 2 * onef));
    CHECK(isnan(NAN) && isinf(-INFINITY) && !isfinite(HUGE_VAL) && isfinite(one));
}

static int through_a_list(char *to, size_t size, const char *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    int length = vsnprintf(to, size, format, arguments);
    va_end(arguments);
    return length;
}

static void test_text(void) {
    /* More of each kind than there are registers. */
    CHECK_TEXT("1 1.5 2 2.5 3 3.5 4 4.5 5 5.5 6 6.5 7 7.5 8 8.5 9 9.5 10 10.5",
               "%d %g %d %g %d %g %d %g %d %g %d %g %d %g %d %g %d %g %d %g", 1, 1.5, 2, 2.5, 3,
               3.5, 4, 4.5, 5, 5.5, 6, 6.5, 7, 7.5, 8, 8.5, 9, 9.5, 10, 10.5);
    CHECK_TEXT("1234.567800 1.234568e+03 1234.57", "%f %e %g", big, big, big);

    char text[100];
    CHECK(through_a_list(text, sizeof text, "%s %.2f %d", "list", big, 7) == 14);
    CHECK(strcmp(text, "list 1234.57 7") == 0);
    CHECK(sprintf(text, "%d %.1f", 5, half) == 5 && strcmp(text, "5 0.5") == 0);
    CHECK(snprintf(text, 4, "%.3f", half) == 5 && strcmp(text, "0.5") == 0);
    char *made = NULL;
    CHECK(asprintf(&made, "%s:%g", "made", half) == 8);
    CHECK(made && strcmp(made, "made:0.5") == 0);
    free(made);
    printf("printf says %d %.2f %s\n", 42, half, "ok");
    fprintf(stderr, "fprintf says %d %.2f %s\n", 42, half, "ok");

    char *end;
    CHECK(strtod(" -12.5e1x", &end) == -125 && *end == 'x');
    CHECK(strtof("0.25", NULL) == 0.25f && atof("3.75 and more") == 3.75);
    CHECK(getenv("MINUX_NOT_THERE") == NULL);
}

int test_library(void) {
    test_math();
    test_text();
    return failures;
}
