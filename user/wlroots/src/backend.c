/* What wlroots needs of a computer, for Minux: one output, which is the screen, and one
 * keyboard and one mouse. If there is a graphics card, wlroots draws with OpenGL, and the screen
 * shows the card's own pictures. Otherwise it uses Pixman, and this copies its frames. The other half of this is in lib.rs. */

#include <assert.h>
#include <drm_fourcc.h>
#include <fcntl.h>
#include <pixman.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client-core.h>
#include <wayland-server-core.h>
#include <wlr/backend.h>
#include <wlr/backend/interface.h>
#include <wlr/backend/multi.h>
#include <wlr/backend/wayland.h>
#include <wlr/interfaces/wlr_keyboard.h>
#include <wlr/interfaces/wlr_output.h>
#include <wlr/interfaces/wlr_pointer.h>
#include <wlr/render/drm_format_set.h>
#include <wlr/types/wlr_buffer.h>
#include <wlr/util/addon.h>
#include <wlr/util/log.h>

/* In mHz. */
#define REFRESH 60000
/* How often to look for news about the screen, in milliseconds. */
#define LOOK_EVERY 100

/* What the input driver says, as in user/rt/src/compositor.rs. */
enum { KEY, MOTION, BUTTON, POSITION, WHEEL };
#define POSITION_END 65536.0
/* How far one click of the wheel scrolls, as with libinput. */
#define WHEEL_STEP 15

int minux_open_input(void);
int minux_screen_width(void);
int minux_screen_height(void);
/* Copies a part of a frame to the picture for the screen. `row` counts pixels. */
void minux_screen_copy(const uint32_t *pixels, int row, int left, int top, int right,
		       int bottom);
/* Shows what changed in that picture, and returns whether that worked. */
bool minux_screen_show(const pixman_box32_t *boxes, int count);
/* Finds out whether the screen needs a new picture, or even one of another size. */
enum { NOTHING, LOST, RESIZED };
int minux_screen_look(int size[2]);
bool minux_screen_replace(int width, int height);
/* Hands a picture on the card to the driver of the screen. Returns its number there, or 0. */
uint32_t minux_screen_take(int file);
bool minux_screen_show_picture(uint32_t number, int width, int height);
void minux_screen_forget(uint32_t number);

#define CARD "/dev/dri/renderD128"

struct backend {
	struct wlr_backend base;
	struct wl_event_loop *loop;
	struct wl_listener loop_destroy;
	/* The graphics card, or -1. */
	int card;
	/* Whether the last frame came from there. */
	bool on_card;

	struct wlr_output output;
	struct wlr_output_mode mode;
	/* What the picture for the screen has. The output's own size only changes after a
	 * frame of the new one. */
	int width, height;
	bool is_new;
	struct wl_event_source *timer, *look_timer;
	/* What the screen doesn't show yet. */
	pixman_region32_t changed;

	struct wlr_keyboard keyboard;
	struct wlr_pointer pointer;
	int input;
	struct wl_event_source *input_source;
};

static struct backend *
of_output(struct wlr_output *output)
{
	struct backend *backend = wl_container_of(output, backend, output);

	return backend;
}

/* The size that the output has after this change. */
static void
wanted_size(struct backend *backend, const struct wlr_output_state *state, int *width,
	    int *height)
{
	*width = backend->output.width;
	*height = backend->output.height;
	if (!(state->committed & WLR_OUTPUT_STATE_MODE))
		return;
	if (state->mode_type == WLR_OUTPUT_STATE_MODE_FIXED) {
		*width = state->mode->width;
		*height = state->mode->height;
	} else {
		*width = state->custom_mode.width;
		*height = state->custom_mode.height;
	}
}

