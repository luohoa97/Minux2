/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

#include <sys/types.h>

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
int initgroups(const char *user, gid_t group);
