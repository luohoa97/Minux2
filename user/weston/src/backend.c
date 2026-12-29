/* Weston's backend for Minux: one output, which is the screen, and one seat with
 * the keyboard and the mouse.
 *
 * Weston's frontend only knows its own backends by name. This one takes the place of
 * the headless backend, because that has the same settings, and it started out as a
 * copy of that. The other half of this is in main.rs. */

#include "config.h"

#include <assert.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <libweston/backend-headless.h>
#include <libweston/libweston.h>
#include <libweston/windowed-output-api.h>

#include "backend.h"
#include "libweston-internal.h"
#include "pixel-formats.h"
#include "pixman-renderer.h"
#include "presentation-time-server-protocol.h"
#include "shared/helpers.h"
#include "shared/timespec-util.h"
#include "shared/weston-drm-fourcc.h"
#include "shared/xalloc.h"

#include "card.h"
#include "frame.h"

/* In mHz. */
#define REFRESH 60000
/* How often to look for news about the screen, in milliseconds. */
#define LOOK_EVERY 100
#define CURSOR_WIDTH 12
#define CURSOR_HEIGHT 19

/* What the input driver says, as in user/rt/src/compositor.rs. */
enum { KEY, MOTION, BUTTON, POSITION, WHEEL };
#define POSITION_END 65536
/* How far one click of the wheel scrolls. Weston does the same on Linux. */
#define WHEEL_STEP 10

int minux_open_input(void);
/* Copies a part of a frame to the picture for the screen. If there is a cursor in that part,
 * it goes on top. */
void minux_copy(const uint32_t *pixels, int width, int x1, int y1, int x2, int y2,
		bool has_cursor, int cursor_x, int cursor_y);
/* Shows what changed in that picture, and returns whether that worked. */
bool minux_show(const pixman_box32_t *boxes, int count);
/* Finds out whether the screen needs a new picture, or even one of another size. */
enum { NOTHING, LOST, RESIZED };
int minux_look(int size[2]);
bool minux_replace(int width, int height);
/* The colors of the cursor, as `card_repaint` wants them. */
void minux_cursor(uint32_t pixels[CURSOR_WIDTH * CURSOR_HEIGHT]);

struct backend {
	struct weston_backend base;
	struct weston_compositor *compositor;
	struct weston_seat seat;
	/* Whether the graphics card draws. */
	bool on_card;
	uint32_t cursor[CURSOR_WIDTH * CURSOR_HEIGHT];
	int input;
	struct wl_event_source *input_source;
};

struct head {
	struct weston_head base;
};

struct cursor {
	bool is_there;
	int x, y;
};

struct output {
	struct weston_output base;
	struct backend *backend;
	/* The second one is what Weston last asked for, and it keeps a pointer to that. */
	struct weston_mode mode, native;
	struct wl_event_source *timer, *look_timer;
	/* Only used if the card draws. */
	struct card_output card;
	weston_renderbuffer_t renderbuffer;
	/* Weston draws here, and never sees the cursor from below. */
	uint32_t *pixels;
	/* What the screen doesn't show yet. */
	pixman_region32_t changed;
	struct cursor cursor;
};

static void
backend_destroy(struct weston_backend *base);
static void
output_destroy(struct weston_output *base);

static struct head *
to_head(struct weston_head *base)
{
	if (base->backend->destroy != backend_destroy)
		return NULL;
	return container_of(base, struct head, base);
}

static struct output *
to_output(struct weston_output *base)
{
	if (base->destroy != output_destroy)
		return NULL;
	return container_of(base, struct output, base);
}

bool
minux_frame_size(struct weston_output *base, int *width, int *height)
{
	struct output *output = base ? to_output(base) : NULL;

	if (!output || (!output->backend->on_card && !output->pixels))
		return false;
	*width = output->mode.width;
	*height = output->mode.height;
	return true;
}

uint32_t *
minux_copy_frame(struct weston_output *base)
{
	struct output *output = to_output(base);
	size_t size = (size_t)output->mode.width * output->mode.height * 4;
	uint32_t *copy;

	if (output->backend->on_card)
		return card_read(&output->card, output->mode.width, output->mode.height);
	copy = malloc(size);
	if (copy)
		memcpy(copy, output->pixels, size);
	return copy;
}

static int
start_repaint_loop(struct weston_output *base)
{
	struct timespec now;

	weston_compositor_read_presentation_clock(base->compositor, &now);
	weston_output_finish_frame(base, &now, WP_PRESENTATION_FEEDBACK_INVALID);
	return 0;
}

static int
finish_frame(void *data)
{
	struct output *output = data;

	weston_output_finish_frame_from_timer(&output->base);
	return 1;
}