static bool
output_test(struct wlr_output *output, const struct wlr_output_state *state)
{
	struct backend *backend = of_output(output);
	const uint32_t known = WLR_OUTPUT_STATE_BACKEND_OPTIONAL | WLR_OUTPUT_STATE_BUFFER |
			       WLR_OUTPUT_STATE_ENABLED | WLR_OUTPUT_STATE_MODE;
	int width, height;

	if (state->committed & ~known)
		return false;
	wanted_size(backend, state, &width, &height);
	/* Any size that a picture can have, but only if the window has it. */
	if ((width != backend->mode.width || height != backend->mode.height) &&
	    (width != output->width || height != output->height))
		return false;
	/* It can't scale a picture, or show a part of it. */
	if ((state->committed & WLR_OUTPUT_STATE_BUFFER) &&
	    (state->buffer->width != width || state->buffer->height != height ||
	     state->buffer_src_box.x != 0 || state->buffer_src_box.y != 0 ||
	     state->buffer_dst_box.x != 0 || state->buffer_dst_box.y != 0))
		return false;
	return true;
}

/* The last frame, which has all of the screen. */
static struct wlr_buffer *last_frame;

struct wlr_buffer *
minux_last_frame(void)
{
	return last_frame;
}

static void
show_as_last(struct wlr_buffer *buffer)
{
	wlr_buffer_unlock(last_frame);
	last_frame = wlr_buffer_lock(buffer);
}

/* What the driver of the screen calls a frame that is on the card. It stays with the frame. */
struct number {
	struct wlr_addon addon;
	uint32_t number;
};

static void
number_destroy(struct wlr_addon *addon)
{
	struct number *number = wl_container_of(addon, number, addon);

	minux_screen_forget(number->number);
	wlr_addon_finish(&number->addon);
	free(number);
}

static const struct wlr_addon_interface number_impl = {
	.name = "minux_number",
	.destroy = number_destroy,
};

static uint32_t
number_of(struct backend *backend, struct wlr_buffer *buffer, int file)
{
	struct wlr_addon *addon = wlr_addon_find(&buffer->addons, backend, &number_impl);
	struct number *number;

	if (addon) {
		number = wl_container_of(addon, number, addon);
		return number->number;
	}
	number = calloc(1, sizeof *number);
	if (!number)
		return 0;
	number->number = minux_screen_take(file);
	if (!number->number) {
		free(number);
		return 0;
	}
	wlr_addon_init(&number->addon, &buffer->addons, backend, &number_impl);
	return number->number;
}

/* The card does everything in order, so it's done with the frame before it shows it. */
static bool
draw_on_card(struct backend *backend, struct wlr_buffer *buffer, int file)
{
	uint32_t number = number_of(backend, buffer, file);

	if (!number) {
		wlr_log(WLR_ERROR, "The screen can't show the card's frame");
		return false;
	}
	backend->width = buffer->width;
	backend->height = buffer->height;
	backend->on_card = true;
	/* Otherwise `look` asks for another frame. */
	backend->is_new = !minux_screen_show_picture(number, buffer->width, buffer->height);
	pixman_region32_clear(&backend->changed);
	show_as_last(buffer);
	return true;
}

static bool
draw(struct backend *backend, const struct wlr_output_state *state)
{
	struct wlr_dmabuf_attributes on_card;
	int width = state->buffer->width, height = state->buffer->height, count;
	pixman_region32_t *changed = &backend->changed;
	const pixman_box32_t *boxes;
	uint32_t format;
	size_t stride;
	void *pixels;

	if (wlr_buffer_get_dmabuf(state->buffer, &on_card))
		return draw_on_card(backend, state->buffer, on_card.fd[0]);
	if (width != backend->width || height != backend->height) {
		if (!minux_screen_replace(width, height))
			return false;
		backend->width = width;
		backend->height = height;
		backend->is_new = true;
	}
	/* The new picture is black, and only this has the whole frame. */
	if (backend->is_new || !(state->committed & WLR_OUTPUT_STATE_DAMAGE))
		pixman_region32_union_rect(changed, changed, 0, 0, width, height);
	else
		pixman_region32_union(changed, changed, &state->damage);
	pixman_region32_intersect_rect(changed, changed, 0, 0, width, height);
	boxes = pixman_region32_rectangles(changed, &count);
	if (count == 0)
		return true;

	if (!wlr_buffer_begin_data_ptr_access(state->buffer, WLR_BUFFER_DATA_PTR_ACCESS_READ,
					      &pixels, &format, &stride)) {
		wlr_log(WLR_ERROR, "Can't read the frame");
		return false;
	}
	/* They have the same colors in the same places. */
	if (format == DRM_FORMAT_XRGB8888 || format == DRM_FORMAT_ARGB8888) {
		for (int i = 0; i < count; i++)
			minux_screen_copy(pixels, stride / 4, boxes[i].x1, boxes[i].y1,
					  boxes[i].x2, boxes[i].y2);
		/* Otherwise `look` asks for another frame. */
		if (minux_screen_show(boxes, count))
			pixman_region32_clear(changed);
		backend->is_new = false;
	}
	wlr_buffer_end_data_ptr_access(state->buffer);
	show_as_last(state->buffer);
	return true;
}

