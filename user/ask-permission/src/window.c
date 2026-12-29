/* The question in front of a blurred desktop, with Weston's toolkit and Cairo. */

#include <stdint.h>
#include <string.h>
#include <time.h>

#include <linux/input.h>
#include <xkbcommon/xkbcommon.h>

#include "minux-prompt-v1-client-protocol.h"
#include "window.h"

#include "question.h"

#define WIDTH 520
#define GAP 24
#define BUTTON 130
#define BUTTON_HEIGHT 34
#define ROUND 12
#define FIELD_HEIGHT 36
/* The line below the field, which says what was wrong. */
#define MESSAGE_HEIGHT 22

/* A password can't be longer, see `MAX_PASSWORD` in Rust. */
#define MAX_PASSWORD 256

/* How often to look for calls from other programs, in milliseconds. */
#define LOOK_EVERY 50

/* Someone who types or clicks when the question appears doesn't mean the question. So the
 * buttons only work after so many milliseconds. */
#define THINK 700

static struct {
	struct display *display;
	struct minux_prompt_v1 *prompt;
	struct window *window;
	struct widget *widget;
	struct toytimer timer;
	/* The screen. */
	int width, height;
	/* The blurred desktop. */
	cairo_surface_t *still;
	bool is_blurred;
	/* When it was first there, and whether it was drawn since the buttons work. */
	uint64_t since;
	bool works;
	/* The button that Enter presses. */
	enum prompt_answer selected;
	struct rectangle deny, allow;
	bool needs_password;
	char password[MAX_PASSWORD + 1];
	int length;
	const char *message;
	/* It gets checked once the screen shows that. */
	bool checks;
} screen;

static uint64_t
now(void)
{
	struct timespec time;

	clock_gettime(CLOCK_MONOTONIC, &time);
	return time.tv_sec * 1000ull + time.tv_nsec / 1000000;
}

static bool
is_in(struct rectangle place, int x, int y)
{
	return x >= place.x && x < place.x + place.width && y >= place.y &&
	       y < place.y + place.height;
}

/* Drawing. */

static void
font(cairo_t *cairo, double size, bool is_bold)
{
	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       is_bold ? CAIRO_FONT_WEIGHT_BOLD : CAIRO_FONT_WEIGHT_NORMAL);
	cairo_set_font_size(cairo, size);
}

static double
width_of(cairo_t *cairo, const char *text)
{
	cairo_text_extents_t size;

	cairo_text_extents(cairo, text, &size);
	return size.x_advance;
}

/* Copies as much of the text as fits on a line, and returns where the next one starts. It
 * ends between two words, or inside one that is too long for any line. */
static const char *
take_line(cairo_t *cairo, const char *text, double width, char *line, int size)
{
	int end = 0, space = 0;

	while (text[end]) {
		int next = end + 1;

		while ((text[next] & 0xc0) == 0x80)
			next++;
		if (next >= size)
			break;
		memcpy(line, text, next);
		line[next] = '\0';
		if (end > 0 && width_of(cairo, line) > width)
			break;
		if (text[end] == ' ')
			space = end;
		end = next;
	}
	if (text[end] && space > 0)
		end = space;
	memcpy(line, text, end);
	line[end] = '\0';
	return text + end + (text[end] == ' ');
}

/* Returns where the text ends below. Without `draws`, it only measures. */
static double
write_text(cairo_t *cairo, double x, double y, double width, const char *text, bool draws)
{
	cairo_font_extents_t font;
	char line[256];

	cairo_font_extents(cairo, &font);
	while (*text) {
		text = take_line(cairo, text, width, line, sizeof line);
		if (draws) {
			cairo_move_to(cairo, x, y + font.ascent);
			cairo_show_text(cairo, line);
		}
		y += font.ascent + font.descent + 3;
	}
	return y;
}

static void
round_box(cairo_t *cairo, double x, double y, double width, double height, double round)
{
	const double right = 1.5707963267948966;

	cairo_new_sub_path(cairo);
	cairo_arc(cairo, x + width - round, y + round, round, -right, 0);
	cairo_arc(cairo, x + width - round, y + height - round, round, 0, right);
	cairo_arc(cairo, x + round, y + height - round, round, right, 2 * right);
	cairo_arc(cairo, x + round, y + round, round, 2 * right, 3 * right);
	cairo_close_path(cairo);
}

