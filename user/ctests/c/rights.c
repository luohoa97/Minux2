/* What a compositor lets a program do, by the rights that init gave it. */

#include "tests.h"

#include <stdbool.h>
#include <stdlib.h>
#include <wayland-client.h>

/* Everything that reaches beyond a program's own windows, and the right that it takes. */
enum { LAYERS = 1, WINDOWS = 2, SCREENSHOTS = 4, NOBODY = 8 };
static const struct {
    const char *name;
    unsigned needs;
} powers[] = {
    {"zwlr_layer_shell_v1", LAYERS},
    {"zwlr_foreign_toplevel_manager_v1", WINDOWS},
    {"ext_foreign_toplevel_list_v1", WINDOWS},
    {"zwlr_screencopy_manager_v1", SCREENSHOTS},
    {"ext_image_copy_capture_manager_v1", SCREENSHOTS},
    /* Read and change what others copied. */
    {"zwlr_data_control_manager_v1", NOBODY},
    {"ext_data_control_manager_v1", NOBODY},
    /* Press keys, move the mouse, and read keys. */
    {"zwp_virtual_keyboard_manager_v1", NOBODY},
    {"zwlr_virtual_pointer_manager_v1", NOBODY},
    {"zwp_input_method_manager_v2", NOBODY},
    /* Lock the screen, change it, or turn it off. */
    {"ext_session_lock_manager_v1", NOBODY},
    {"zwlr_output_manager_v1", NOBODY},
    {"zwlr_output_power_manager_v1", NOBODY},
    /* Ask the user something in the name of the system. */
    {"minux_prompt_v1", NOBODY},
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

/* It has to hide at least so many globals. */
int test_rights(unsigned rights, unsigned least) {
    wl_log_set_handler_client(complain);
    if (!look())
        return failures;
    for (int i = 0; i < POWERS; i++) {
        bool allowed = !(powers[i].needs & ~rights);
        if (offered(powers[i].name) != allowed) {
            printf("FAILED: %s, but it's %s\n", powers[i].name, allowed ? "hidden" : "offered");
            failures++;
        }
    }
    /* The gaps between the numbers give away that there is more. */
    unsigned hidden = 0, last = 0;
    for (unsigned i = 1; i < MOST; i++)
        if (names[i])
            last = i;
    for (unsigned i = 1; i < last; i++) {
        if (names[i])
            continue;
        hidden++;
        if (!refused(i, powers[hidden % POWERS].name)) {
            printf("FAILED: global %u isn't refused, but: %s\n", i, complaint);
            failures++;
        }
    }
    CHECK(hidden >= least);
    printf("rights %u show %u, and %u others can't be used\n", rights, count, hidden);
    return failures;
}
