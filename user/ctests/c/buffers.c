/* What happens to a picture's memory when the program is done with it, but not the
 * compositor. */

#include "tests.h"

#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>

enum { WIDTH = 64, HEIGHT = 64, BYTES = WIDTH * HEIGHT * 4 };

static struct wl_shm *shm;

static void found(void *data, struct wl_registry *registry, unsigned number,
                  const char *interface, unsigned version) {
    if (strcmp(interface, "wl_shm") == 0)
        shm = wl_registry_bind(registry, number, &wl_shm_interface, 1);
}

static void lost(void *data, struct wl_registry *registry, unsigned number) {}

static const struct wl_registry_listener listener = {found, lost};

/* Makes a picture like KDE does: with nothing left of its memory here. Says where that was. */
static struct wl_buffer *draw(void **place) {
    int file = memfd_create("picture", MFD_CLOEXEC);
    CHECK(ftruncate(file, BYTES) == 0);
    *place = mmap(NULL, BYTES, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
    CHECK(*place != MAP_FAILED);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, file, BYTES);
    struct wl_buffer *picture =
        wl_shm_pool_create_buffer(pool, 0, WIDTH, HEIGHT, WIDTH * 4, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    munmap(*place, BYTES);
    close(file);
    return picture;
}

int test_buffers(void) {
    struct wl_display *display = wl_display_connect(NULL);
    CHECK(display);
    if (!display)
        return failures;
    wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
    CHECK(wl_display_roundtrip(display) >= 0 && shm);

    void *first, *second, *third, *fourth;
    struct wl_buffer *old = draw(&first);
    /* Before the compositor has read about it, and after. */
    draw(&second);
    CHECK(second != first);
    CHECK(wl_display_roundtrip(display) >= 0);
    draw(&third);
    CHECK(third != first && third != second);

    /* It can be used again once the compositor has let go of it. */
    wl_buffer_destroy(old);
    CHECK(wl_display_roundtrip(display) >= 0);
    draw(&fourth);
    CHECK(fourth == first);
    CHECK(wl_display_roundtrip(display) >= 0);
    wl_display_disconnect(display);
    if (!failures)
        printf("pictures stay as long as someone shows them\n");
    return failures;
}
