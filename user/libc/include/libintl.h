/* Part of Minux's C library. There are no translations. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

/* The compiler checks the arguments of `printf` through these. */
#define __same_format(argument) __attribute__((format_arg(argument)))

char *gettext(const char *text) __same_format(1);
char *dgettext(const char *domain, const char *text) __same_format(2);
char *dcgettext(const char *domain, const char *text, int category) __same_format(2);
char *ngettext(const char *one, const char *many, unsigned long n) __same_format(1) __same_format(2);
char *dngettext(const char *domain, const char *one, const char *many, unsigned long n)
    __same_format(2) __same_format(3);
char *dcngettext(const char *domain, const char *one, const char *many, unsigned long n, int category)
    __same_format(2) __same_format(3);
char *textdomain(const char *domain);
char *bindtextdomain(const char *domain, const char *directory);
char *bind_textdomain_codeset(const char *domain, const char *codes);

#undef __same_format

#ifdef __cplusplus
}
#endif