static void
button(cairo_t *cairo, struct rectangle place, const char *text, bool is_selected)
{
	cairo_font_extents_t font;

	round_box(cairo, place.x, place.y, place.width, place.height, 7);
	cairo_set_source_rgb(cairo, 0.88, 0.88, 0.89);
	cairo_fill(cairo);
	if (is_selected) {
		round_box(cairo, place.x, place.y, place.width, place.height, 7);
		cairo_set_source_rgb(cairo, 0.19, 0.38, 0.75);
		cairo_set_line_width(cairo, 2);
		cairo_stroke(cairo);
	}
	if (screen.works)
		cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	else
		cairo_set_source_rgb(cairo, 0.6, 0.6, 0.6);
	cairo_font_extents(cairo, &font);
	cairo_move_to(cairo, place.x + (place.width - width_of(cairo, text)) / 2,
		      place.y + (place.height + font.ascent - font.descent) / 2);
	cairo_show_text(cairo, text);
}

/* Everything on the card above the buttons. Returns where that ends. */
static double
draw_question(cairo_t *cairo, double x, double y, bool draws)
{
	const double width = WIDTH - 2 * GAP;
	const char *text;

	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	font(cairo, 18, true);
	y = write_text(cairo, x, y, width, prompt_text(PROMPT_TITLE), draws) + 2;
	cairo_set_source_rgb(cairo, 0.4, 0.4, 0.4);
	font(cairo, 13, false);
	y = write_text(cairo, x, y, width, prompt_text(PROMPT_ORIGIN), draws) + 14;
	font(cairo, 15, false);
	for (int i = 0; (text = prompt_text(PROMPT_WANTS + i)); i++) {
		if (draws) {
			cairo_set_source_rgb(cairo, 0.19, 0.38, 0.75);
			cairo_arc(cairo, x + 5, y + 9, 3.5, 0, 6.283185307179586);
			cairo_fill(cairo);
			cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
		}
		y = write_text(cairo, x + 20, y, width - 20, text, draws) + 6;
	}
	text = prompt_text(PROMPT_WARNING);
	if (*text) {
		cairo_set_source_rgb(cairo, 0.7, 0.25, 0.05);
		y = write_text(cairo, x, y + 6, width, text, draws);
	}
	return y;
}

static void
draw_password(cairo_t *cairo, double x, double y)
{
	const double width = WIDTH - 2 * GAP;
	int dots = 0;

	round_box(cairo, x, y, width, FIELD_HEIGHT, 7);
	cairo_set_source_rgb(cairo, 1, 1, 1);
	cairo_fill_preserve(cairo);
	cairo_set_source_rgb(cairo, 0.72, 0.72, 0.74);
	cairo_set_line_width(cairo, 1);
	cairo_stroke(cairo);
	for (int i = 0; i < screen.length; i++)
		dots += (screen.password[i] & 0xc0) != 0x80;
	/* More don't fit, and nobody counts them. */
	if (dots > 32)
		dots = 32;
	cairo_set_source_rgb(cairo, 0.1, 0.1, 0.1);
	for (int i = 0; i < dots; i++) {
		cairo_new_sub_path(cairo);
		cairo_arc(cairo, x + 16 + i * 13, y + FIELD_HEIGHT / 2.0, 4, 0, 6.283185307179586);
	}
	cairo_fill(cairo);
	font(cairo, 14, false);
	if (dots == 0) {
		cairo_set_source_rgb(cairo, 0.5, 0.5, 0.5);
		cairo_move_to(cairo, x + 12, y + 23);
		cairo_show_text(cairo, "Your password");
	}
	cairo_set_source_rgb(cairo, 0.7, 0.15, 0.1);
	cairo_move_to(cairo, x, y + FIELD_HEIGHT + 19);
	cairo_show_text(cairo, screen.message);
}

static void
redraw_handler(struct widget *widget, void *data)
{
	cairo_t *cairo = widget_cairo_create(widget);
	struct rectangle all;
	double height, bottom;
	int x, y;

	widget_get_allocation(widget, &all);
	cairo_save(cairo);
	/* The screen can have another size by now. */
	cairo_scale(cairo, (double)all.width / cairo_image_surface_get_width(screen.still),
		    (double)all.height / cairo_image_surface_get_height(screen.still));
	cairo_set_operator(cairo, CAIRO_OPERATOR_SOURCE);
	cairo_set_source_surface(cairo, screen.still, 0, 0);
	cairo_paint(cairo);
	cairo_restore(cairo);

	height = draw_question(cairo, 0, 0, false) + GAP + BUTTON_HEIGHT + 2 * GAP;
	if (screen.needs_password)
		height += 12 + FIELD_HEIGHT + MESSAGE_HEIGHT;
	x = (all.width - WIDTH) / 2;
	y = (all.height - (int)height) / 2;
	round_box(cairo, x, y, WIDTH, (int)height, ROUND);
	cairo_set_source_rgb(cairo, 0.96, 0.96, 0.96);
	cairo_fill(cairo);
	bottom = draw_question(cairo, x + GAP, y + GAP, true);
	if (screen.needs_password)
		draw_password(cairo, x + GAP, bottom + 12);

	screen.allow = (struct rectangle){ x + WIDTH - GAP - BUTTON,
					   y + (int)height - GAP - BUTTON_HEIGHT, BUTTON,
					   BUTTON_HEIGHT };
	screen.deny = screen.allow;
	screen.deny.x -= BUTTON + 12;
	font(cairo, 14, false);
	button(cairo, screen.deny, "Don't Allow", screen.selected == PROMPT_DENY);
	button(cairo, screen.allow, screen.checks ? "Checking..." : "Allow", screen.selected == PROMPT_ALLOW);
	cairo_destroy(cairo);
	if (!screen.since)
		screen.since = now();
}