static void
add_cursor_change(struct output *output)
{
	if (output->cursor.is_there)
		pixman_region32_union_rect(&output->changed, &output->changed,
					   output->cursor.x, output->cursor.y,
					   CURSOR_WIDTH, CURSOR_HEIGHT);
}

/* Programs can bring their own cursor, which Weston draws. Without one there still has
 * to be something. */
static struct cursor
find_cursor(struct output *output)
{
	struct weston_pointer *pointer =
		weston_seat_get_pointer(&output->backend->seat);
	struct cursor cursor = { 0 };

	if (pointer && !pointer->sprite) {
		cursor.is_there = true;
		cursor.x = (int)pointer->pos.c.x;
		cursor.y = (int)pointer->pos.c.y;
	}
	return cursor;
}

/* Weston only draws where there is a window or a background. Without one, the old picture
 * would stay there, with a trail behind everything that moves. */
static void
clear(struct output *output, pixman_region32_t *region)
{
	pixman_region32_t visible;
	pixman_box32_t *boxes;
	int count;

	pixman_region32_init(&visible);
	pixman_region32_intersect_rect(&visible, region, 0, 0, output->mode.width,
				       output->mode.height);
	boxes = pixman_region32_rectangles(&visible, &count);
	for (int i = 0; i < count; i++)
		for (int y = boxes[i].y1; y < boxes[i].y2; y++)
			memset(output->pixels + (size_t)y * output->mode.width + boxes[i].x1,
			       0, (boxes[i].x2 - boxes[i].x1) * sizeof *output->pixels);
	pixman_region32_fini(&visible);
}

static int
repaint_on_card(struct weston_output *base)
{
	struct output *output = to_output(base);
	struct cursor cursor = find_cursor(output);
	const pixman_box32_t place = {
		cursor.x, cursor.y, cursor.x + CURSOR_WIDTH, cursor.y + CURSOR_HEIGHT
	};
	pixman_region32_t damage;

	pixman_region32_init(&damage);
	weston_output_flush_damage_for_primary_plane(base, &damage);
	/* Where the cursor was, there are windows again. */
	if (memcmp(&cursor, &output->cursor, sizeof cursor) != 0) {
		add_cursor_change(output);
		output->cursor = cursor;
	}
	pixman_region32_union(&damage, &damage, &output->changed);
	pixman_region32_intersect_rect(&damage, &damage, 0, 0, output->mode.width,
				       output->mode.height);
	/* Otherwise `look` tries again. */
	if (card_repaint(base, &output->card, &damage,
			 cursor.is_there ? output->backend->cursor : NULL, &place))
		pixman_region32_clear(&output->changed);
	pixman_region32_fini(&damage);
	weston_output_arm_frame_timer(base, output->timer);
	return 0;
}

static int
repaint(struct weston_output *base)
{
	struct output *output = to_output(base);
	struct weston_renderer *renderer = base->compositor->renderer;
	pixman_region32_t damage, *changed = &output->changed;
	struct cursor cursor = find_cursor(output);
	pixman_box32_t *boxes;
	int count;

	pixman_region32_init(&damage);
	weston_output_flush_damage_for_primary_plane(base, &damage);
	clear(output, &damage);
	renderer->repaint_output(base, &damage, output->renderbuffer);
	pixman_region32_union(changed, changed, &damage);
	pixman_region32_fini(&damage);

	if (memcmp(&cursor, &output->cursor, sizeof cursor) != 0) {
		add_cursor_change(output);
		output->cursor = cursor;
		add_cursor_change(output);
	}

	pixman_region32_intersect_rect(changed, changed, 0, 0, output->mode.width,
				       output->mode.height);
	boxes = pixman_region32_rectangles(changed, &count);
	if (count > 0) {
		for (int i = 0; i < count; i++)
			minux_copy(output->pixels, output->mode.width, boxes[i].x1,
				   boxes[i].y1, boxes[i].x2, boxes[i].y2,
				   cursor.is_there, cursor.x, cursor.y);
		/* Otherwise `look` tries again. */
		if (minux_show(boxes, count))
			pixman_region32_clear(changed);
	}

	weston_output_arm_frame_timer(base, output->timer);
	return 0;
}

static bool
make_renderbuffer(struct output *output)
{
	struct weston_output *base = &output->base;
	int width = output->mode.width, height = output->mode.height;

	output->pixels = calloc((size_t)width * height, sizeof *output->pixels);
	if (!output->pixels)
		return false;
	output->renderbuffer = base->compositor->renderer->create_renderbuffer(
		base, pixel_format_get_info(DRM_FORMAT_XRGB8888), output->pixels,
		width * 4, NULL, NULL);
	if (output->renderbuffer)
		return true;
	free(output->pixels);
	output->pixels = NULL;
	return false;
}

