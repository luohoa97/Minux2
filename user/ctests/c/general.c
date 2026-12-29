/* What ordinary programs use, beyond what the libraries here need. The answers are the same
   on Linux. */

#ifdef __linux__
#define _GNU_SOURCE
#endif
#include "tests.h"

#include <arpa/inet.h>
#include <complex.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <fenv.h>
#include <float.h>
#include <ftw.h>
#include <glob.h>
#include <inttypes.h>
#include <libintl.h>
#include <limits.h>
#include <locale.h>
#include <math.h>
#include <netinet/in.h>
#include <resolv.h>
#include <search.h>
#include <setjmp.h>
#include <signal.h>
#include <stdarg.h>
#include <stdlib.h>
#include <sys/stat.h>
#include <time.h>
#include <uchar.h>
#include <unistd.h>
#include <wchar.h>

static volatile double one = 1, half = 0.5, big = 1234.5678;

static void test_more_math(void) {
    CHECK_TEXT("0.881373587 0 0.5493061443", "%.10g %.10g %.10g", asinh(one), acosh(one),
               atanh(half));
    CHECK_TEXT("0.5204998778 0.4795001222", "%.10g %.10g", erf(half), erfc(half));
    CHECK_TEXT("24 0.5723649429", "%.10g %.10g", tgamma(5 * one), lgamma(half));
    CHECK_TEXT("0.9384698072 0.2422684577 0.08825696422", "%.10g %.10g %.10g", j0(half), j1(half),
               y0(one));
    CHECK_TEXT("0.3528340286", "%.10g", jn(2, 2 * one));
    CHECK(fma(big, big, -big * big) != 0 && fma(2 * one, 3, 4) == 10);
    CHECK(remainder(5 * one, 3) == -1 && fdim(3 * one, 1) == 2);
    int part;
    CHECK(remquo(7 * one, 2, &part) == -1 && (part & 7) == 4);
    CHECK(nextafter(one, 2) == 1 + DBL_EPSILON && ilogb(big) == 10 && logb(big) == 10);
    CHECK(scalbn(half, 3) == 4 && llround(-half * 5) == -3 && exp10(2 * one) == 100);
    CHECK(sqrtl(4 * one) == 2 && nearbyint(5 * half) == 2);
    CHECK(isnan(nan("")) && signbit(-0.0) && fpclassify(DBL_MIN / 2) == FP_SUBNORMAL);

    /* The way to round, and what went wrong. */
    CHECK(fegetround() == FE_TONEAREST && fesetround(FE_UPWARD) == 0);
    CHECK(rint(half) == 1 && one / 3 * 3 >= 1 && fegetround() == FE_UPWARD);
    fesetround(FE_TONEAREST);
    feclearexcept(FE_ALL_EXCEPT);
    volatile double nothing = one - 1, result = one / nothing;
    CHECK(isinf(result) && fetestexcept(FE_ALL_EXCEPT) == FE_DIVBYZERO);
    feclearexcept(FE_ALL_EXCEPT);

    double complex i = I * one, root = csqrt(-4 * one);
    CHECK(creal(i * i) == -1 && creal(root) == 0 && cimag(root) == 2);
    double complex turn = cexp(I * M_PI);
    CHECK(fabs(creal(turn) + 1) < 1e-15 && fabs(cimag(turn)) < 1e-15 && cabs(3 + 4 * i) == 5);
    double complex quotient = (1 + 2 * i) / (3 - 4 * i);
    CHECK_TEXT("-0.2 0.4", "%g %g", creal(quotient), cimag(quotient));
}

