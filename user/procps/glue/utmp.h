/* Linux has a file with everyone who is logged in. Here, programs know of one user, theirs. */
#pragma once

#include <unistd.h>

#define USER_PROCESS 7

struct utmp {
    short ut_type;
    char ut_name[32];
};

static int utmp_place;

static inline void setutent(void) {
    utmp_place = 0;
}

static inline struct utmp *getutent(void) {
    static struct utmp user = { USER_PROCESS };
    if (utmp_place++ || getlogin_r(user.ut_name, sizeof user.ut_name))
        return 0;
    return &user;
}

static inline void endutent(void) {}
