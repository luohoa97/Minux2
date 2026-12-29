/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

struct inotify_event {
    int wd;
    unsigned mask, cookie, len;
    char name[];
};

int inotify_init(void);
int inotify_add_watch(int file, const char *path, unsigned mask);