static void test_scanning(void) {
    int a = 0, b = 0, used = 0;
    long c = 0;
    unsigned char d = 0;
    double x = 0;
    float y = 0;
    char word[20], set[20], *own = 0;
    wchar_t wide[20];

    CHECK(sscanf("12 -0x1f 077", "%d%i%li", &a, &b, &c) == 3 && a == 12 && b == -31 && c == 63);
    CHECK(sscanf("1.5e2,inf rest", "%lf,%f%n", &x, &y, &used) == 2 && x == 150 && isinf(y) &&
          used == 9);
    CHECK(sscanf("key = value # no", "%19s = %19[a-z]", word, set) == 2 && !strcmp(word, "key") &&
          !strcmp(set, "value"));
    CHECK(sscanf("300", "%hhu", &d) == 1 && d == 44);
    CHECK(sscanf("one two", "%*s %ms", &own) == 1 && own && !strcmp(own, "two"));
    free(own);
    CHECK(sscanf("größe", "%ls", wide) == 1 && wcslen(wide) == 5 && wide[2] == L'ö');
    CHECK(sscanf("second first", "%2$s %1$s", word, set) == 2 && !strcmp(word, "first"));
    CHECK(sscanf("", "%d", &a) == EOF && sscanf("x", "%d", &a) == 0);
    CHECK(swscanf(L"7 über", L"%d %ls", &a, wide) == 2 && a == 7 && wide[0] == L'ü');

    /* From a file, which must be right behind the last thing that was read. */
    FILE *file = tmpfile();
    CHECK(file && fputs("10 20abc\n0x\n", file) >= 0);
    rewind(file);
    CHECK(fscanf(file, "%d %d", &a, &b) == 2 && a == 10 && b == 20 && ftell(file) == 5);
    CHECK(getc(file) == 'a' && fscanf(file, "%19s", word) == 1 && !strcmp(word, "bc"));
    CHECK(fscanf(file, " 0x%n", &used) == 0 && getc(file) == '\n');
    fclose(file);
}

static void test_printing(void) {
    CHECK_TEXT("0x1.8p+0 -0X1.FEP+7 0x0p+0", "%a %A %a", 1.5, -255.0, 0.0);
    CHECK_TEXT("two one    3", "%2$s %1$s %4$*3$d", "one", "two", 4, 3);
    CHECK_TEXT("größe ö|   ab", "%ls %lc|%5.2ls", L"größe", L'ö', L"abc");
    CHECK_TEXT("1e+100 1.7976931348623157e+308 5e-324", "%g %.17g %.1g", 1e100, DBL_MAX, 5e-324);
    CHECK_TEXT("0.1000000000000000055511151231257827", "%.34f", 0.1);
    CHECK_TEXT("-1 65535 18446744073709551615 -0x5", "%hhd %hu %zu -%#x", 255, 65535, SIZE_MAX, 5);
    CHECK_TEXT("+7| 7|7   |0007|  007", "%+d|% d|%-4d|%04d|%5.3d", 7, 7, 7, 7, 7);
    CHECK_TEXT("inf -INF nan", "%f %F %g", INFINITY, -INFINITY, NAN);
    int middle = 0;
    CHECK_TEXT("abcdef", "abc%ndef", &middle);
    CHECK(middle == 3);
    errno = ENOENT;
    CHECK_TEXT("No such file or directory", "%m");

    char *end;
    CHECK(strtod("0x1.8p1z", &end) == 3 && *end == 'z' && isinf(strtod("1e999", 0)));
    CHECK(strtod("4.9e-324", 0) == 4.9e-324 && strtof("16777217", 0) == 16777216);
    CHECK(strtod("nan", &end) != 0 && !*end && strtold("1e1", 0) == 10);
    errno = 0;
    CHECK(strtol("99999999999999999999", &end, 10) == LONG_MAX && errno == ERANGE && !*end);
    CHECK(strtoul("-1", 0, 0) == ULONG_MAX && strtol("0777", 0, 0) == 511 && strtol("zz", 0, 36) == 1295);
    CHECK(strtol(" x", &end, 10) == 0 && *end == ' ' && atoi("-12a") == -12);

    FILE *file = tmpfile();
    char text[400], back[400];
    memset(text, 'x', sizeof text);
    text[399] = 0;
    CHECK(file && fprintf(file, "%s", text) == 399 && fprintf(file, "%c%d", 0, 5) == 2);
    rewind(file);
    CHECK(fread(back, 1, 400, file) == 400 && !memcmp(text, back, 400) && getc(file) == '5');
    CHECK(fclose(file) == 0);
}