static bool
output_commit(struct wlr_output *output, const struct wlr_output_state *state)
{
	struct backend *backend = of_output(output);
	bool enabled = state->committed & WLR_OUTPUT_STATE_ENABLED ? state->enabled
								   : output->enabled;

	if (!output_test(output, state))
		return false;
	if ((state->committed & WLR_OUTPUT_STATE_BUFFER) && !draw(backend, state))
		return false;
	if (enabled) {
		struct wlr_output_event_present present = {
			.commit_seq = output->commit_seq + 1,
			.presented = true,
		};

		clock_gettime(CLOCK_MONOTONIC, &present.when);
		wlr_output_send_present(output, &present);
		wl_event_source_timer_update(backend->timer, 1000000 / REFRESH);
	}
	return true;
}

static const struct wlr_drm_format_set *
output_formats(struct wlr_output *output, uint32_t caps)
{
	static struct wlr_drm_format_set formats, on_card;

	if (formats.len == 0) {
		wlr_drm_format_set_add(&formats, DRM_FORMAT_XRGB8888, DRM_FORMAT_MOD_LINEAR);
		/* The card places the pixels as it likes. */
		wlr_drm_format_set_add(&on_card, DRM_FORMAT_XRGB8888, DRM_FORMAT_MOD_INVALID);
	}
	return caps & WLR_BUFFER_CAP_DMABUF ? &on_card : &formats;
}

static void
output_destroy(struct wlr_output *output)
{
	struct backend *backend = of_output(output);

	wlr_buffer_unlock(last_frame);
	last_frame = NULL;
	wlr_output_finish(output);
	wl_event_source_remove(backend->timer);
	wl_event_source_remove(backend->look_timer);
	pixman_region32_fini(&backend->changed);
}

static const struct wlr_output_impl output_impl = {
	.destroy = output_destroy,
	.test = output_test,
	.commit = output_commit,
	.get_primary_formats = output_formats,
};

static int
send_frame(void *data)
{
	struct backend *backend = data;

	wlr_output_send_frame(&backend->output);
	return 0;
}

/* Runs all the time, because the driver can restart and the screen can change while nothing
 * else happens. */
static int
look(void *data)
{
	struct backend *backend = data;
	struct wlr_output *output = &backend->output;
	int size[2];

	switch (minux_screen_look(size)) {
	case LOST:
		/* The driver restarted, and the card forgot all windows. Init starts the
		 * compositor again. */
		if (backend->on_card) {
			wlr_log(WLR_ERROR, "The graphics card started over");
			exit(1);
		}
		if (minux_screen_replace(backend->width, backend->height))
			backend->is_new = true;
		break;
	case RESIZED: {
		struct wlr_output_state state;

		/* The compositor draws a frame of that size when it likes. */
		backend->mode.width = size[0];
		backend->mode.height = size[1];
		wlr_output_state_init(&state);
		wlr_output_state_set_custom_mode(&state, size[0], size[1], REFRESH);
		wlr_output_send_request_state(output, &state);
		wlr_output_state_finish(&state);
		break;
	}
	}
	if (backend->is_new || pixman_region32_not_empty(&backend->changed))
		wlr_output_update_needs_frame(output);
	wl_event_source_timer_update(backend->look_timer, LOOK_EVERY);
	return 0;
}

