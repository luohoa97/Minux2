/* Patterns, UTF-8 and dates. */
#include "tests.h"

#include <fnmatch.h>
#include <langinfo.h>
#include <libgen.h>
#include <locale.h>
#include <regex.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#include <wchar.h>
#include <wctype.h>

/* Returns where the pattern matches, as `start-end` for the whole and each group. */
static const char *match(const char *pattern, int flags, const char *text) {
    static char result[100];
    regex_t compiled;
    regmatch_t found[3];
    int error = regcomp(&compiled, pattern, flags);
    if (error) {
        sprintf(result, "error %d", error);
        return result;
    }
    if (regexec(&compiled, text, 3, found, 0) == REG_NOMATCH)
        strcpy(result, "none");
    else
        sprintf(result, "%d-%d %d-%d %d-%d", (int)found[0].rm_so, (int)found[0].rm_eo,
                (int)found[1].rm_so, (int)found[1].rm_eo, (int)found[2].rm_so,
                (int)found[2].rm_eo);
    regfree(&compiled);
    return result;
}

static void test_patterns(void) {
    CHECK(strcmp(match("b+(c|cd)", REG_EXTENDED, "abbcd"), "1-5 3-5 -1--1") == 0);
    CHECK(strcmp(match("\\(a*\\)-\\1$", 0, "aaa-aa-aa"), "4-9 4-6 -1--1") == 0);
    CHECK(strcmp(match("[[:upper:]]{2,3}", REG_EXTENDED, "aBcDEFG"), "3-6 -1--1 -1--1") == 0);
    CHECK(strcmp(match("grüße", REG_ICASE, "GRÜßE"), "0-7 -1--1 -1--1") == 0);
    CHECK(strcmp(match("^x", 0, "ax"), "none") == 0);
    CHECK(strcmp(match("(", REG_EXTENDED, ""), "error 8") == 0);

    CHECK(fnmatch("*.[ch]", "files.c", 0) == 0);
    CHECK(fnmatch("*.[!ch]", "files.c", 0) == FNM_NOMATCH);
    CHECK(fnmatch("/usr/*", "/usr/lib/a", FNM_PATHNAME) == FNM_NOMATCH);
    CHECK(fnmatch("?", "é", 0) == 0);
}

static void test_characters(void) {
    wchar_t wide[8];
    CHECK(mbstowcs(wide, "aé€😀", 8) == 4 && wide[1] == 0xe9 && wide[3] == 0x1f600);
    char text[16];
    CHECK(wcstombs(text, wide, sizeof text) == 10 && strcmp(text, "aé€😀") == 0);
    mbstate_t state = {0};
    CHECK(mbrtowc(wide, "\xc3", 1, &state) == (size_t)-2);
    CHECK(mbrtowc(wide, "\xa9", 1, &state) == 1 && wide[0] == 0xe9);
    CHECK(mbtowc(wide, "\xff", 1) == -1);
    CHECK(iswalpha(0xe9) && !iswalpha(0x20ac) && iswspace(0x2003) && towupper(0xe9) == 0xc9);
    CHECK(wcwidth('a') == 1 && wcwidth(0x4e2d) == 2 && wcwidth(0x301) == 0);
    CHECK(strcmp(nl_langinfo(CODESET), "UTF-8") == 0);
}

static void test_dates(void) {
    time_t time = 1709210096; /* 2024-02-29 12:34:56 */
    struct tm date;
    char text[64];
    CHECK(gmtime_r(&time, &date) == &date && date.tm_yday == 59 && date.tm_wday == 4);
    CHECK(strftime(text, sizeof text, "%F %T %a %b %j %Z", &date) == 35);
    CHECK(strcmp(text, "2024-02-29 12:34:56 Thu Feb 060 GMT") == 0 ||
          strcmp(text, "2024-02-29 12:34:56 Thu Feb 060 UTC") == 0);
    CHECK(timegm(&date) == time);
    date.tm_mday += 366;
    CHECK(timegm(&date) == time + 366 * 86400L && date.tm_year == 125 && date.tm_mon == 2);
    memset(&date, 0, sizeof date);
    CHECK(*strptime("29 Feb 2024 07:08", "%d %b %Y %H:%M", &date) == 0);
    CHECK(date.tm_mon == 1 && date.tm_mday == 29 && date.tm_hour == 7 && date.tm_min == 8);
}

/* From the computer's own clock. */
static void test_now(void) {
    struct timespec now;
    struct timeval same;
    CHECK(clock_gettime(CLOCK_REALTIME, &now) == 0 && gettimeofday(&same, NULL) == 0);
    CHECK(now.tv_sec > 1767225600); /* 2026 */
    CHECK(same.tv_sec - now.tv_sec <= 1 && time(NULL) - now.tv_sec <= 1);
    /* Programs that do things in parts count on this. */
    struct timeval later;
    while (gettimeofday(&later, NULL) == 0 && !timercmp(&later, &same, >)) {
    }
    CHECK(timercmp(&later, &same, >));
}

static void test_random_numbers(void) {
    unsigned char a[32] = {0}, b[32] = {0}, large[257];
    CHECK(getentropy(a, sizeof a) == 0 && getentropy(b, sizeof b) == 0);
    CHECK(memcmp(a, b, sizeof a) != 0);
    CHECK(getentropy(large, sizeof large) == -1);
}

int test_unicode_and_dates(void) {
    test_now();
    test_random_numbers();
    setlocale(LC_ALL, "C.UTF-8");
    test_patterns();
    test_characters();
    test_dates();

    char one[] = "/usr/lib/", two[] = "/usr/lib/";
    CHECK(strcmp(basename(one), "lib") == 0 && strcmp(dirname(two), "/usr") == 0);
    CHECK_TEXT("2.50", "%.2Lf", strtold("2.5", NULL));
    return failures;
}
