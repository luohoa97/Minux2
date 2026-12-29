/* Windows for compositors that only take pictures in ordinary memory, through `wl_shm`. The
 * card draws them too, but then each one gets copied from there. Mesa's own way to do that is
 * only for tests, and talks to a server.
 *
 * Without a card, this fails, and so does `eglInitialize`. */

#include <fcntl.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <unistd.h>

#include "frontend/sw_winsys.h"
#include "frontend/winsys_handle.h"
#include "pipe/p_context.h"
#include "pipe/p_screen.h"
#include "pipe/p_state.h"
#include "util/simple_mtx.h"
#include "util/u_inlines.h"
#include "virgl/drm/virgl_drm_public.h"

#include "softpipe/sp_public.h"

/* What belongs to a screen. */
struct readback {
    struct readback *next;
    struct pipe_screen *screen;
    struct sw_winsys *windows;
    void (*destroy)(struct pipe_screen *screen);
};

static struct readback *all;
static simple_mtx_t lock = SIMPLE_MTX_INITIALIZER;

static struct readback **find(struct pipe_screen *screen) {
    struct readback **at = &all;
    while (*at && (*at)->screen != screen)
        at = &(*at)->next;
    return at;
}

static void destroy(struct pipe_screen *screen) {
    simple_mtx_lock(&lock);
    struct readback **at = find(screen);
    struct readback *old = *at;
    *at = old->next;
    simple_mtx_unlock(&lock);
    old->destroy(screen);
    free(old);
}

static void show(struct pipe_screen *screen, struct pipe_context *context,
                 struct pipe_resource *picture, unsigned level, unsigned layer, void *window,
                 unsigned box_count, struct pipe_box *boxes) {
    simple_mtx_lock(&lock);
    struct sw_winsys *windows = (*find(screen))->windows;
    simple_mtx_unlock(&lock);

    /* This waits until the card is done, and copies the picture from there. */
    struct pipe_transfer *transfer;
    void *pixels = pipe_texture_map(context, picture, level, layer, PIPE_MAP_READ, 0, 0,
                                    picture->width0, picture->height0, &transfer);
    if (!pixels)
        return;
    struct winsys_handle where = {.size = UINT32_MAX};
    struct sw_displaytarget *target = windows->displaytarget_create_mapped(
        windows, picture->bind, picture->format, picture->width0, picture->height0,
        transfer->stride, pixels, &where);
    if (target) {
        windows->displaytarget_display(windows, target, window, box_count, boxes);
        windows->displaytarget_destroy(windows, target);
    }
    pipe_texture_unmap(context, transfer);
}

struct pipe_screen *softpipe_create_screen(struct sw_winsys *windows) {
    int card = open("/dev/dri/renderD128", O_RDWR | O_CLOEXEC);
    if (card < 0)
        return NULL;
    /* It keeps a copy of the number. */
    struct pipe_screen *screen = virgl_drm_screen_create(card, NULL);
    close(card);
    if (!screen)
        return NULL;
    struct readback *new = malloc(sizeof *new);
    if (!new) {
        screen->destroy(screen);
        return NULL;
    }
    *new = (struct readback){
        .screen = screen,
        .windows = windows,
        .destroy = screen->destroy,
    };
    screen->destroy = destroy;
    screen->flush_frontbuffer = show;
    simple_mtx_lock(&lock);
    new->next = all;
    all = new;
    simple_mtx_unlock(&lock);
    return screen;
}