static bool
add_output(struct backend *backend)
{
	struct wlr_output *output = &backend->output;
	struct wlr_output_state state;

	backend->timer = wl_event_loop_add_timer(backend->loop, send_frame, backend);
	backend->look_timer = wl_event_loop_add_timer(backend->loop, look, backend);
	if (!backend->timer || !backend->look_timer)
		return false;
	backend->width = minux_screen_width();
	backend->height = minux_screen_height();
	backend->is_new = true;
	backend->mode = (struct wlr_output_mode){
		.width = backend->width,
		.height = backend->height,
		.refresh = REFRESH,
		.preferred = true,
	};
	wlr_output_state_init(&state);
	wlr_output_state_set_mode(&state, &backend->mode);
	wlr_output_init(output, &backend->base, &output_impl, backend->loop, &state);
	wlr_output_state_finish(&state);
	wl_list_insert(&output->modes, &backend->mode.link);
	wlr_output_set_name(output, "screen");
	wlr_output_set_description(output, "The screen");

	pixman_region32_init(&backend->changed);
	wl_event_source_timer_update(backend->look_timer, LOOK_EVERY);
	return true;
}

static uint32_t
now(void)
{
	struct timespec time;

	clock_gettime(CLOCK_MONOTONIC, &time);
	return time.tv_sec * 1000 + time.tv_nsec / 1000000;
}

/* A compositor can set this, and hears of each key, click and motion before anything else. */
void (*minux_before_input)(void);

static void
handle_input(struct backend *backend, const uint64_t event[4])
{
	struct wlr_pointer *pointer = &backend->pointer;
	bool is_down = event[2] != 0;

	if (minux_before_input)
		minux_before_input();
	switch (event[0]) {
	case KEY: {
		struct wlr_keyboard_key_event key = {
			.time_msec = now(),
			.keycode = event[1],
			.update_state = true,
			.state = is_down ? WL_KEYBOARD_KEY_STATE_PRESSED
					 : WL_KEYBOARD_KEY_STATE_RELEASED,
		};

		wlr_keyboard_notify_key(&backend->keyboard, &key);
		return;
	}
	case BUTTON: {
		struct wlr_pointer_button_event button = {
			.pointer = pointer,
			.time_msec = now(),
			.button = event[1],
			.state = is_down ? WL_POINTER_BUTTON_STATE_PRESSED
					 : WL_POINTER_BUTTON_STATE_RELEASED,
		};

		wlr_pointer_notify_button(pointer, &button);
		break;
	}
	case WHEEL: {
		int32_t clicks = (int32_t)event[1];
		struct wlr_pointer_axis_event axis = {
			.pointer = pointer,
			.time_msec = now(),
			.source = WL_POINTER_AXIS_SOURCE_WHEEL,
			.orientation = WL_POINTER_AXIS_VERTICAL_SCROLL,
			.relative_direction = WL_POINTER_AXIS_RELATIVE_DIRECTION_IDENTICAL,
			.delta = clicks * WHEEL_STEP,
			.delta_discrete = clicks * WLR_POINTER_AXIS_DISCRETE_STEP,
		};

		wl_signal_emit_mutable(&pointer->events.axis, &axis);
		break;
	}
	case MOTION: {
		double x = (int64_t)event[1], y = (int64_t)event[2];
		struct wlr_pointer_motion_event motion = {
			.pointer = pointer,
			.time_msec = now(),
			.delta_x = x,
			.delta_y = y,
			.unaccel_dx = x,
			.unaccel_dy = y,
		};

		wl_signal_emit_mutable(&pointer->events.motion, &motion);
		break;
	}
	case POSITION: {
		struct wlr_pointer_motion_absolute_event motion = {
			.pointer = pointer,
			.time_msec = now(),
			.x = event[1] < POSITION_END ? event[1] / POSITION_END : 1,
			.y = event[2] < POSITION_END ? event[2] / POSITION_END : 1,
		};

		wl_signal_emit_mutable(&pointer->events.motion_absolute, &motion);
		break;
	}
	default:
		return;
	}
	wl_signal_emit_mutable(&pointer->events.frame, pointer);
}

static int
read_input(int file, uint32_t mask, void *data)
{
	uint64_t events[16][4];
	ssize_t length = read(file, events, sizeof events);

	/* The driver's calls each put a whole event there. */
	for (ssize_t i = 0; i < length / (ssize_t)sizeof events[0]; i++)
		handle_input(data, events[i]);
	return 1;
}

static const struct wlr_keyboard_impl keyboard_impl = { .name = "keyboard" };
static const struct wlr_pointer_impl pointer_impl = { .name = "mouse" };