static void test_wide(void) {
    wchar_t text[40], *end, *rest;
    mbstate_t state = {0};
    const char *bytes = "aß€";
    char16_t half_wide;

    CHECK(swprintf(text, 40, L"%d %s %.2f", 5, "fünf", 0.5) == 11 && !wcscmp(text, L"5 fünf 0.50"));
    CHECK(swprintf(text, 3, L"%d", 12345) < 0);
    CHECK(wcstol(L"  -42x", &end, 10) == -42 && *end == L'x' && wcstod(L"2.5e1", &end) == 25);
    wcscpy(text, L"a,b;;c");
    CHECK(!wcscmp(wcstok(text, L",;", &rest), L"a") && !wcscmp(wcstok(0, L",;", &rest), L"b") &&
          !wcscmp(wcstok(0, L",;", &rest), L"c") && !wcstok(0, L",;", &rest));
    CHECK(wcsstr(L"hello world", L"wor") && wcscspn(L"abc", L"c") == 2);
    CHECK(mbsnrtowcs(text, &bytes, 3, 40, &state) == 2 && text[1] == L'ß');
    CHECK(mbrtoc16(&half_wide, "€", 3, &state) == 3 && half_wide == 0x20ac);

    FILE *file = tmpfile();
    CHECK(file && fputws(L"Zeile äöü\n€", file) >= 0 && fputwc(L'✓', file) == L'✓');
    rewind(file);
    CHECK(fgetws(text, 40, file) == text && !wcscmp(text, L"Zeile äöü\n"));
    CHECK(fgetwc(file) == L'€' && ungetwc(L'€', file) == L'€' && fgetwc(file) == L'€');
    CHECK(fgetwc(file) == L'✓' && fgetwc(file) == WEOF && feof(file));
    fclose(file);
}

static int compare(const void *a, const void *b) { return strcmp(a, b); }

static int nodes;
static void count_nodes(const void *node, VISIT visit, int depth) {
    nodes += visit == postorder || visit == leaf;
}

static void test_searching(void) {
    char *words[] = {"pear", "apple", "fig", "apple"};
    void *tree = 0;

    CHECK(hcreate(10));
    for (int i = 0; i < 4; i++) {
        tsearch(words[i], &tree, compare);
        hsearch((ENTRY){words[i], words[i]}, ENTER);
    }
    twalk(tree, count_nodes);
    CHECK(nodes == 3 && tfind("fig", &tree, compare) && !tfind("kiwi", &tree, compare));
    CHECK(tdelete("fig", &tree, compare) && !tfind("fig", &tree, compare));
    CHECK(hsearch((ENTRY){"pear"}, FIND) && !hsearch((ENTRY){"kiwi"}, FIND));
    hdestroy();

    srand48(1);
    CHECK(lrand48() == 89400484 && nrand48((unsigned short[]){1, 2, 3}) == 949179875);
}

static void test_text(void) {
    char to[20], *text = to, bytes[4] = {1, 2, 3, 4}, *end;

    CHECK(!strcmp(strncat(strcpy(to, "ab"), "cdef", 2), "abcd") && stpncpy(to, "x", 3) == to + 1);
    strcpy(to, "a::b");
    CHECK(!strcmp(strsep(&text, ":"), "a") && !strcmp(strsep(&text, ":"), "") &&
          !strcmp(strsep(&text, ":"), "b") && !text);
    CHECK(strverscmp("file9", "file10") < 0 && memrchr("abca", 'a', 4) && !memccpy(to, "ab", 'z', 2));
    swab(bytes, to, 4);
    CHECK(to[0] == 2 && to[3] == 3 && ffs(8) == 4 && ffsl(1l << 40) == 41);
    div_t parts = div(-7, 2);
    CHECK(parts.quot == -3 && parts.rem == -1 && strtoimax("-9", &end, 10) == -9 && !*end);
    CHECK(!strcmp(strerror(EDQUOT), "Quota exceeded") || !strcmp(strerror(EDQUOT), "Disk quota exceeded"));

    struct tm date = {.tm_year = 126, .tm_mon = 11, .tm_mday = 29, .tm_wday = 2, .tm_hour = 9};
    CHECK(!strcmp(asctime(&date), "Tue Dec 29 09:00:00 2026\n") && difftime(5, 3) == 2);
    wchar_t wide[20];
    CHECK(wcsftime(wide, 20, L"%d. %B", &date) == 12 && !wcscmp(wide, L"29. December"));
    locale_t plain = newlocale(LC_ALL_MASK, "C", 0);
    CHECK(isalpha_l('a', plain) && strtod_l("0.5", 0, plain) == 0.5);
    freelocale(plain);

    CHECK(putenv("GENERAL=yes") == 0 && !strcmp(getenv("GENERAL"), "yes"));
    CHECK(arc4random_uniform(7) < 7);
}