static void
free_renderbuffer(struct output *output)
{
	if (output->renderbuffer)
		output->base.compositor->renderer->destroy_renderbuffer(
			output->renderbuffer);
	output->renderbuffer = NULL;
	free(output->pixels);
	output->pixels = NULL;
}

/* Weston calls this for a new size. There is only ever one mode. */
static int
switch_mode(struct weston_output *base, struct weston_mode *mode)
{
	struct output *output = to_output(base);
	int width = output->mode.width, height = output->mode.height;
	const struct weston_size size = { mode->width, mode->height };
	const struct weston_geometry area = { 0, 0, size.width, size.height };

	if (output->backend->on_card) {
		card_free_pictures(base, &output->card);
		output->mode.width = size.width;
		output->mode.height = size.height;
		if (!weston_renderer_resize_output(base, &size, &area) ||
		    !card_make_pictures(base, &output->card, size.width, size.height)) {
			weston_log("The card has no memory for the screen.\n");
			exit(1);
		}
		pixman_region32_union_rect(&output->changed, &output->changed, 0, 0,
					   size.width, size.height);
		return 0;
	}
	if (!minux_replace(size.width, size.height))
		return -1;
	/* The renderer is done with these once it knows the new size. */
	free_renderbuffer(output);
	output->mode.width = size.width;
	output->mode.height = size.height;
	if (!weston_renderer_resize_output(base, &size, NULL) ||
	    !make_renderbuffer(output)) {
		const struct weston_size old = { width, height };

		/* What it just gave back is enough for the old size. */
		output->mode.width = width;
		output->mode.height = height;
		if (!minux_replace(width, height) ||
		    !weston_renderer_resize_output(base, &old, NULL) ||
		    !make_renderbuffer(output)) {
			weston_log("There is no memory for the screen.\n");
			exit(1);
		}
		pixman_region32_union_rect(&output->changed, &output->changed, 0, 0,
					   width, height);
		return -1;
	}
	pixman_region32_union_rect(&output->changed, &output->changed, 0, 0, size.width,
				   size.height);
	return 0;
}

/* Runs all the time, because the driver can restart and the screen can change while nothing
 * else happens. */
static int
look(void *data)
{
	struct output *output = data;
	int size[2];

	switch (minux_look(size)) {
	case LOST:
		/* The driver restarted, and the card forgot all windows. Init starts Weston
		 * again. */
		if (output->backend->on_card) {
			weston_log("The graphics card started over.\n");
			exit(1);
		}
		if (minux_replace(output->mode.width, output->mode.height))
			pixman_region32_union_rect(&output->changed, &output->changed, 0, 0,
						   output->mode.width,
						   output->mode.height);
		break;
	case RESIZED:
		output->native = output->mode;
		output->native.width = size[0];
		output->native.height = size[1];
		weston_output_mode_set_native(&output->base, &output->native,
					      output->base.current_scale);
		break;
	}
	if (pixman_region32_not_empty(&output->changed))
		weston_output_schedule_repaint(&output->base);
	wl_event_source_timer_update(output->look_timer, LOOK_EVERY);
	return 0;
}

static int
output_enable(struct weston_output *base)
{
	struct output *output = to_output(base);
	struct weston_renderer *renderer = base->compositor->renderer;
	int width = output->mode.width, height = output->mode.height;
	const struct pixman_renderer_output_options options = {
		.fb_size = { .width = width, .height = height },
		.format = pixel_format_get_info(DRM_FORMAT_XRGB8888),
	};
	struct wl_event_loop *loop =
		wl_display_get_event_loop(base->compositor->wl_display);

	output->timer = wl_event_loop_add_timer(loop, finish_frame, output);
	if (!output->timer)
		return -1;
	output->look_timer = wl_event_loop_add_timer(loop, look, output);
	if (!output->look_timer)
		goto err_timer;
	if (output->backend->on_card) {
		if (!card_enable(base, &output->card, width, height))
			goto err_look_timer;
	} else {
		if (renderer->pixman->output_create(base, &options) < 0)
			goto err_look_timer;
		if (!make_renderbuffer(output))
			goto err_output;
	}
	pixman_region32_init_rect(&output->changed, 0, 0, width, height);
	wl_event_source_timer_update(output->look_timer, LOOK_EVERY);
	return 0;

err_output:
	renderer->pixman->output_destroy(base);
err_look_timer:
	wl_event_source_remove(output->look_timer);
err_timer:
	wl_event_source_remove(output->timer);
	return -1;
}

