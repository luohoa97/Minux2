/* The menu without what can't work here: this program is one terminal, which can't open
 * another, and windows can't be brought back once they are minimized. */

#include "../../weston/source/clients/window.h"

enum { FIRST = 1, COUNT = 2 };

static menu_func_t picked;

void minux_show_menu(struct display *display, struct input *input, uint32_t time,
                     struct window *parent, int32_t x, int32_t y, menu_func_t func,
                     const char **entries, int count);

static void pick(void *data, struct input *input, int index)
{
    /* -1 is none of them. */
    if (index >= 0)
        picked(data, input, index + FIRST);
}

void minux_show_menu(struct display *display, struct input *input, uint32_t time,
                     struct window *parent, int32_t x, int32_t y, menu_func_t func,
                     const char **entries, int count)
{
    (void)count;
    picked = func;
    window_show_menu(display, input, time, parent, x, y, pick, entries + FIRST, COUNT);
}