static int visited;
static int visit(const char *path, const struct stat *status, int kind, struct FTW *where) {
    visited += kind == FTW_F ? 1 : kind == FTW_DP ? 100 : 10000;
    return remove(path);
}

/* Needs folders that can be written to. */
int test_trees(void) {
    failures = 0;
    char place[] = "/var/tmp/general-XXXXXX", pattern[60];
    glob_t found;

    CHECK(mkdtemp(place) == place && !strstr(place, "XXXXXX") && chdir(place) == 0);
    CHECK(mkdir("sub", 0700) == 0);
    fclose(fopen("a.txt", "w"));
    fclose(fopen("b.txt", "w"));
    fclose(fopen("sub/c.txt", "w"));
    snprintf(pattern, sizeof pattern, "%s/*.txt", place);
    CHECK(glob(pattern, 0, 0, &found) == 0 && found.gl_pathc == 2 &&
          !strcmp(strrchr(found.gl_pathv[1], '/'), "/b.txt"));
    globfree(&found);
    CHECK(glob("*/c.txt", 0, 0, &found) == 0 && !strcmp(found.gl_pathv[0], "sub/c.txt"));
    globfree(&found);
    CHECK(glob("nothing*", 0, 0, &found) == GLOB_NOMATCH);
    CHECK(truncate("a.txt", 5) == 0);
    DIR *directory = opendir(".");
    struct dirent *entry = readdir(directory);
    long second = telldir(directory);
    entry = readdir(directory);
    char name[256];
    strcpy(name, entry->d_name);
    while (readdir(directory)) {}
    seekdir(directory, second);
    entry = readdir(directory);
    CHECK(entry && !strcmp(entry->d_name, name));
    closedir(directory);
    CHECK(chdir("/") == 0 && nftw(place, visit, 4, FTW_DEPTH | FTW_PHYS) == 0 && visited == 203);
    CHECK(access(place, F_OK) < 0 && errno == ENOENT);
    return failures;
}

static void test_random(void) {
    char state[64], *old;
    long first[3];

    srandom(5);
    for (int i = 0; i < 3; i++) first[i] = random();
    old = initstate(7, state, sizeof state);
    CHECK(old != 0);
    long other = random();
    CHECK(other >= 0 && other != first[0]);
    CHECK(setstate(old) == state);
    srandom(5);
    for (int i = 0; i < 3; i++) CHECK(random() == first[i]);
    int sign;
    CHECK(lgammal_r(-half, &sign) > 1.26L && sign == -1);
}

struct cookie {
    char text[8];
    int position, closed;
};

static ssize_t cookie_read(void *cookie, char *to, size_t length) {
    struct cookie *c = cookie;
    size_t rest = sizeof c->text - c->position;
    if (length > rest)
        length = rest;
    memcpy(to, c->text + c->position, length);
    c->position += length;
    return length;
}

static int cookie_seek(void *cookie, off_t *offset, int from) {
    struct cookie *c = cookie;
    if (from == SEEK_CUR)
        *offset += c->position;
    if (from == SEEK_END || *offset < 0 || *offset > (off_t)sizeof c->text)
        return -1;
    c->position = *offset;
    return 0;
}

static int cookie_close(void *cookie) {
    ((struct cookie *)cookie)->closed = 1;
    return 0;
}

