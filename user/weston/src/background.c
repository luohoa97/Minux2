/* The background of the desktop. Weston leaves it to a program of its own, which needs
 * Cairo, and Minux doesn't have that yet. This is a module instead. */

#include "config.h"

#include <libweston/libweston.h>
#include <libweston/shell-utils.h>

#include "shared/helpers.h"

int
minux_background_init(struct weston_compositor *compositor, int *count, char *arguments[])
{
	static struct weston_layer layer;
	struct weston_output *output;

	weston_layer_init(&layer, compositor);
	weston_layer_set_position(&layer, WESTON_LAYER_POSITION_BACKGROUND);
	wl_list_for_each(output, &compositor->output_list, link) {
		/* The same color as Easton's. */
		struct weston_curtain_params params = {
			.label = "background",
			.r = 0x2b / 255.0f,
			.g = 0x3a / 255.0f,
			.b = 0x4a / 255.0f,
			.a = 1.0f,
			.pos = output->pos,
			.width = output->width,
			.height = output->height,
		};
		struct weston_curtain *curtain =
			weston_shell_utils_curtain_create(compositor, &params);

		if (!curtain)
			return -1;
		weston_view_move_to_layer(curtain->view, &layer.view_list);
		/* The desktop shell draws nothing until there is a background. */
		weston_output_set_ready(output);
	}
	return 0;
}