/* What someone does. */

static void
forget_password(void)
{
	/* The compiler could leave out a simple `memset`. */
	volatile char *password = screen.password;

	for (int i = 0; i < MAX_PASSWORD; i++)
		password[i] = 0;
	screen.length = 0;
}

static void
answer(enum prompt_answer answer)
{
	if (!screen.works && answer != PROMPT_LATER)
		return;
	if (answer == PROMPT_ALLOW) {
		if (screen.needs_password && screen.length == 0)
			return;
		screen.checks = true;
		widget_schedule_redraw(screen.widget);
		return;
	}
	prompt_answer(answer);
	display_exit(screen.display);
}

static void
check(void)
{
	enum prompt_check result = prompt_check(screen.password);

	forget_password();
	screen.checks = false;
	switch (result) {
	case PROMPT_RIGHT:
		prompt_answer(PROMPT_ALLOW);
		display_exit(screen.display);
		return;
	case PROMPT_WRONG:
		screen.message = "Wrong password";
		break;
	case PROMPT_TOO_OFTEN:
		screen.message = "Too many wrong passwords. Wait a moment";
		break;
	case PROMPT_FAILED:
		/* Without a field, there is no place to say so, and nothing to try again. */
		if (!screen.needs_password) {
			prompt_answer(PROMPT_LATER);
			display_exit(screen.display);
			return;
		}
		screen.message = "That didn't work. Try it again";
		break;
	}
	widget_schedule_redraw(screen.widget);
}

/* Returns whether the key was for the password. */
static bool
type(struct input *input, uint32_t symbol)
{
	char text[8];
	int length;

	if (symbol == XKB_KEY_BackSpace) {
		while (screen.length > 0) {
			char last = screen.password[--screen.length];

			screen.password[screen.length] = 0;
			/* All bytes of one letter. */
			if ((last & 0xc0) != 0x80)
				break;
		}
		return true;
	}
	if (input_get_modifiers(input) & (MOD_CONTROL_MASK | MOD_ALT_MASK))
		return false;
	length = xkb_keysym_to_utf8(symbol, text, sizeof text) - 1;
	if (length <= 0 || (unsigned char)text[0] < ' ' || screen.length + length > MAX_PASSWORD)
		return false;
	memcpy(screen.password + screen.length, text, length);
	screen.length += length;
	screen.message = "";
	return true;
}

static void
key_handler(struct window *window, struct input *input, uint32_t time, uint32_t key,
	    uint32_t symbol, enum wl_keyboard_key_state state, void *data)
{
	/* A key that someone holds only repeats for the password. */
	if (state == WL_KEYBOARD_KEY_STATE_RELEASED || screen.checks)
		return;
	if (screen.needs_password && screen.works && type(input, symbol)) {
		widget_schedule_redraw(screen.widget);
		return;
	}
	if (state != WL_KEYBOARD_KEY_STATE_PRESSED)
		return;
	switch (symbol) {
	case XKB_KEY_Escape:
		answer(PROMPT_LATER);
		break;
	case XKB_KEY_Return:
	case XKB_KEY_KP_Enter:
	case XKB_KEY_space:
		answer(screen.selected);
		break;
	case XKB_KEY_Left:
		screen.selected = PROMPT_DENY;
		break;
	case XKB_KEY_Right:
		screen.selected = PROMPT_ALLOW;
		break;
	case XKB_KEY_Tab:
	case XKB_KEY_ISO_Left_Tab:
		screen.selected = screen.selected == PROMPT_DENY ? PROMPT_ALLOW : PROMPT_DENY;
		break;
	default:
		return;
	}
	widget_schedule_redraw(screen.widget);
}

static void
button_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t button,
	       enum wl_pointer_button_state state, void *data)
{
	int x, y;