/* Streams that aren't files. */
static void test_memory_streams(void) {
    char *text = NULL, buffer[10], line[10];
    size_t length = 9;
    FILE *f = open_memstream(&text, &length);
    CHECK(f && !fflush(f) && length == 0 && !strcmp(text, ""));
    CHECK(fseek(f, 1, SEEK_CUR) == 0 && fputc('q', f) == 'q');
    CHECK(!fflush(f) && length == 2 && !memcmp(text, "\0q", 3));
    errno = 0;
    CHECK(fseek(f, -3, SEEK_CUR) == -1 && errno == EINVAL);
    CHECK(ftell(f) == 2);
    CHECK(fseek(f, 0, SEEK_SET) == 0 && fputc('e', f) == 'e');
    CHECK(!fflush(f) && !memcmp(text, "eq", 3));
    CHECK(fseek(f, 2, SEEK_SET) == 0 && ftell(f) == 2);
    for (int i = 0; i < 3000; i++)
        fprintf(f, "%d,", i % 10);
    CHECK(!fclose(f) && length == 6002 && !strcmp(text + 5998, "8,9,"));
    free(text);

    memset(buffer, 'x', sizeof buffer);
    f = fmemopen(buffer, sizeof buffer, "w+");
    CHECK(f && buffer[0] == 0);
    CHECK(fputs("hello", f) >= 0 && !fflush(f) && !strcmp(buffer, "hello"));
    rewind(f);
    CHECK(fgetc(f) == 'h' && fgets(line, sizeof line, f) && !strcmp(line, "ello"));
    CHECK(fgetc(f) == EOF && feof(f));
    CHECK(fseek(f, 11, SEEK_SET) == -1 && ftell(f) == 5);
    CHECK(!fclose(f));
    f = fmemopen(buffer, sizeof buffer, "a+");
    CHECK(ftell(f) == 5 && fseek(f, 0, SEEK_SET) == 0 && fgetc(f) == 'h');
    CHECK(fseek(f, 0, SEEK_CUR) == 0 && fprintf(f, "%d", 104) == 3);
    CHECK(!fflush(f) && ftell(f) == 8 && !strcmp(buffer, "hello104"));
    fputs("too long", f);
    CHECK(fflush(f) == EOF);
    fclose(f);
    f = fmemopen("12 34", 5, "r");
    int a = 0, b = 0;
    CHECK(fscanf(f, "%d %d", &a, &b) == 2 && a == 12 && b == 34);
    fclose(f);
    f = fmemopen(NULL, 4, "w+");
    CHECK(f && fputs("abc", f) >= 0 && fseek(f, 1, SEEK_SET) == 0 && fgetc(f) == 'b');
    fclose(f);

    struct cookie cookie = {"abcdefgh"};
    f = fopencookie(&cookie, "r", (cookie_io_functions_t){cookie_read, NULL, cookie_seek,
                                                          cookie_close});
    CHECK(fgetc(f) == 'a' && ftell(f) == 1);
    CHECK(fseek(f, 6, SEEK_SET) == 0 && fgets(line, sizeof line, f) && !strcmp(line, "gh"));
    CHECK(fgetc(f) == EOF && !fclose(f) && cookie.closed);

    /* Before anything was read. */
    f = fmemopen("bc", 2, "r");
    CHECK(ungetc('a', f) == 'a' && fgetc(f) == 'a' && fgetc(f) == 'b');
    CHECK(ungetc('b', f) == 'b' && ftell(f) == 0 && fgetc(f) == 'b');
    CHECK(fgetc(f) == 'c' && fgetc(f) == EOF && ungetc('z', f) == 'z' && !feof(f));
    CHECK(fgetc(f) == 'z');
    fclose(f);
}

/* `siglongjmp` also puts back what is blocked, if `sigsetjmp` was asked to. */
static void test_signal_jumps(void) {
    sigset_t usr1, now;
    sigemptyset(&usr1);
    sigaddset(&usr1, SIGUSR1);
    for (volatile int save = 0; save < 2; save++) {
        sigjmp_buf place;
        sigprocmask(SIG_UNBLOCK, &usr1, NULL);
        int value = sigsetjmp(place, save);
        if (value == 0) {
            sigprocmask(SIG_BLOCK, &usr1, NULL);
            siglongjmp(place, 5);
        }
        sigprocmask(SIG_SETMASK, NULL, &now);
        CHECK(value == 5 && sigismember(&now, SIGUSR1) == !save);
    }
    sigprocmask(SIG_UNBLOCK, &usr1, NULL);
}

