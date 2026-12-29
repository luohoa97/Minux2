/* The question whether a downloaded program may do something, in front of everything else.
 *
 * Only one program can show such a thing, `user/ask-permission`, and the others don't even
 * see that there is a way. While it's there, that one gets all keys and clicks. So nobody can
 * cover the question, press its buttons, or read the answer. */

#include "config.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <libweston/libweston.h>
#include <libweston/shell-utils.h>

#include "backend.h"
#include "libweston-internal.h"
#include "minux-prompt-v1-server-protocol.h"
#include "shared/blur.h"

#include "frame.h"

/* Whether init's list says that this program asks the user. */
bool
minux_may_prompt(int socket);

static struct {
	struct weston_compositor *compositor;
	struct weston_layer layer;
	struct wl_listener resized;
	/* The program's connection, the surface and its place on the screen. The last one is only
	 * there once the surface has a picture. */
	struct wl_resource *resource;
	struct weston_surface *surface;
	struct weston_view *view;
	struct wl_listener surface_destroyed;
	struct weston_pointer_grab pointer;
	struct weston_keyboard_grab keyboard;
	/* The surface that gets the keyboard back. */
	struct weston_surface *before;
	struct wl_listener before_destroyed;
} prompt;

static struct weston_output *
screen(void)
{
	struct wl_list *outputs = &prompt.compositor->output_list;

	if (wl_list_empty(outputs))
		return NULL;
	return wl_container_of(outputs->next, (struct weston_output *)NULL, link);
}

/* What gets the input. */

static void
pointer_focus(struct weston_pointer_grab *grab)
{
	if (grab->pointer->focus != prompt.view)
		weston_pointer_set_focus(grab->pointer, prompt.view);
}

static void
pointer_motion(struct weston_pointer_grab *grab, const struct weston_pointer_motion_event *event)
{
	weston_pointer_send_motion(grab->pointer, event);
}

static void
pointer_button(struct weston_pointer_grab *grab, const struct weston_pointer_button_event *event)
{
	weston_pointer_send_button(grab->pointer, event);
}

static void
pointer_axis(struct weston_pointer_grab *grab, const struct weston_pointer_axis_event *event)
{
}

static void
pointer_axis_source(struct weston_pointer_grab *grab, uint32_t source)
{
}

static void
pointer_frame(struct weston_pointer_grab *grab)
{
	weston_pointer_send_frame(grab->pointer);
}

/* Whatever wants this to end has to wait for the answer. */
static void
pointer_cancel(struct weston_pointer_grab *grab)
{
}

static const struct weston_pointer_grab_interface pointer_interface = {
	.focus = pointer_focus,
	.motion = pointer_motion,
	.button = pointer_button,
	.axis = pointer_axis,
	.axis_source = pointer_axis_source,
	.frame = pointer_frame,
	.cancel = pointer_cancel,
};

static void
keyboard_key(struct weston_keyboard_grab *grab, const struct weston_key_event *event)
{
	weston_keyboard_send_key(grab->keyboard, event);
}

static void
keyboard_modifiers(struct weston_keyboard_grab *grab, uint32_t serial, uint32_t depressed,
		   uint32_t latched, uint32_t locked, uint32_t group)
{
	weston_keyboard_send_modifiers(grab->keyboard, serial, depressed, latched, locked, group);
}

static void
keyboard_cancel(struct weston_keyboard_grab *grab)
{
}

static const struct weston_keyboard_grab_interface keyboard_interface = {
	.key = keyboard_key,
	.modifiers = keyboard_modifiers,
	.cancel = keyboard_cancel,
};

static void
forget_before(void)
{
	if (prompt.before)
		wl_list_remove(&prompt.before_destroyed.link);
	prompt.before = NULL;
}

static void
before_destroyed(struct wl_listener *listener, void *data)
{
	forget_before();
}

/* The backend calls this before each key, click and motion. Programs can still open windows,
 * which then get the keyboard, or start something that takes all input for itself, like a
 * menu. But none of them gets to see any of it. */
void
minux_guard_prompt(struct weston_seat *seat)
{
	struct weston_pointer *pointer = weston_seat_get_pointer(seat);
	struct weston_keyboard *keyboard = weston_seat_get_keyboard(seat);

	if (!prompt.view)
		return;
	if (pointer->grab != &prompt.pointer) {
		pointer->grab->interface->cancel(pointer->grab);
		weston_pointer_start_grab(pointer, &prompt.pointer);
	}
	pointer_focus(&prompt.pointer);
	if (keyboard->grab != &prompt.keyboard) {
		keyboard->grab->interface->cancel(keyboard->grab);
		weston_keyboard_start_grab(keyboard, &prompt.keyboard);
	}
	if (keyboard->focus != prompt.surface) {
		if (keyboard->focus) {
			forget_before();
			prompt.before = keyboard->focus;
			prompt.before_destroyed.notify = before_destroyed;
			wl_signal_add(&prompt.before->destroy_signal, &prompt.before_destroyed);
		}
		weston_seat_set_keyboard_focus(seat, prompt.surface);
	}
}

static void
guard_all(void)
{
	struct weston_seat *seat;

	wl_list_for_each(seat, &prompt.compositor->seat_list, link)
		minux_guard_prompt(seat);
}

