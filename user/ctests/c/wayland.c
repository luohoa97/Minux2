/* A small compositor and a program with a window, both in here, connected by
 * libwayland. */

#ifdef __linux__
#define _GNU_SOURCE
#endif
#include "tests.h"

#include <errno.h>
#include <stdlib.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <unistd.h>
#include <wayland-client.h>
#include <wayland-server.h>

enum { WIDTH = 60, HEIGHT = 40, BYTES = WIDTH * HEIGHT * 4, OFFSET = 6400 };

/* The compositor. */

static struct wl_display *server;
static struct wl_event_loop *loop;
static struct wl_resource *buffer;
static struct wl_resource *callback;
static char title[32];
static unsigned commits, checksum, gone;

static void do_nothing(struct wl_client *client, struct wl_resource *resource) {}

static void surface_destroy(struct wl_client *client, struct wl_resource *resource) {
    wl_resource_destroy(resource);
}

static void surface_attach(struct wl_client *client, struct wl_resource *resource,
                           struct wl_resource *new, int32_t x, int32_t y) {
    CHECK(x == -3 && y == 4);
    buffer = new;
}

static void surface_damage(struct wl_client *client, struct wl_resource *resource, int32_t x,
                           int32_t y, int32_t width, int32_t height) {
    CHECK(x == 1 && y == 2 && width == 3 && height == -4);
}

static void surface_frame(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    callback = wl_resource_create(client, &wl_callback_interface, 1, id);
}

static void surface_commit(struct wl_client *client, struct wl_resource *resource) {
    struct wl_shm_buffer *shared = wl_shm_buffer_get(buffer);
    CHECK(shared && wl_shm_buffer_get_width(shared) == WIDTH);
    CHECK(wl_shm_buffer_get_format(shared) == WL_SHM_FORMAT_XRGB8888);
    wl_shm_buffer_begin_access(shared);
    unsigned *pixels = wl_shm_buffer_get_data(shared);
    checksum = 0;
    for (int i = 0; i < WIDTH * HEIGHT; i++)
        checksum = checksum * 31 + pixels[i];
    wl_shm_buffer_end_access(shared);
    wl_buffer_send_release(buffer);
    commits++;
}

static const struct wl_surface_interface surface_functions = {
    .destroy = surface_destroy,
    .attach = surface_attach,
    .damage = surface_damage,
    .frame = surface_frame,
    .commit = surface_commit,
};

static void surface_gone(struct wl_resource *resource) { gone++; }

static void create_surface(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    int version = wl_resource_get_version(resource);
    struct wl_resource *surface = wl_resource_create(client, &wl_surface_interface, version, id);
    wl_resource_set_implementation(surface, &surface_functions, NULL, surface_gone);
}

static const struct wl_compositor_interface compositor_functions = {
    .create_surface = create_surface,
};

static void bind_compositor(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    CHECK(data == &commits && version == 4);
    struct wl_resource *resource =
        wl_resource_create(client, &wl_compositor_interface, version, id);
    wl_resource_set_implementation(resource, &compositor_functions, NULL, NULL);
}

static void get_shell_surface(struct wl_client *client, struct wl_resource *resource, uint32_t id,
                              struct wl_resource *surface) {
    wl_resource_post_error(surface, WL_SURFACE_ERROR_INVALID_SIZE, "not %d", 42);
}

static const struct wl_shell_interface shell_functions = {.get_shell_surface = get_shell_surface};

static void bind_shell(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct wl_resource *resource = wl_resource_create(client, &wl_shell_interface, version, id);
    wl_resource_set_implementation(resource, &shell_functions, NULL, NULL);
}

static void get_keyboard(struct wl_client *client, struct wl_resource *resource, uint32_t id) {
    struct wl_resource *keyboard = wl_resource_create(client, &wl_keyboard_interface, 1, id);
    int file = memfd_create("keymap", 0);
    CHECK(write(file, "a keymap", 9) == 9);
    wl_keyboard_send_keymap(keyboard, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, file, 9);
    close(file);
}

