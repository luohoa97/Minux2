/* The connection of the program that draws the panel and the background.
 *
 * On Linux, Weston starts it, and only lets the client that it made for it place such
 * windows. Here, init starts it. Weston makes the client in advance, and only the program
 * with the right badge can connect to that. */

#include "config.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <libweston/libweston.h>
#include <libweston/shell-utils.h>

#include "desktop-shell/shell.h"

int
minux_expect_panel(void);

/* `desktop-shell/shell.c` calls this instead of `wet_client_start`. */
struct wl_client *
minux_wait_for_panel(struct weston_compositor *compositor, const char *path)
{
	struct wl_client *client;
	int socket = minux_expect_panel();

	/* What the last one drew would otherwise stay, with holes where a window moved. */
	weston_compositor_damage_all(compositor);
	if (socket < 0)
		return NULL;
	client = wl_client_create(compositor->wl_display, socket);
	if (!client)
		close(socket);
	return client;
}

/* `desktop-shell/shell.c` calls this instead of `wl_client_add_destroy_listener`, each time
 * after the function above.
 *
 * Weston would end if the panel's program did in the first 30 seconds, and stop waiting for
 * the next one after a few times. But init decides here how often it starts again, and
 * someone may have asked for that. So for Weston, each time is the first one, and it
 * started long ago. */
void
minux_watch_panel(struct wl_client *client, struct wl_listener *listener)
{
	struct desktop_shell *shell =
		wl_container_of(listener, shell, child.client_destroy_listener);

	shell->startup_time.tv_sec = INT32_MIN;
	shell->child.deathcount = 0;
	wl_client_add_destroy_listener(client, listener);
}

static void
nothing_committed(struct weston_surface *surface, struct weston_coord_surface origin)
{
}

/* `desktop-shell/shell.c` calls this instead of `weston_shell_utils_curtain_create`.
 *
 * While the screen fades in, there is a black surface in front of everything. The shell
 * marks it like the one behind a fullscreen window, where the private data is the window's
 * view, but here it's the shell itself. A click on that crashes Weston 16.0.2. So this
 * marks it as something else. */
struct weston_curtain *
minux_create_curtain(struct weston_compositor *compositor, struct weston_curtain_params *params)
{
	if (params->label && strcmp(params->label, "desktop shell fade surface") == 0) {
		params->surface_committed = nothing_committed;
		params->surface_private = NULL;
		/* The panel is already visible then, so clicks are for that. */
		params->capture_input = false;
	}
	return weston_shell_utils_curtain_create(compositor, params);
}

long
minux_random(void);

/* Weston calls this instead of `random`, for example to find a place for a new window. The
 * tests know these numbers, and where the windows are because of them. */
long
minux_random(void)
{
	return rand();
}