static bool
add_input(struct backend *backend)
{
	backend->input = minux_open_input();
	if (backend->input < 0)
		return false;
	backend->input_source = wl_event_loop_add_fd(backend->loop, backend->input,
						     WL_EVENT_READABLE, read_input, backend);
	if (!backend->input_source) {
		close(backend->input);
		return false;
	}
	wlr_keyboard_init(&backend->keyboard, &keyboard_impl, keyboard_impl.name);
	wlr_pointer_init(&backend->pointer, &pointer_impl, pointer_impl.name);
	return true;
}

static bool
backend_start(struct wlr_backend *base)
{
	struct backend *backend = wl_container_of(base, backend, base);

	wl_signal_emit_mutable(&base->events.new_output, &backend->output);
	wl_signal_emit_mutable(&base->events.new_input, &backend->keyboard.base);
	wl_signal_emit_mutable(&base->events.new_input, &backend->pointer.base);
	return true;
}

static void
backend_destroy(struct wlr_backend *base)
{
	struct backend *backend = wl_container_of(base, backend, base);

	wl_list_remove(&backend->loop_destroy.link);
	wlr_backend_finish(base);
	wl_event_source_remove(backend->input_source);
	close(backend->input);
	wlr_keyboard_finish(&backend->keyboard);
	wlr_pointer_finish(&backend->pointer);
	wlr_output_destroy(&backend->output);
	if (backend->card >= 0)
		close(backend->card);
	free(backend);
}

static int
backend_card(struct wlr_backend *base)
{
	struct backend *backend = wl_container_of(base, backend, base);

	return backend->card;
}

static const struct wlr_backend_impl backend_impl = {
	.start = backend_start,
	.destroy = backend_destroy,
	.get_drm_fd = backend_card,
};

static void
handle_loop_destroy(struct wl_listener *listener, void *data)
{
	struct backend *backend = wl_container_of(listener, backend, loop_destroy);

	backend_destroy(&backend->base);
}

static struct wlr_backend *
create_backend(struct wl_event_loop *loop)
{
	struct backend *backend = calloc(1, sizeof *backend);

	if (!backend)
		return NULL;
	backend->loop = loop;
	if (!add_input(backend)) {
		wlr_log(WLR_ERROR, "Can't use the keyboard and the mouse");
		free(backend);
		return NULL;
	}
	wlr_backend_init(&backend->base, &backend_impl);
	backend->base.buffer_caps = WLR_BUFFER_CAP_DATA_PTR | WLR_BUFFER_CAP_SHM;
	/* It's only there for programs that may use a card, and if there is one. */
	backend->card = open(CARD, O_RDWR | O_CLOEXEC);
	if (backend->card >= 0)
		backend->base.buffer_caps |= WLR_BUFFER_CAP_DMABUF;
	/* This only fails without memory, and then the program ends. */
	if (!add_output(backend))
		return NULL;
	backend->loop_destroy.notify = handle_loop_destroy;
	wl_event_loop_add_destroy_listener(loop, &backend->loop_destroy);
	return &backend->base;
}

/* Takes the place of the one in wlroots, which looks for a graphics card. Compositors expect
 * one that they can add others to. */
struct wlr_backend *
wlr_backend_autocreate(struct wl_event_loop *loop, struct wlr_session **session)
{
	struct wlr_backend *all = wlr_multi_backend_create(loop), *backend;

	if (session)
		*session = NULL;
	if (!all)
		return NULL;
	backend = create_backend(loop);
	if (!backend || !wlr_multi_backend_add(all, backend)) {
		wlr_backend_destroy(all);
		return NULL;
	}
	return all;
}

/* For wlroots in a window of another compositor. The function that would call these is
 * the one above. */
struct wlr_backend *
wlr_wl_backend_create(struct wl_event_loop *loop, struct wl_display *display)
{
	return NULL;
}

struct wlr_output *
wlr_wl_output_create(struct wlr_backend *backend)
{
	return NULL;
}

/* There is no other compositor around this one either. */
bool
wlr_output_is_wl(struct wlr_output *output)
{
	return false;
}

void
wlr_wl_output_set_title(struct wlr_output *output, const char *title)
{
}

void
wlr_wl_output_set_app_id(struct wlr_output *output, const char *app_id)
{
}