static const struct wl_seat_interface seat_functions = {
    .get_pointer = NULL,
    .get_keyboard = get_keyboard,
    .get_touch = NULL,
    .release = do_nothing,
};

static void bind_seat(struct wl_client *client, void *data, uint32_t version, uint32_t id) {
    struct wl_resource *resource = wl_resource_create(client, &wl_seat_interface, version, id);
    wl_resource_set_implementation(resource, &seat_functions, NULL, NULL);
    wl_seat_send_capabilities(resource, WL_SEAT_CAPABILITY_KEYBOARD);
}

/* The program. */

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct wl_seat *seat;
static struct wl_shell *shell;
static unsigned formats, frame_time, releases;

static void format(void *data, struct wl_shm *shm, uint32_t format) { formats++; }
static const struct wl_shm_listener shm_listener = {format};

static void found(void *data, struct wl_registry *registry, uint32_t name, const char *interface,
                  uint32_t version) {
    if (strcmp(interface, "wl_compositor") == 0)
        compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 4);
    if (strcmp(interface, "wl_shm") == 0) {
        /* It says its formats as soon as someone binds it. */
        shm = wl_registry_bind(registry, name, &wl_shm_interface, 1);
        wl_shm_add_listener(shm, &shm_listener, NULL);
    }
    if (strcmp(interface, "wl_seat") == 0)
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
    if (strcmp(interface, "wl_shell") == 0)
        shell = wl_registry_bind(registry, name, &wl_shell_interface, 1);
}

static void lost(void *data, struct wl_registry *registry, uint32_t name) {}
static const struct wl_registry_listener registry_listener = {found, lost};

static void drawn(void *data, struct wl_callback *callback, uint32_t time) { frame_time = time; }
static const struct wl_callback_listener frame_listener = {drawn};

static void released(void *data, struct wl_buffer *buffer) { releases++; }
static const struct wl_buffer_listener buffer_listener = {released};

static void keymap(void *data, struct wl_keyboard *keyboard, uint32_t format, int file,
                   uint32_t size) {
    char *text = mmap(NULL, size, PROT_READ, MAP_PRIVATE, file, 0);
    CHECK(text != MAP_FAILED && size == 9);
    strcpy(title, text);
    munmap(text, size);
    close(file);
}
static const struct wl_keyboard_listener keyboard_listener = {.keymap = keymap};

/* Lets both do whatever they can. */
static int run(struct wl_display *display) {
    for (int i = 0; i < 4; i++) {
        wl_display_flush(display);
        wl_event_loop_dispatch(loop, 0);
        wl_display_flush_clients(server);
        while (wl_display_prepare_read(display) != 0)
            wl_display_dispatch_pending(display);
        wl_display_read_events(display);
        if (wl_display_dispatch_pending(display) < 0)
            return -1;
    }
    return 0;
}

/* The loop with other things in it. */

static int order[8], count;

static int on_timer(void *data) {
    order[count++] = *(int *)data;
    return 0;
}

static int on_event(int file, uint32_t mask, void *data) {
    uint64_t number;
    CHECK(mask == WL_EVENT_READABLE && read(file, &number, 8) == 8 && number == 6);
    order[count++] = 6;
    return 0;
}

static void on_idle(void *data) { order[count++] = 7; }

static void test_loop(void) {
    static int numbers[] = {1, 2, 3};
    struct wl_event_source *timers[3];
    for (int i = 0; i < 3; i++)
        timers[i] = wl_event_loop_add_timer(loop, on_timer, &numbers[i]);
    int counter = eventfd(6, EFD_CLOEXEC);
    struct wl_event_source *event =
        wl_event_loop_add_fd(loop, counter, WL_EVENT_READABLE, on_event, NULL);
    CHECK(event && timers[2]);
    wl_event_loop_add_idle(loop, on_idle, NULL);
    wl_event_source_timer_update(timers[0], 90);
    wl_event_source_timer_update(timers[1], 30);
    wl_event_source_timer_update(timers[2], 60);
    while (count < 5)
        CHECK(wl_event_loop_dispatch(loop, -1) == 0);
    CHECK(order[0] == 7 && order[1] == 6 && order[2] == 2 && order[3] == 3 && order[4] == 1);
    for (int i = 0; i < 3; i++)
        wl_event_source_remove(timers[i]);
    wl_event_source_remove(event);
    close(counter);
}