static void test_addresses(void) {
    unsigned char address[16];
    char text[INET6_ADDRSTRLEN];
    CHECK(inet_pton(AF_INET6, "2001:db8::ff:1", address) == 1);
    CHECK(address[0] == 0x20 && address[3] == 0xb8 && address[13] == 0xff && address[15] == 1);
    CHECK(inet_ntop(AF_INET6, address, text, sizeof text) == text);
    CHECK(!strcmp(text, "2001:db8::ff:1"));
    CHECK(inet_pton(AF_INET6, "::ffff:10.0.2.15", address) == 1 && address[12] == 10);
    CHECK(!strcmp(inet_ntop(AF_INET6, address, text, sizeof text), "::ffff:10.0.2.15"));
    CHECK(inet_pton(AF_INET6, "1::2::3", address) == 0);
    CHECK(inet_pton(AF_INET, "10.0.2.256", address) == 0);
    CHECK(inet_pton(AF_INET, "10.0.2.15", address) == 1 && address[3] == 15);
    errno = 0;
    CHECK(!inet_ntop(AF_INET, address, text, 5) && errno == ENOSPC);
    CHECK(inet_pton(-1, "10.0.2.15", address) == -1 && errno == EAFNOSUPPORT);
}

static void test_zones(void) {
    char text[40];
    time_t summer = 1798539615, winter = 1782900000;
    setenv("TZ", "AEST-10AEDT,M10.1.0,M4.1.0/3", 1);
    struct tm date = *localtime(&summer);
    strftime(text, sizeof text, "%F %T %z %Z", &date);
    CHECK(!strcmp(text, "2026-12-29 21:20:15 +1100 AEDT"));
    CHECK(date.tm_isdst == 1 && mktime(&date) == summer);
    localtime_r(&winter, &date);
    strftime(text, sizeof text, "%F %T %z %Z", &date);
    CHECK(!strcmp(text, "2026-07-01 20:00:00 +1000 AEST"));
    CHECK(date.tm_isdst == 0 && mktime(&date) == winter);
    CHECK(timezone == -36000 && daylight == 1 && !strcmp(tzname[1], "AEDT"));
    CHECK(gmtime(&summer)->tm_hour == 10);
    unsetenv("TZ");
    CHECK(localtime(&summer)->tm_hour == 10);
}

static void test_translations(void) {
    CHECK(!strcmp(gettext("Open"), "Open"));
    CHECK(!strcmp(ngettext("%d file", "%d files", 1), "%d file"));
    CHECK(!strcmp(dngettext(NULL, "%d file", "%d files", 0), "%d files"));
}

static void test_domain_names(void) {
    /* The second one ends with a pointer to the first. */
    static const unsigned char message[] = "\3www\7example\3com\0\4mail\xc0\4";
    char name[64];
    const unsigned char *end = message + sizeof message - 1;
    CHECK(dn_expand(message, end, message, name, sizeof name) == 17);
    CHECK(!strcmp(name, "www.example.com"));
    CHECK(dn_expand(message, end, message + 17, name, sizeof name) == 7);
    CHECK(!strcmp(name, "mail.example.com"));
}

#ifndef __linux__
/* What programs with -fstack-protector compare. */
extern uintptr_t __stack_chk_guard;

static void test_stack_guard(void) {
    CHECK(__stack_chk_guard != 0 && (__stack_chk_guard & 0xff) == 0);
}
#endif

int test_general(void) {
    failures = 0;
    setlocale(LC_ALL, "C.UTF-8");
    test_more_math();
    test_scanning();
    test_printing();
    test_wide();
    test_searching();
    test_text();
    test_random();
    test_memory_streams();
    test_signal_jumps();
    test_addresses();
    test_zones();
    test_translations();
    test_domain_names();
#ifndef __linux__
    test_stack_guard();
#endif
    printf("general: %d failures\n", failures);
    return failures;
}
