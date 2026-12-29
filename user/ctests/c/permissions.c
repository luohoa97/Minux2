/* What labwc offers to an ordinary program, and to the one that init trusts with the
 * desktop. */

#include "tests.h"

#include <stdbool.h>
#include <stdlib.h>
#include <wayland-client.h>

/* All of these reach beyond a program's own windows. */
static const char *const powers[] = {
    "zwlr_layer_shell_v1",                 /* place panels, over everything */
    "zwlr_foreign_toplevel_manager_v1",    /* see and control windows */
    "ext_foreign_toplevel_list_v1",        /* see them */
    "zwlr_screencopy_manager_v1",          /* take screenshots */
    "ext_image_copy_capture_manager_v1",   /* the same */
    "zwlr_export_dmabuf_manager_v1",       /* the same */
    "zwlr_data_control_manager_v1",        /* read and change what others copied */
    "ext_data_control_manager_v1",         /* the same */
    "zwp_virtual_keyboard_manager_v1",     /* press keys */
    "zwlr_virtual_pointer_manager_v1",     /* move the mouse */
    "zwp_input_method_manager_v2",         /* read keys */
    "ext_session_lock_manager_v1",         /* lock the screen */
    "zwlr_output_manager_v1",              /* change the screen */
};
enum { POWERS = sizeof powers / sizeof *powers, MOST = 100 };

/* The interface of each global, by its number. */
static char *names[MOST];
static unsigned count;

static void found(void *data, struct wl_registry *registry, unsigned number,
                  const char *interface, unsigned version) {
    CHECK(number < MOST);
    if (number < MOST && !names[number]) {
        names[number] = strdup(interface);
        count++;
    }
}

static void lost(void *data, struct wl_registry *registry, unsigned number) {}

static const struct wl_registry_listener listener = {found, lost};

static bool offered(const char *name) {
    for (int i = 0; i < MOST; i++)
        if (names[i] && strcmp(names[i], name) == 0)
            return true;
    return false;
}

static char complaint[200];

static void complain(const char *format, va_list arguments) {
    vsnprintf(complaint, sizeof complaint, format, arguments);
}

/* Asks for a global that wasn't offered, by its number, and says whether labwc refused. */
static bool refused(unsigned number, const char *name) {
    struct wl_display *display = wl_display_connect(NULL);
    if (!display)
        return false;
    struct wl_registry *registry = wl_display_get_registry(display);
    struct wl_interface interface = {name, 1, 0, NULL, 0, NULL};
    complaint[0] = 0;
    wl_registry_bind(registry, number, &interface, 1);
    bool failed = wl_display_roundtrip(display) < 0;
    wl_display_disconnect(display);
    /* For a wrong name, it would say what the right one is. */
    return failed && strstr(complaint, "is unavailable");
}

static bool look(void) {
    struct wl_display *display = wl_display_connect(NULL);
    CHECK(display);
    if (!display)
        return false;
    wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
    CHECK(wl_display_roundtrip(display) >= 0);
    wl_display_disconnect(display);
    /* Whoever it is can open windows. */
    CHECK(offered("wl_compositor") && offered("wl_shm") && offered("wl_seat"));
    CHECK(offered("xdg_wm_base"));
    return true;
}

int test_ordinary_program(void) {
    wl_log_set_handler_client(complain);
    if (!look())
        return failures;
    for (int i = 0; i < POWERS; i++)
        CHECK(!offered(powers[i]));
    /* The gaps between the numbers give away that there is more. */
    unsigned hidden = 0, last = 0;
    for (unsigned i = 1; i < MOST; i++)
        if (names[i])
            last = i;
    for (unsigned i = 1; i < last; i++) {
        if (names[i])
            continue;
        hidden++;
        if (!refused(i, powers[hidden % POWERS])) {
            printf("FAILED: global %u isn't refused, but: %s\n", i, complaint);
            failures++;
        }
    }
    CHECK(hidden >= 10);
    printf("an ordinary program sees %u, and can't use %u others\n", count, hidden);
    return failures;
}

int test_trusted_program(void) {
    if (!look())
        return failures;
    /* What a panel needs, and one that it won't, to see that the test above would notice. */
    CHECK(offered("zwlr_layer_shell_v1"));
    CHECK(offered("zwlr_foreign_toplevel_manager_v1"));
    CHECK(offered("zwlr_screencopy_manager_v1"));
    for (int i = 0; i < POWERS; i++)
        if (!offered(powers[i]))
            printf("labwc doesn't have %s\n", powers[i]);
    printf("the trusted program sees %u\n", count);
    return failures;
}