static int
output_disable(struct weston_output *base)
{
	struct output *output = to_output(base);
	struct weston_renderer *renderer = base->compositor->renderer;

	if (!base->enabled)
		return 0;
	wl_event_source_remove(output->look_timer);
	wl_event_source_remove(output->timer);
	if (output->backend->on_card) {
		card_disable(base, &output->card);
	} else {
		free_renderbuffer(output);
		renderer->pixman->output_destroy(base);
	}
	pixman_region32_fini(&output->changed);
	return 0;
}

static void
output_destroy(struct weston_output *base)
{
	struct output *output = to_output(base);

	output_disable(base);
	weston_output_release(base);
	free(output);
}

static int
output_set_size(struct weston_output *base, int width, int height)
{
	struct output *output = to_output(base);
	struct weston_head *head;

	if (!output)
		return -1;
	assert(!base->current_mode);
	assert(base->current_scale);

	wl_list_for_each(head, &base->head_list, output_link) {
		weston_head_set_monitor_strings(head, "Minux", "screen", NULL);
		weston_head_set_physical_size(head, width, height);
	}

	output->mode.flags = WL_OUTPUT_MODE_CURRENT | WL_OUTPUT_MODE_PREFERRED;
	output->mode.width = width * base->current_scale;
	output->mode.height = height * base->current_scale;
	output->mode.refresh = REFRESH;
	wl_list_insert(&base->mode_list, &output->mode.link);
	base->current_mode = &output->mode;

	base->start_repaint_loop = start_repaint_loop;
	base->repaint = output->backend->on_card ? repaint_on_card : repaint;
	base->switch_mode = switch_mode;
	return 0;
}

static struct weston_output *
create_output(struct weston_backend *base, const char *name)
{
	struct backend *backend = container_of(base, struct backend, base);
	struct output *output = zalloc(sizeof *output);

	if (!output)
		return NULL;
	weston_output_init(&output->base, backend->compositor, name);
	output->base.destroy = output_destroy;
	output->base.disable = output_disable;
	output->base.enable = output_enable;
	output->backend = backend;
	weston_compositor_add_pending_output(&output->base, backend->compositor);
	return &output->base;
}

static int
create_head(struct weston_backend *base, const char *name)
{
	struct backend *backend = container_of(base, struct backend, base);
	struct head *head = zalloc(sizeof *head);

	if (!head)
		return -1;
	weston_head_init(&head->base, name);
	head->base.backend = base;
	weston_head_set_connection_status(&head->base, true);
	weston_head_set_supported_eotf_mask(&head->base, WESTON_EOTF_MODE_SDR);
	weston_head_set_supported_colorimetry_mask(&head->base,
						   WESTON_COLORIMETRY_MODE_DEFAULT);
	weston_compositor_add_head(backend->compositor, &head->base);
	return 0;
}

static void
move_pointer(struct backend *backend, struct timespec *now, const uint64_t event[4])
{
	struct weston_seat *seat = &backend->seat;
	struct weston_compositor *compositor = backend->compositor;
	struct weston_pointer_motion_event motion;
	struct weston_output *output;

	if (event[0] == MOTION) {
		struct weston_coord by =
			weston_coord((int64_t)event[1], (int64_t)event[2]);

		weston_pointer_motion_event_init(&motion, now, seat,
						 WESTON_POINTER_MOTION_REL, NULL,
						 &by, NULL);
	} else {
		struct weston_coord_global to;

		if (wl_list_empty(&compositor->output_list))
			return;
		output = container_of(compositor->output_list.next,
				      struct weston_output, link);
		to = weston_coord_global_from_output_point(
			(double)MIN(event[1], POSITION_END) / POSITION_END *
				output->width,
			(double)MIN(event[2], POSITION_END) / POSITION_END *
				output->height,
			output);
		weston_pointer_motion_event_init(&motion, now, seat,
						 WESTON_POINTER_MOTION_ABS, &to,
						 NULL, NULL);
	}
	notify_motion(&motion);
	notify_pointer_frame(seat);
	/* Nothing else may have changed, but the cursor did. */
	weston_compositor_schedule_repaint(compositor);
}

