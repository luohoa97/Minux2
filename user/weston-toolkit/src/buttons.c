/* Windows without a button to minimize them. Weston's panel has no list of windows, and
 * the keys that switch between them (Super and Tab) usually belong to the computer that
 * runs the virtual machine. So a minimized window would be gone. */

#include <config.h>

#include "shared/cairo-util.h"

struct window;

struct frame *minux_frame_create(struct theme *theme, int32_t width, int32_t height,
                                 uint32_t buttons, const char *title, cairo_surface_t *icon);
void minux_keep_window(struct window *window);

struct frame *minux_frame_create(struct theme *theme, int32_t width, int32_t height,
                                 uint32_t buttons, const char *title, cairo_surface_t *icon)
{
    buttons &= ~(uint32_t)FRAME_BUTTON_MINIMIZE;
    return frame_create(theme, width, height, buttons, title, icon);
}

/* For what is in menus. */
void minux_keep_window(struct window *window)
{
    (void)window;
}
