/* Pasting, which the terminal wants to happen by itself: another program should write
 * right to the file from forkpty. A file can't go to another program yet, and trying it
 * would end the connection to the compositor. So this only says that it can't. */

#include <stdio.h>

struct input;

int minux_paste(struct input *input, const char *type, int file);

int minux_paste(struct input *input, const char *type, int file)
{
    (void)input, (void)type, (void)file;
    fprintf(stderr, "can't paste yet\n");
    return -1;
}
