/* There is one locale, so what takes one does the same as what doesn't. */

#include "locale_impl.h"
#include <ctype.h>
#include <errno.h>
#include <nl_types.h>
#include <string.h>
#include <strings.h>
#include <wctype.h>

locale_t duplocale(locale_t locale) { return locale; }
locale_t uselocale(locale_t locale) { return &minux_locale; }

#define SAME(name) \
    int name##_l(int c, locale_t locale) { return name(c); }
SAME(isalnum)
SAME(isalpha)
SAME(isblank)
SAME(iscntrl)
SAME(isdigit)
SAME(isgraph)
SAME(islower)
SAME(isprint)
SAME(ispunct)
SAME(isspace)
SAME(isupper)
SAME(isxdigit)
SAME(tolower)
SAME(toupper)

int strcasecmp_l(const char *a, const char *b, locale_t locale) { return strcasecmp(a, b); }
int strncasecmp_l(const char *a, const char *b, size_t limit, locale_t locale) {
    return strncasecmp(a, b, limit);
}
size_t strxfrm_l(char *__restrict to, const char *__restrict from, size_t size,
                 locale_t locale) {
    return strxfrm(to, from, size);
}

nl_catd catopen(const char *name, int flags) {
    errno = ENOENT;
    return (nl_catd)-1;
}
char *catgets(nl_catd catalog, int set, int message, const char *otherwise) {
    return (char *)otherwise;
}
int catclose(nl_catd catalog) { return 0; }
