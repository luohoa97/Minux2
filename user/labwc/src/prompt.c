/* The question whether a downloaded program may do something, in front of everything else.
 *
 * Only one program can show such a thing, `user/ask-permission`, and the others don't even see
 * that there is a way. While it's there, labwc believes that the screen is locked: windows
 * can't get keys or clicks, and no shortcut does anything. */

#include <drm_fourcc.h>
#include <stdint.h>
#include <stdlib.h>
#include <wayland-server-core.h>
#include <wlr/render/wlr_texture.h>
#include <wlr/types/wlr_buffer.h>
#include <wlr/types/wlr_compositor.h>
#include <wlr/types/wlr_output.h>
#include <wlr/types/wlr_scene.h>
#include <wlr/types/wlr_seat.h>
#include "cycle.h"
#include "labwc.h"
#include "menu/menu.h"
#include "node.h"
#include "output.h"
#include "session-lock.h"
#include "view.h"

#include "minux-prompt-v1-server-protocol.h"
#include "shared/blur.h"

/* wlroots' `backend.c` */
struct wlr_buffer *
minux_last_frame(void);
extern void (*minux_before_input)(void);

static struct {
	/* The program's connection, the surface and its place on the screen. The last one is only
	 * there while the surface has a picture. */
	struct wl_resource *resource;
	struct wlr_surface *surface;
	struct wlr_scene_tree *tree;
	struct wl_listener surface_destroyed;
	struct wl_listener resized;
	bool listens;
} prompt;

static struct output *
screen(void)
{
	if (wl_list_empty(&server.outputs))
		return NULL;
	return wl_container_of(server.outputs.next, (struct output *)NULL, link);
}

/* Ends whatever else takes the keyboard or the mouse for itself. */
static void
end_grabs(void)
{
	struct wlr_seat *seat = server.seat.wlr_seat;

	switch (server.input_mode) {
	case LAB_INPUT_STATE_MOVE:
	case LAB_INPUT_STATE_RESIZE:
		interactive_cancel(server.grabbed_view);
		break;
	case LAB_INPUT_STATE_MENU:
		menu_close_root();
		break;
	case LAB_INPUT_STATE_CYCLE:
		cycle_finish(/*switch_focus*/ false);
		break;
	case LAB_INPUT_STATE_PASSTHROUGH:
		break;
	}
	if (wlr_seat_pointer_has_grab(seat))
		wlr_seat_pointer_end_grab(seat);
	if (wlr_seat_keyboard_has_grab(seat))
		wlr_seat_keyboard_end_grab(seat);
}

/* Before each key, click and motion. Programs can still open windows and menus, which can take
 * all input for themselves. But none of them gets to see any of it. */
static void
guard(void)
{
	struct wlr_seat *seat = server.seat.wlr_seat;

	if (!prompt.tree)
		return;
	end_grabs();
	if (seat->keyboard_state.focused_surface != prompt.surface)
		seat_focus_lock_surface(&server.seat, prompt.surface);
	cursor_update_focus();
}

/* The surface. */

static void
guard_soon(void *data)
{
	guard();
}

static void
surface_commit(struct wlr_surface *surface)
{
	struct session_lock_manager *manager = server.session_lock_manager;
	struct output *output = screen();

	if (prompt.tree || surface != prompt.surface || !output
			|| !wlr_surface_has_buffer(surface)) {
		return;
	}
	wlr_surface_map(surface);
	prompt.tree = wlr_scene_subsurface_tree_create(output->session_lock_tree, surface);
	if (!prompt.tree)
		return;
	node_descriptor_create(&prompt.tree->node, LAB_NODE_SESSION_LOCK_SURFACE,
		/*view*/ NULL, /*data*/ NULL);
	end_grabs();
	cursor_context_save(&server.seat.pressed, NULL);
	/* As `session-lock.c` does it. Usually `still` knows already. */
	if (!manager->last_active_view)
		manager->last_active_view = server.active_view;
	seat_focus_surface(&server.seat, NULL);
	manager->locked = true;
	/* The surface only has its picture after this. */
	wl_event_loop_add_idle(server.wl_event_loop, guard_soon, NULL);
}

static void
surface_destroyed(struct wl_listener *listener, void *data)
{
	struct session_lock_manager *manager = server.session_lock_manager;

	wl_list_remove(&prompt.surface_destroyed.link);
	prompt.surface = NULL;
	if (!prompt.tree)
		return;
	wlr_scene_node_destroy(&prompt.tree->node);
	prompt.tree = NULL;
	manager->locked = false;
	/* In front of what opened meanwhile. */
	if (manager->last_active_view)
		desktop_focus_view(manager->last_active_view, /*raise*/ true);
	else
		desktop_focus_topmost_view();
	manager->last_active_view = NULL;
	cursor_update_focus();
}

static const struct wlr_surface_role role = {
	.name = "minux_prompt_v1",
	.no_object = true,
	.commit = surface_commit,
};

/* Requests. */

static void
destroy(struct wl_client *client, struct wl_resource *resource)
{
	wl_resource_destroy(resource);
}

