/* Part of Minux's C library. Nothing is translated, so there are no catalogs to open. */
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

#define NL_SETD 1
#define NL_CAT_LOCALE 1

typedef int nl_item;
typedef void *nl_catd;

nl_catd catopen(const char *name, int flags);
char *catgets(nl_catd catalog, int set, int message, const char *otherwise);
int catclose(nl_catd catalog);

#ifdef __cplusplus
}
#endif
