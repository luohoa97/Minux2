/* The connection of the program that draws the panel and the background.
 *
 * On Linux, Weston starts it, and only lets the client that it made for it place such
 * windows. Here, init starts it. Weston makes the client in advance, and only the program
 * with the right badge can connect to that. */

#include "config.h"

#include <unistd.h>

#include <libweston/libweston.h>

int
minux_expect_panel(void);

/* `desktop-shell/shell.c` calls this instead of `wet_client_start`. */
struct wl_client *
minux_wait_for_panel(struct weston_compositor *compositor, const char *path)
{
	struct wl_client *client;
	int socket = minux_expect_panel();

	if (socket < 0)
		return NULL;
	client = wl_client_create(compositor->wl_display, socket);
	if (!client)
		close(socket);
	return client;
}