static void
give_input_back(void)
{
	struct weston_seat *seat;

	wl_list_for_each(seat, &prompt.compositor->seat_list, link) {
		struct weston_pointer *pointer = weston_seat_get_pointer(seat);
		struct weston_keyboard *keyboard = weston_seat_get_keyboard(seat);

		if (keyboard->grab == &prompt.keyboard)
			weston_keyboard_end_grab(keyboard);
		/* A window that opened since the last key keeps it. */
		if (!keyboard->focus || keyboard->focus == prompt.surface)
			weston_seat_set_keyboard_focus(seat, prompt.before);
		if (pointer->grab == &prompt.pointer)
			weston_pointer_end_grab(pointer);
	}
	forget_before();
}

/* The surface. */

static void
surface_destroyed(struct wl_listener *listener, void *data)
{
	struct weston_view *view = prompt.view;

	wl_list_remove(&prompt.surface_destroyed.link);
	prompt.view = NULL;
	if (view) {
		/* First, or the pointer would find it again. */
		weston_view_destroy(view);
		give_input_back();
	}
	prompt.surface = NULL;
}

static void
surface_committed(struct weston_surface *surface, struct weston_coord_surface origin)
{
	struct weston_output *output = screen();

	if (prompt.view || !output || !weston_surface_has_content(surface))
		return;
	prompt.view = weston_view_create(surface);
	if (!prompt.view)
		return;
	weston_surface_map(surface);
	weston_view_set_position(prompt.view, output->pos);
	weston_view_move_to_layer(prompt.view, &prompt.layer.view_list);
	guard_all();
}

/* Requests. */

static void
destroy(struct wl_client *client, struct wl_resource *resource)
{
	wl_resource_destroy(resource);
}

static void
still(struct wl_client *client, struct wl_resource *resource, struct wl_resource *buffer_resource)
{
	struct weston_buffer *buffer =
		weston_buffer_from_resource(prompt.compositor, buffer_resource);
	int width, height;
	uint32_t *frame;
	bool done;

	if (!buffer) {
		wl_client_post_no_memory(client);
		return;
	}
	if (buffer->type != WESTON_BUFFER_SHM || !minux_frame_size(screen(), &width, &height) ||
	    buffer->width != width || buffer->height != height || buffer->stride < width * 4 || buffer->stride % 4 != 0) {
		wl_resource_post_error(resource, MINUX_PROMPT_V1_ERROR_BUFFER,
				       "the picture doesn't fit");
		return;
	}
	frame = minux_copy_frame(screen());
	if (!frame) {
		wl_client_post_no_memory(client);
		return;
	}
	wl_shm_buffer_begin_access(buffer->shm_buffer);
	done = minux_blur(frame, width, wl_shm_buffer_get_data(buffer->shm_buffer),
			  buffer->stride / 4, width, height);
	wl_shm_buffer_end_access(buffer->shm_buffer);
	free(frame);
	if (done)
		minux_prompt_v1_send_done(resource);
	else
		wl_client_post_no_memory(client);
}

static void
show(struct wl_client *client, struct wl_resource *resource, struct wl_resource *surface_resource)
{
	struct weston_surface *surface = wl_resource_get_user_data(surface_resource);

	if (prompt.surface) {
		wl_resource_post_error(resource, MINUX_PROMPT_V1_ERROR_BUSY,
				       "there is a question already");
		return;
	}
	if (weston_surface_set_role(surface, "minux_prompt_v1", resource,
				    MINUX_PROMPT_V1_ERROR_ROLE) < 0)
		return;
	prompt.surface = surface;
	surface->committed = surface_committed;
	surface->committed_private = NULL;
	weston_surface_set_label_static(surface, "permission prompt");
	prompt.surface_destroyed.notify = surface_destroyed;
	wl_signal_add(&surface->destroy_signal, &prompt.surface_destroyed);
}

static const struct minux_prompt_v1_interface requests = {
	.destroy = destroy,
	.still = still,
	.show = show,
};

static void
send_size(void)
{
	int width, height;

	if (prompt.resource && minux_frame_size(screen(), &width, &height))
		minux_prompt_v1_send_size(prompt.resource, width, height);
}

static void
resized(struct wl_listener *listener, void *data)
{
	send_size();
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
	struct wl_resource *resource =
		wl_resource_create(client, &minux_prompt_v1_interface, version, id);

	if (!resource) {
		wl_client_post_no_memory(client);
		return;
	}
	wl_resource_set_implementation(resource, &requests, NULL, resource_destroyed);
	prompt.resource = resource;
	send_size();
}

/* Others can't use it either, even if they guess its number. */
static bool
filter(const struct wl_client *client, const struct wl_global *global, void *data)
{
	if (wl_global_get_interface(global) != &minux_prompt_v1_interface)
		return true;
	return minux_may_prompt(wl_client_get_fd((struct wl_client *)client));
}

int
minux_allow_prompt(struct weston_compositor *compositor)
{
	prompt.compositor = compositor;
	prompt.pointer.interface = &pointer_interface;
	prompt.keyboard.interface = &keyboard_interface;
	weston_layer_init(&prompt.layer, compositor);
	/* Above what the shell puts there while it locks the screen. */
	weston_layer_set_position(&prompt.layer, WESTON_LAYER_POSITION_LOCK + 1);
	prompt.resized.notify = resized;
	wl_signal_add(&compositor->output_resized_signal, &prompt.resized);
	wl_display_set_global_filter(compositor->wl_display, filter, NULL);
	if (!wl_global_create(compositor->wl_display, &minux_prompt_v1_interface, 1, NULL, bind))
		return -1;
	return 0;
}
