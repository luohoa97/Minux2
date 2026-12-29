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

/* Whether this end of a connection leads to a program that init trusts with the desktop. */
bool
minux_is_trusted(int socket);

/* What every program may use: its own windows, what someone does in them, and what it copies.
 * This is a list of what is allowed, so that something new in labwc or wlroots stays hidden
 * until someone thought about it. */
static const char *const for_everyone[] = {
	"org_kde_kwin_server_decoration_manager",
	"wl_compositor",
	"wl_data_device_manager",
	"wl_fixes",
	"wl_output",
	"wl_seat",
	"wl_shm",
	"wl_subcompositor",
	"wp_alpha_modifier_v1",
	"wp_color_manager_v1",
	"wp_color_representation_manager_v1",
	"wp_cursor_shape_manager_v1",
	"wp_fractional_scale_manager_v1",
	"wp_presentation",
	"wp_single_pixel_buffer_manager_v1",
	"wp_tearing_control_manager_v1",
	"wp_viewporter",
	"xdg_activation_v1",
	"xdg_toplevel_icon_manager_v1",
	"xdg_wm_base",
	"xdg_wm_dialog_v1",
	"zwp_idle_inhibit_manager_v1",
	"zwp_pointer_constraints_v1",
	"zwp_pointer_gestures_v1",
	"zwp_primary_selection_device_manager_v1",
	"zwp_relative_pointer_manager_v1",
	"zwp_tablet_manager_v2",
	"zwp_text_input_manager_v3",
	"zxdg_decoration_manager_v1",
	"zxdg_exporter_v1",
	"zxdg_exporter_v2",
	"zxdg_importer_v1",
	"zxdg_importer_v2",
	"zxdg_output_manager_v1",
};

static wl_display_global_filter_func_t labwc_filter;

static bool
filter(const struct wl_client *client, const struct wl_global *global, void *data)
{
	const char *name = wl_global_get_interface(global)->name;
	/* It only looks up the socket. */
	int socket = wl_client_get_fd((struct wl_client *)client);
	bool allowed = minux_is_trusted(socket);
	for (size_t i = 0; !allowed && i < ARRAY_SIZE(for_everyone); i++) {
		allowed = strcmp(name, for_everyone[i]) == 0;
	}
	return allowed && labwc_filter(client, global, data);
}

/* `server.c` calls this instead of `wl_display_set_global_filter`.
 *
 * On Linux, labwc shows every client how to take screenshots, press keys, read what others
 * copied and control their windows, unless the settings forbid it to all of them. Here, only
 * the programs that init trusts see any of that. The others can't use it either, even if they
 * guess its number. */
void
minux_set_global_filter(struct wl_display *display, wl_display_global_filter_func_t next,
	void *data)
{
	labwc_filter = next;
	wl_display_set_global_filter(display, filter, data);
}

/* Takes the place of the one in `common/spawn.c`, whose child has a child of its own. A
 * child here is still the same program, so it can't, see `libc-shim/src/vfork.rs`. */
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
int stub_text_w;
