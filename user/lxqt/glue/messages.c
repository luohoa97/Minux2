/* A program with a window has no terminal, so what the programs of a desktop say goes to a
 * file with its name. Init starts programs without a name, so the service list can set one. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

__attribute__((constructor)) void lxqt_keep_messages(void)
{
    char path[256];
    const char *home = getenv("HOME");
    const char *cache = getenv("XDG_CACHE_HOME");
    if (!home)
        return;
    const char *name = getenv("LOG_NAME");
    if (!name)
        name = program_invocation_short_name;
    if (cache)
        snprintf(path, sizeof(path), "%s/%s.log", cache, name);
    else
        snprintf(path, sizeof(path), "%s/.cache/%s.log", home, name);
    unsetenv("LOG_NAME");
    int file = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (file < 0)
        return;
    dup2(file, 1);
    dup2(file, 2);
    if (file > 2)
        close(file);
}
