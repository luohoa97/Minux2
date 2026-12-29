/* A program with a window has no terminal, so what LXQt's programs say goes to a file. */
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>


__attribute__((constructor)) static void keep_messages(void)
{
    char path[256];
    const char *home = getenv("HOME");
    if (!home)
        return;
    snprintf(path, sizeof(path), "%s/.cache/lxqt.log", home);
    int file = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    if (file < 0)
        return;
    dup2(file, 1);
    dup2(file, 2);
    if (file > 2)
        close(file);
}
