/* Part of Minux's C library. There are no translations. */
#pragma once

#define gettext(text) ((char *)(text))
#define dgettext(domain, text) ((void)(domain), (char *)(text))
#define dcgettext(domain, text, category) ((void)(domain), (char *)(text))
#define ngettext(one, many, n) ((char *)((n) == 1 ? (one) : (many)))
#define dngettext(domain, one, many, n) ((void)(domain), (char *)((n) == 1 ? (one) : (many)))
#define dcngettext(domain, one, many, n, category) \
    ((void)(domain), (char *)((n) == 1 ? (one) : (many)))
#define textdomain(domain) ((char *)(domain))
#define bindtextdomain(domain, directory) ((char *)(directory))
#define bind_textdomain_codeset(domain, codes) ((char *)(codes))