static void
handle(struct backend *backend, const uint64_t event[4])
{
	struct weston_seat *seat = &backend->seat;
	struct timespec now;

	weston_compositor_get_time(&now);
	minux_guard_prompt(seat);
	switch (event[0]) {
	case KEY: {
		struct weston_key_event key;

		weston_key_event_init(&key, &now, seat, event[1],
				      event[2] ? WL_KEYBOARD_KEY_STATE_PRESSED
					       : WL_KEYBOARD_KEY_STATE_RELEASED,
				      STATE_UPDATE_AUTOMATIC);
		notify_key(&key);
		break;
	}
	case BUTTON: {
		struct weston_pointer_button_event button;

		weston_pointer_button_event_init(
			&button, &now, seat, event[1],
			event[2] ? WL_POINTER_BUTTON_STATE_PRESSED
				 : WL_POINTER_BUTTON_STATE_RELEASED);
		notify_button(&button);
		notify_pointer_frame(seat);
		break;
	}
	case WHEEL: {
		struct weston_pointer_axis_event axis;
		int32_t clicks = (int32_t)event[1];

		weston_pointer_axis_event_init(&axis, &now, seat,
					       WL_POINTER_AXIS_VERTICAL_SCROLL,
					       clicks * WHEEL_STEP, true, clicks);
		notify_axis_source(seat, WL_POINTER_AXIS_SOURCE_WHEEL);
		notify_axis(&axis);
		notify_pointer_frame(seat);
		break;
	}
	case MOTION:
	case POSITION:
		move_pointer(backend, &now, event);
		break;
	}
}

static int
read_input(int fd, uint32_t mask, void *data)
{
	struct backend *backend = data;
	uint64_t events[16][4];
	ssize_t length = read(fd, events, sizeof events);

	/* The driver's calls each put a whole event there. */
	for (ssize_t i = 0; i < length / (ssize_t)sizeof events[0]; i++)
		handle(backend, events[i]);
	return 1;
}

static bool
add_seat(struct backend *backend)
{
	struct wl_event_loop *loop =
		wl_display_get_event_loop(backend->compositor->wl_display);

	weston_seat_init(&backend->seat, backend->compositor, "default");
	if (weston_seat_init_pointer(&backend->seat) < 0 ||
	    weston_seat_init_keyboard(&backend->seat, NULL) < 0)
		goto err_seat;
	backend->input = minux_open_input();
	if (backend->input < 0)
		goto err_seat;
	backend->input_source = wl_event_loop_add_fd(
		loop, backend->input, WL_EVENT_READABLE, read_input, backend);
	if (!backend->input_source)
		goto err_input;
	return true;

err_input:
	close(backend->input);
err_seat:
	weston_seat_release(&backend->seat);
	return false;
}

static void
backend_destroy(struct weston_backend *base)
{
	struct backend *backend = container_of(base, struct backend, base);
	struct weston_head *head, *next;

	wl_list_remove(&base->link);
	wl_list_for_each_safe(head, next, &backend->compositor->head_list,
			      compositor_link) {
		struct head *mine = to_head(head);

		if (mine) {
			weston_head_release(head);
			free(mine);
		}
	}
	wl_event_source_remove(backend->input_source);
	close(backend->input);
	weston_seat_release(&backend->seat);
	free(backend);
}

static const struct weston_windowed_output_api api = {
	output_set_size,
	create_head,
};

/* Weston finds this through `dlsym`, by its usual name. */
int
minux_backend_init(struct weston_compositor *compositor,
		   struct weston_backend_config *config)
{
	struct backend *backend;

	if (config == NULL ||
	    config->struct_version != WESTON_HEADLESS_BACKEND_CONFIG_VERSION) {
		weston_log("The backend's settings are invalid.\n");
		return -1;
	}
	backend = zalloc(sizeof *backend);
	if (!backend)
		return -1;
	backend->compositor = compositor;
	backend->base.supported_presentation_clocks = WESTON_PRESENTATION_CLOCKS_SOFTWARE;
	backend->base.destroy = backend_destroy;
	backend->base.create_output = create_output;
	wl_list_insert(&compositor->backend_list, &backend->base.link);

	backend->on_card = card_set_up(compositor);
	minux_cursor(backend->cursor);
	if (!backend->on_card &&
	    weston_compositor_init_renderer(compositor, WESTON_RENDERER_PIXMAN, NULL) < 0)
		goto err;
	if (!add_seat(backend)) {
		weston_log("Can't use the keyboard and the mouse.\n");
		goto err;
	}
	if (minux_allow_prompt(compositor) < 0) {
		weston_log("There is no memory for permission prompts.\n");
		goto err;
	}
	if (weston_plugin_api_register(compositor, WESTON_WINDOWED_OUTPUT_API_NAME_HEADLESS,
				       &api, sizeof api) < 0) {
		weston_log("Can't register the output.\n");
		goto err;
	}
	return 0;

err:
	/* Weston ends now, and gives everything back. */
	wl_list_remove(&backend->base.link);
	return -1;
}