int test_wayland(void) {
    server = wl_display_create();
    CHECK(server != NULL);
    loop = wl_display_get_event_loop(server);
    test_loop();
    CHECK(wl_global_create(server, &wl_compositor_interface, 4, &commits, bind_compositor));
    CHECK(wl_global_create(server, &wl_shell_interface, 1, NULL, bind_shell));
    CHECK(wl_global_create(server, &wl_seat_interface, 1, NULL, bind_seat));
    CHECK(wl_display_init_shm(server) == 0);
    int ends[2];
    CHECK(socketpair(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0, ends) == 0);
    struct wl_client *client = wl_client_create(server, ends[0]);
    struct wl_display *display = wl_display_connect_to_fd(ends[1]);
    CHECK(client && display);

    struct wl_registry *registry = wl_display_get_registry(display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    CHECK(run(display) == 0 && compositor && shm && seat && shell);
    struct wl_keyboard *keyboard = wl_seat_get_keyboard(seat);
    wl_keyboard_add_listener(keyboard, &keyboard_listener, NULL);
    CHECK(run(display) == 0 && formats >= 2 && strcmp(title, "a keymap") == 0);

    /* The picture is at the end of the pool, which has to grow for it. */
    int file = memfd_create("pixels", MFD_CLOEXEC);
    CHECK(ftruncate(file, BYTES) == 0);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, file, BYTES);
    CHECK(run(display) == 0);
    CHECK(ftruncate(file, OFFSET + BYTES) == 0);
    wl_shm_pool_resize(pool, OFFSET + BYTES);
    unsigned *pixels = mmap(NULL, OFFSET + BYTES, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
    CHECK(pixels != MAP_FAILED);
    unsigned expected = 0;
    for (int i = 0; i < WIDTH * HEIGHT; i++) {
        pixels[OFFSET / 4 + i] = i * 12345;
        expected = expected * 31 + i * 12345;
    }
    struct wl_buffer *picture = wl_shm_pool_create_buffer(pool, OFFSET, WIDTH, HEIGHT, WIDTH * 4,
                                                          WL_SHM_FORMAT_XRGB8888);
    wl_shm_pool_destroy(pool);
    close(file);
    wl_buffer_add_listener(picture, &buffer_listener, NULL);
    struct wl_surface *surface = wl_compositor_create_surface(compositor);
    wl_surface_attach(surface, picture, -3, 4);
    wl_surface_damage(surface, 1, 2, 3, -4);
    wl_callback_add_listener(wl_surface_frame(surface), &frame_listener, NULL);
    wl_surface_commit(surface);
    CHECK(run(display) == 0 && commits == 1 && checksum == expected && releases == 1);
    wl_callback_send_done(callback, 4242);
    wl_resource_destroy(callback);
    CHECK(run(display) == 0 && frame_time == 4242);

    struct wl_surface *other = wl_compositor_create_surface(compositor);
    wl_surface_destroy(other);
    CHECK(run(display) == 0 && gone == 1);

    /* A mistake ends the connection, and says why. */
    wl_shell_get_shell_surface(shell, surface);
    const struct wl_interface *interface;
    CHECK(run(display) == -1 && errno == EPROTO);
    CHECK(wl_display_get_protocol_error(display, &interface, NULL) ==
          WL_SURFACE_ERROR_INVALID_SIZE);
    CHECK(interface == &wl_surface_interface && gone == 2);
    munmap(pixels, OFFSET + BYTES);
    wl_display_disconnect(display);
    wl_display_destroy_clients(server);
    wl_display_destroy(server);
    return failures;
}