	if (button != BTN_LEFT || state != WL_POINTER_BUTTON_STATE_PRESSED || screen.checks)
		return;
	input_get_position(input, &x, &y);
	if (is_in(screen.allow, x, y))
		answer(PROMPT_ALLOW);
	else if (is_in(screen.deny, x, y))
		answer(PROMPT_DENY);
}

static int
motion_handler(struct widget *widget, struct input *input, uint32_t time, float x, float y,
	       void *data)
{
	return CURSOR_LEFT_PTR;
}

static int
enter_handler(struct widget *widget, struct input *input, float x, float y, void *data)
{
	return CURSOR_LEFT_PTR;
}

static void
look(struct toytimer *timer)
{
	prompt_look();
	if (prompt_is_over()) {
		display_exit(screen.display);
		return;
	}
	/* By now the screen says so. */
	if (screen.checks) {
		check();
		if (prompt_is_over())
			return;
	}
	if (!screen.works && screen.since && now() - screen.since >= THINK) {
		screen.works = true;
		widget_schedule_redraw(screen.widget);
	}
	toytimer_arm_once_usec(&screen.timer, LOOK_EVERY * 1000);
}

/* The compositor. */

static void
handle_size(void *data, struct minux_prompt_v1 *prompt, int32_t width, int32_t height)
{
	screen.width = width;
	screen.height = height;
	if (screen.window)
		window_schedule_resize(screen.window, width, height);
}

static void
handle_done(void *data, struct minux_prompt_v1 *prompt)
{
	screen.is_blurred = true;
}

static const struct minux_prompt_v1_listener listener = {
	.size = handle_size,
	.done = handle_done,
};

static void
handle_global(struct display *display, uint32_t name, const char *interface, uint32_t version,
	      void *data)
{
	if (strcmp(interface, "minux_prompt_v1") != 0)
		return;
	screen.prompt = display_bind(display, name, &minux_prompt_v1_interface, 1);
	minux_prompt_v1_add_listener(screen.prompt, &listener, NULL);
}

/* Gets the picture of the desktop before this covers it. */
static bool
prepare(void)
{
	struct wl_display *display = display_get_display(screen.display);
	struct rectangle all = { 0, 0, 0, 0 };

	display_set_global_handler(screen.display, handle_global);
	if (!screen.prompt || wl_display_roundtrip(display) < 0 || screen.width == 0)
		return false;
	all.width = screen.width;
	all.height = screen.height;
	screen.still = display_create_surface(screen.display, NULL, &all,
					      SURFACE_SHM | SURFACE_OPAQUE);
	if (!screen.still)
		return false;
	minux_prompt_v1_still(screen.prompt,
			      display_get_buffer_for_surface(screen.display, screen.still));
	if (wl_display_roundtrip(display) < 0 || !screen.is_blurred)
		return false;
	cairo_surface_mark_dirty(screen.still);
	return true;
}

static void
show(void)
{
	screen.window = window_create_custom(screen.display);
	screen.widget = window_add_widget(screen.window, NULL);
	window_set_title(screen.window, "Permissions");
	window_set_key_handler(screen.window, key_handler);
	widget_set_redraw_handler(screen.widget, redraw_handler);
	widget_set_enter_handler(screen.widget, enter_handler);
	widget_set_motion_handler(screen.widget, motion_handler);
	widget_set_button_handler(screen.widget, button_handler);
	minux_prompt_v1_show(screen.prompt, window_get_wl_surface(screen.window));
	window_schedule_resize(screen.window, screen.width, screen.height);
	toytimer_init(&screen.timer, CLOCK_MONOTONIC, screen.display, look);
	toytimer_arm_once_usec(&screen.timer, LOOK_EVERY * 1000);

	display_run(screen.display);

	toytimer_fini(&screen.timer);
	widget_destroy(screen.widget);
	window_destroy(screen.window);
}

bool
prompt_show(void)
{
	char name[] = "ask-permission";
	char *arguments[] = { name, NULL };
	int count = 1;
	bool is_ready;

	memset(&screen, 0, sizeof screen);
	screen.message = "";
	screen.needs_password = prompt_needs_password();
	/* Enter after the password means that they want it. */
	if (screen.needs_password)
		screen.selected = PROMPT_ALLOW;
	/* A new connection each time, so that there is none while there is no question. */
	screen.display = display_create(&count, arguments);
	if (screen.display == NULL)
		return false;
	is_ready = prepare();
	if (is_ready)
		show();
	if (screen.still)
		cairo_surface_destroy(screen.still);
	if (screen.prompt)
		minux_prompt_v1_destroy(screen.prompt);
	display_destroy(screen.display);
	forget_password();
	return is_ready;
}