/* Blurs the last frame. */
static bool
blur(struct wlr_buffer *frame, uint32_t *to, size_t to_row)
{
	struct wlr_texture *texture;
	uint32_t format;
	size_t stride;
	void *from;
	bool done;

	if (wlr_buffer_begin_data_ptr_access(frame, WLR_BUFFER_DATA_PTR_ACCESS_READ, &from,
			&format, &stride)) {
		done = minux_blur(from, stride / 4, to, to_row, frame->width, frame->height);
		wlr_buffer_end_data_ptr_access(frame);
		return done;
	}
	/* It's on the graphics card. */
	texture = wlr_texture_from_buffer(server.renderer, frame);
	if (!texture)
		return false;
	stride = (size_t)frame->width * 4;
	from = malloc(stride * frame->height);
	done = from && wlr_texture_read_pixels(texture, &(struct wlr_texture_read_pixels_options){
			.data = from,
			.format = DRM_FORMAT_XRGB8888,
			.stride = stride,
		}) && minux_blur(from, stride / 4, to, to_row, frame->width, frame->height);
	free(from);
	wlr_texture_destroy(texture);
	return done;
}

static void
still(struct wl_client *client, struct wl_resource *resource, struct wl_resource *buffer_resource)
{
	struct wlr_buffer *frame = minux_last_frame();
	struct wlr_buffer *buffer = wlr_buffer_try_from_resource(buffer_resource);
	uint32_t to_format;
	size_t to_stride;
	void *to;
	bool fits, done = false;

	if (!buffer) {
		wl_client_post_no_memory(client);
		return;
	}
	fits = frame && buffer->width == frame->width && buffer->height == frame->height;
	if (!fits || !wlr_buffer_begin_data_ptr_access(buffer, WLR_BUFFER_DATA_PTR_ACCESS_WRITE,
			&to, &to_format, &to_stride)) {
		wlr_buffer_unlock(buffer);
		wl_resource_post_error(resource, MINUX_PROMPT_V1_ERROR_BUFFER,
			"the picture doesn't fit");
		return;
	}
	/* The user gets back what they see behind the question, and not what opened since. */
	if (!prompt.tree)
		server.session_lock_manager->last_active_view = server.active_view;
	fits = to_stride / 4 >= (size_t)frame->width && to_stride % 4 == 0;
	if (fits)
		done = blur(frame, to, to_stride / 4);
	wlr_buffer_end_data_ptr_access(buffer);
	wlr_buffer_unlock(buffer);
	if (!fits) {
		wl_resource_post_error(resource, MINUX_PROMPT_V1_ERROR_BUFFER,
			"the picture doesn't fit");
	} else if (done) {
		minux_prompt_v1_send_done(resource);
	} else {
		wl_client_post_no_memory(client);
	}
}

static void
show(struct wl_client *client, struct wl_resource *resource, struct wl_resource *surface_resource)
{
	struct wlr_surface *surface = wlr_surface_from_resource(surface_resource);

	if (prompt.surface) {
		wl_resource_post_error(resource, MINUX_PROMPT_V1_ERROR_BUSY,
			"there is a question already");
		return;
	}
	if (!wlr_surface_set_role(surface, &role, resource, MINUX_PROMPT_V1_ERROR_ROLE))
		return;
	prompt.surface = surface;
	prompt.surface_destroyed.notify = surface_destroyed;
	wl_signal_add(&surface->events.destroy, &prompt.surface_destroyed);
}

static const struct minux_prompt_v1_interface requests = {
	.destroy = destroy,
	.still = still,
	.show = show,
};

static void
send_size(int width, int height)
{
	if (prompt.resource)
		minux_prompt_v1_send_size(prompt.resource, width, height);
}

static void
resized(struct wl_listener *listener, void *data)
{
	struct wlr_output_event_commit *event = data;

	if (event->state->committed & WLR_OUTPUT_STATE_MODE)
		send_size(event->output->width, event->output->height);
}

static void
resource_destroyed(struct wl_resource *resource)
{
	if (prompt.resource == resource)
		prompt.resource = NULL;
}

static void
bind(struct wl_client *client, void *data, uint32_t version, uint32_t id)
{
	struct output *output = screen();
	struct wlr_buffer *frame = minux_last_frame();
	struct wl_resource *resource =
		wl_resource_create(client, &minux_prompt_v1_interface, version, id);

	if (!resource) {
		wl_client_post_no_memory(client);
		return;
	}
	wl_resource_set_implementation(resource, &requests, NULL, resource_destroyed);
	prompt.resource = resource;
	/* There is one screen, and it stays. */
	if (output && !prompt.listens) {
		prompt.listens = true;
		prompt.resized.notify = resized;
		wl_signal_add(&output->wlr_output->events.commit, &prompt.resized);
	}
	if (frame)
		send_size(frame->width, frame->height);
}

/* `glue.c` decides who sees it. */
void
minux_allow_prompt(struct wl_display *display)
{
	minux_before_input = guard;
	if (!wl_global_create(display, &minux_prompt_v1_interface, 1, NULL, bind))
		abort();
}
