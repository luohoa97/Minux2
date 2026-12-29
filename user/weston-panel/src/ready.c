/* Weston's program for the panel and the background, which also tells init when both are
 * on the screen. A window that opens before that doesn't leave room for the panel. */

#include "config.h"

#include <wayland-client.h>

#include "weston-desktop-shell-client-protocol.h"

void
minux_panel_is_ready(void);

static void
minux_desktop_ready(struct weston_desktop_shell *shell)
{
	weston_desktop_shell_desktop_ready(shell);
	/* First Weston has to hear of it. */
	wl_display_flush(wl_proxy_get_display((struct wl_proxy *)shell));
	minux_panel_is_ready();
}

#define weston_desktop_shell_desktop_ready minux_desktop_ready
#include "../../weston/source/clients/desktop-shell.c"
