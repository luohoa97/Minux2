/* What Minux does differently from Linux, for labwc. The upstream files call these because
 * `build.rs` renames what they would call. */

#include <glib.h>
#include <stdbool.h>
#include <string.h>
#include <unistd.h>
#include <wayland-server-core.h>
#include <wlr/util/log.h>
#include "common/macros.h"
#include "common/spawn.h"

/* What a program may do beyond its own windows. init decides that, see `src/main.rs`. */
enum rights {
	FOR_EVERYONE = 0,
	/* Place panels, backgrounds and notifications, which can cover other windows. */
	PLACE_LAYERS = 1,
	/* See the names of all windows and workspaces, and control them. */
	CONTROL_WINDOWS = 2,
	/* See what's on the screen. */
	TAKE_SCREENSHOTS = 4,
};

/* The rights of the program at the other end of this connection. */
unsigned
minux_rights(int socket);

/* `prompt.c`: whether this program asks the user about permissions. */
bool
minux_may_prompt(int socket);
void
minux_allow_prompt(struct wl_display *display);

/* What programs see at all, and the right that each takes. Whatever isn't here, such as
 * pressing keys and reading what others copied, stays hidden from everyone. So does something
 * new in labwc or wlroots, until someone thought about it. */
static const struct {
	const char *name;
	enum rights needs;
} known[] = {
	{"org_kde_kwin_server_decoration_manager", FOR_EVERYONE},
	{"wl_compositor", FOR_EVERYONE},
	{"wl_data_device_manager", FOR_EVERYONE},
	{"wl_fixes", FOR_EVERYONE},
	{"wl_output", FOR_EVERYONE},
	{"wl_seat", FOR_EVERYONE},
	{"wl_shm", FOR_EVERYONE},
	{"wl_subcompositor", FOR_EVERYONE},
	{"wp_alpha_modifier_v1", FOR_EVERYONE},
	{"wp_color_manager_v1", FOR_EVERYONE},
	{"wp_color_representation_manager_v1", FOR_EVERYONE},
	{"wp_cursor_shape_manager_v1", FOR_EVERYONE},
	{"wp_fractional_scale_manager_v1", FOR_EVERYONE},
	{"wp_presentation", FOR_EVERYONE},
	{"wp_single_pixel_buffer_manager_v1", FOR_EVERYONE},
	{"wp_tearing_control_manager_v1", FOR_EVERYONE},
	{"wp_viewporter", FOR_EVERYONE},
	{"xdg_activation_v1", FOR_EVERYONE},
	{"xdg_toplevel_icon_manager_v1", FOR_EVERYONE},
	{"xdg_wm_base", FOR_EVERYONE},
	{"xdg_wm_dialog_v1", FOR_EVERYONE},
	{"zwp_idle_inhibit_manager_v1", FOR_EVERYONE},
	/* Pictures on the graphics card. Only programs that were handed the card have any. */
	{"zwp_linux_dmabuf_v1", FOR_EVERYONE},
	{"zwp_pointer_constraints_v1", FOR_EVERYONE},
	{"zwp_pointer_gestures_v1", FOR_EVERYONE},
	{"zwp_primary_selection_device_manager_v1", FOR_EVERYONE},
	{"zwp_relative_pointer_manager_v1", FOR_EVERYONE},
	{"zwp_tablet_manager_v2", FOR_EVERYONE},
	{"zwp_text_input_manager_v3", FOR_EVERYONE},
	{"zxdg_decoration_manager_v1", FOR_EVERYONE},
	{"zxdg_exporter_v1", FOR_EVERYONE},
	{"zxdg_exporter_v2", FOR_EVERYONE},
	{"zxdg_importer_v1", FOR_EVERYONE},
	{"zxdg_importer_v2", FOR_EVERYONE},
	{"zxdg_output_manager_v1", FOR_EVERYONE},
	{"zwlr_layer_shell_v1", PLACE_LAYERS},
	{"ext_foreign_toplevel_list_v1", CONTROL_WINDOWS},
	{"ext_workspace_manager_v1", CONTROL_WINDOWS},
	{"zwlr_foreign_toplevel_manager_v1", CONTROL_WINDOWS},
	{"ext_image_copy_capture_manager_v1", TAKE_SCREENSHOTS},
	{"ext_output_image_capture_source_manager_v1", TAKE_SCREENSHOTS},
	{"zwlr_screencopy_manager_v1", TAKE_SCREENSHOTS},
};

static wl_display_global_filter_func_t labwc_filter;

static bool
filter(const struct wl_client *client, const struct wl_global *global, void *data)
{
	const char *name = wl_global_get_interface(global)->name;
	/* It only looks up the socket. */
	int socket = wl_client_get_fd((struct wl_client *)client);
	unsigned has = minux_rights(socket);

	if (strcmp(name, "minux_prompt_v1") == 0)
		return minux_may_prompt(socket);
	for (size_t i = 0; i < ARRAY_SIZE(known); i++) {
		if (strcmp(name, known[i].name) == 0) {
			return (known[i].needs & ~has) == 0
				&& labwc_filter(client, global, data);
		}
	}
	return false;
}

/* `server.c` calls this instead of `wl_display_set_global_filter`.
 *
 * On Linux, labwc shows every client how to take screenshots, press keys, read what others
 * copied and control their windows, unless the settings forbid it to all of them. Here, a
 * program sees only what init lets it do. It can't use the rest either, even if it guesses
 * its number. */
void
minux_set_global_filter(struct wl_display *display, wl_display_global_filter_func_t next,
	void *data)
{
	labwc_filter = next;
	wl_display_set_global_filter(display, filter, data);
	minux_allow_prompt(display);
}

/* Takes the place of the one in `common/spawn.c`, whose child has a child of its own. A
 * child here is still the same program, so it can't, see `libc/src/vfork.rs`. */
void
spawn_async_no_shell(const char *command)
{
	GError *error = NULL;
	char **arguments = NULL;

	if (!g_shell_parse_argv(command, NULL, &arguments, &error)) {
		wlr_log(WLR_ERROR, "%s", error->message);
		g_error_free(error);
		return;
	}
	if (vfork() == 0) {
		execvp(arguments[0], arguments);
		wlr_log(WLR_INFO, "there is no program for \"%s\"", command);
		_exit(1);
	}
	g_strfreev(arguments);
}
