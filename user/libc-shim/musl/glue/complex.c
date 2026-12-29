/* Compilers call these to multiply and divide complex numbers, and expect them in a library
   of their own, which programs here don't have. The special cases are the ones from annex G
   of the C standard. */

#include <complex.h>
#include <math.h>

/* An infinite part becomes 1 and a finite one 0, with the same sign. */
#define UNIT(x) copysign(isinf(x) ? 1.0 : 0.0, x)
#define NO_NAN(x) (isnan(x) ? copysign(0.0, x) : (x))

double complex __muldc3(double a, double b, double c, double d) {
    double x = a * c - b * d, y = a * d + b * c;

    if (isnan(x) && isnan(y)) {
        int again = 0;
        if (isinf(a) || isinf(b)) {
            a = UNIT(a), b = UNIT(b), c = NO_NAN(c), d = NO_NAN(d);
            again = 1;
        }
        if (isinf(c) || isinf(d)) {
            c = UNIT(c), d = UNIT(d), a = NO_NAN(a), b = NO_NAN(b);
            again = 1;
        }
        if (!again && (isinf(a * c) || isinf(b * d) || isinf(a * d) || isinf(b * c))) {
            a = NO_NAN(a), b = NO_NAN(b), c = NO_NAN(c), d = NO_NAN(d);
            again = 1;
        }
        if (again)
            x = INFINITY * (a * c - b * d), y = INFINITY * (a * d + b * c);
    }
    return CMPLX(x, y);
}

double complex __divdc3(double a, double b, double c, double d) {
    int power = 0;
    double size = logb(fmax(fabs(c), fabs(d)));

    if (isfinite(size)) {
        power = (int)size;
        c = scalbn(c, -power), d = scalbn(d, -power);
    }
    double all = c * c + d * d;
    double x = scalbn((a * c + b * d) / all, -power);
    double y = scalbn((b * c - a * d) / all, -power);
    if (isnan(x) && isnan(y)) {
        if (all == 0 && (!isnan(a) || !isnan(b))) {
            x = copysign(INFINITY, c) * a, y = copysign(INFINITY, c) * b;
        } else if ((isinf(a) || isinf(b)) && isfinite(c) && isfinite(d)) {
            a = UNIT(a), b = UNIT(b);
            x = INFINITY * (a * c + b * d), y = INFINITY * (b * c - a * d);
        } else if (isinf(size) && size > 0 && isfinite(a) && isfinite(b)) {
            c = UNIT(c), d = UNIT(d);
            x = 0 * (a * c + b * d), y = 0 * (b * c - a * d);
        }
    }
    return CMPLX(x, y);
}

/* With the range of a double, nothing in between overflows. */
float complex __mulsc3(float a, float b, float c, float d) { return __muldc3(a, b, c, d); }
float complex __divsc3(float a, float b, float c, float d) { return __divdc3(a, b, c, d); }
