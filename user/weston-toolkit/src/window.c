/* Weston's code for windows, but some compositors draw the title bars themselves, such as
 * labwc. There, a window from here has none of its own, and looks like all others. Weston
 * doesn't offer that, so on Weston nothing changes. */

/* These are below. */
#define frame_create minux_frame_create
#define window_destroy weston_window_destroy
#define window_frame_create weston_window_frame_create
#define window_frame_set_child_size weston_window_frame_set_child_size

#include "../../weston/source/clients/window.c"

#undef window_destroy
#undef window_frame_create
#undef window_frame_set_child_size

#include "xdg-decoration-unstable-v1-client-protocol.h"

struct bar {
    struct window *window;
    struct zxdg_toplevel_decoration_v1 *decoration;
    struct bar *next;
};

/* The windows whose title bars the compositor draws. */
static struct bar *bars;

/* Each window has its own. A program can close its display and open another one. */
static struct zxdg_decoration_manager_v1 *find_manager(struct display *display)
{
    struct global *global;

    wl_list_for_each(global, &display->global_list, link) {
        if (strcmp(global->interface, "zxdg_decoration_manager_v1") == 0)
            return wl_registry_bind(display->registry, global->name,
                                    &zxdg_decoration_manager_v1_interface, 1);
    }
    return NULL;
}

struct widget *window_frame_create(struct window *window, void *data)
{
    struct zxdg_decoration_manager_v1 *manager = NULL;
    struct bar *bar;

    if (window->xdg_toplevel)
        manager = find_manager(window->display);
    if (!manager)
        return weston_window_frame_create(window, data);
    bar = xzalloc(sizeof *bar);
    bar->window = window;
    bar->decoration =
        zxdg_decoration_manager_v1_get_toplevel_decoration(manager, window->xdg_toplevel);
    zxdg_toplevel_decoration_v1_set_mode(bar->decoration,
                                         ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE);
    zxdg_decoration_manager_v1_destroy(manager);
    bar->next = bars;
    bars = bar;
    return window_add_widget(window, data);
}

void window_frame_set_child_size(struct widget *widget, int width, int height)
{
    if (widget->window->frame)
        weston_window_frame_set_child_size(widget, width, height);
    else
        window_schedule_resize(widget->window, width, height);
}

void window_destroy(struct window *window)
{
    /* The protocol wants this one gone before the window. */
    for (struct bar **place = &bars; *place; place = &(*place)->next) {
        struct bar *bar = *place;
        if (bar->window == window) {
            *place = bar->next;
            zxdg_toplevel_decoration_v1_destroy(bar->decoration);
            free(bar);
            break;
        }
    }
    weston_window_destroy(window);
}
