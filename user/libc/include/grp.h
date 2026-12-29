/* Part of Minux's C library. There is one user, called what USER says, and one group.
 * Neither gives any rights. */
#pragma once

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

struct group {
    char *gr_name;
    char *gr_passwd;
    gid_t gr_gid;
    char **gr_mem;
};

struct group *getgrnam(const char *name);
struct group *getgrgid(gid_t group);
int getgrnam_r(const char *name, struct group *to, char *space, size_t size,
               struct group **result);
int getgrgid_r(gid_t group, struct group *to, char *space, size_t size,
               struct group **result);

#ifdef __cplusplus
}
#endif
