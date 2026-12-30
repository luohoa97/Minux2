/* The login screen, with Weston's toolkit and Cairo. It covers the whole screen. */

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

#include <linux/input.h>
#include <xkbcommon/xkbcommon.h>

#include "weston-desktop-shell-client-protocol.h"
#include "window.h"

#include "login.h"

#define CARD_WIDTH 420
#define CARD_HEIGHT 330
#define PICTURE 72
/* How many users are visible at once. The others come when someone moves there. */
#define VISIBLE 4
#define SLOT 96
#define FIELD_WIDTH 260
#define FIELD_HEIGHT 38
#define TURN_OFF_WIDTH 96

/* A password can't be longer, see `MAX_PASSWORD` in Rust. */
#define MAX_PASSWORD 256

/* How long the animations take, in milliseconds. */
#define APPEAR 450
#define SHAKE 400
#define LEAVE 300
#define FRAME 16
/* How often it asks how far the user's home is. */
#define ASK_AGAIN 500

enum phase {
	APPEARS,
	WAITS,
	/* It shows that it's checking the password. */
	CHECKS,
	SHAKES,
	LEAVES,
	/* Init ends this program any moment. */
	GONE,
};

static struct {
	struct display *display;
	struct window *window;
	struct widget *widget;
	struct weston_desktop_shell *shell;
	/* Only for Weston, which shows nothing at all on a screen without a background. */
	struct window *background;
	struct widget *background_widget;
	/* The colors behind everything, because it takes long to make them for each picture. */
	cairo_surface_t *colors;
	struct toytimer timer;
	enum phase phase;
	int64_t since;
	bool is_ready;
	int user;
	char password[MAX_PASSWORD + 1];
	int length;
	const char *message;
	/* How much of the user's home is encrypted after the login, in percent, or -1. */
	int moved;
} screen;

/* Where everything is on the whole screen. */
struct places {
	struct rectangle all, card, users, field, enter, message, turn_off;
};

static int64_t
now(void)
{
	struct timespec time;

	clock_gettime(CLOCK_MONOTONIC, &time);
	return (int64_t)time.tv_sec * 1000 + time.tv_nsec / 1000000;
}

static struct places
places(void)
{
	struct places at;

	widget_get_allocation(screen.widget, &at.all);
	at.card = (struct rectangle){ at.all.x + (at.all.width - CARD_WIDTH) / 2,
				      at.all.y + (at.all.height - CARD_HEIGHT) / 2, CARD_WIDTH,
				      CARD_HEIGHT };
	at.users = (struct rectangle){ at.card.x, at.card.y + 32, CARD_WIDTH, PICTURE + 40 };
	at.field = (struct rectangle){ at.card.x + (CARD_WIDTH - FIELD_WIDTH) / 2,
				       at.users.y + at.users.height + 20, FIELD_WIDTH,
				       FIELD_HEIGHT };
	at.enter = at.field;
	at.enter.y += FIELD_HEIGHT + 12;
	at.message = at.card;
	at.message.y = at.enter.y + FIELD_HEIGHT + 10;
	at.message.height = 24;
	at.turn_off = (struct rectangle){ at.all.x + at.all.width - TURN_OFF_WIDTH - 24,
					  at.all.y + at.all.height - FIELD_HEIGHT - 24,
					  TURN_OFF_WIDTH, FIELD_HEIGHT };
	return at;
}

static bool
is_in(struct rectangle place, int x, int y)
{
	return x >= place.x && x < place.x + place.width && y >= place.y &&
	       y < place.y + place.height;
}

/* The first user that is visible. The chosen one always is. */
static int
first_user(void)
{
	return screen.user < VISIBLE ? 0 : screen.user - VISIBLE + 1;
}

static int
visible_users(void)
{
	int count = login_users();

	return count < VISIBLE ? count : VISIBLE;
}

/* The place of a visible user. */
static struct rectangle
slot(struct rectangle users, int i)
{
	int start = users.x + (users.width - visible_users() * SLOT) / 2;

	return (struct rectangle){ start + i * SLOT, users.y, SLOT, users.height };
}

static void
forget_password(void)
{
	/* The compiler would leave out a simple `memset` before the program ends. */
	volatile char *password = screen.password;

	for (int i = 0; i < MAX_PASSWORD; i++)
		password[i] = 0;
	screen.length = 0;
}

static void
start(enum phase phase)
{
	screen.phase = phase;
	screen.since = now();
	if (phase != WAITS)
		toytimer_arm_once_usec(&screen.timer, FRAME * 1000);
	widget_schedule_redraw(screen.widget);
}

/* From 0 to 1, fast first. */
static double
progress(int length)
{
	double done = (double)(now() - screen.since) / length;

	if (done >= 1)
		return 1;
	return 1 - pow(1 - done, 3);
}

static void
choose(int user)
{
	int count = login_users();

	if (user < 0 || user >= count || user == screen.user)
		return;
	screen.user = user;
	screen.message = "";
	forget_password();
}

static void
enter(void)
{
	if (screen.phase != WAITS || login_users() == 0)
		return;
	screen.message = "";
	start(CHECKS);
}

/* What to say after a password that didn't count or was wrong. The text is for when
 * there is no wait. If the password still didn't count, the TPM is locked. */
static const char *
wait_message(const char *without)
{
	static char text[64];
	int seconds = login_wait(screen.user);

	if (seconds <= 0)
		return without;
	if (seconds <= 60)
		snprintf(text, sizeof text, "Too many wrong passwords. Wait %d seconds", seconds);
	else
		snprintf(text, sizeof text, "Too many wrong passwords. Wait %d minutes",
			 (seconds + 59) / 60);
	return text;
}

/* The next step of what is going on. */
static void
tick(struct toytimer *timer)
{
	int64_t passed = now() - screen.since;

	switch (screen.phase) {
	case APPEARS:
		if (passed >= APPEAR)
			start(WAITS);
		break;
	case CHECKS:
		/* By now the screen shows it. */
		if (passed < 2 * FRAME)
			break;
		switch (login_check(screen.user, screen.password)) {
		case LOGIN_RIGHT:
			start(LEAVES);
			break;
		case LOGIN_WRONG:
			screen.message = wait_message("Wrong password");
			start(SHAKES);
			break;
		case LOGIN_TOO_OFTEN:
			screen.message = wait_message("The TPM is locked. Wait 10 minutes, or type the recovery key");
			start(WAITS);
			break;
		case LOGIN_NEEDS_RECOVERY:
			screen.message = "The TPM can't open this. Type the recovery key";
			start(WAITS);
			break;
		case LOGIN_FAILED:
			screen.message = "That didn't work. Try it again";
			start(WAITS);
			break;
		}
		forget_password();
		break;
	case SHAKES:
		if (passed >= SHAKE)
			start(WAITS);
		break;
	case LEAVES:
		if (passed >= LEAVE) {
			start(GONE);
			login_enter();
			screen.moved = login_moves();
		}
		break;
	case GONE:
		screen.moved = login_moves();
		break;
	case WAITS:
		break;
	}
	if (screen.phase == GONE && screen.moved >= 0)
		toytimer_arm_once_usec(&screen.timer, ASK_AGAIN * 1000);
	if (screen.phase != WAITS && screen.phase != GONE)
		toytimer_arm_once_usec(&screen.timer, FRAME * 1000);
	widget_schedule_redraw(screen.widget);
}

static void
rounded(cairo_t *cairo, struct rectangle place, double radius)
{
	double x = place.x, y = place.y, right = x + place.width, bottom = y + place.height;

	cairo_new_sub_path(cairo);
	cairo_arc(cairo, right - radius, y + radius, radius, -M_PI / 2, 0);
	cairo_arc(cairo, right - radius, bottom - radius, radius, 0, M_PI / 2);
	cairo_arc(cairo, x + radius, bottom - radius, radius, M_PI / 2, M_PI);
	cairo_arc(cairo, x + radius, y + radius, radius, M_PI, 3 * M_PI / 2);
	cairo_close_path(cairo);
}

/* In the middle of the place. */
static void
write_text(cairo_t *cairo, struct rectangle place, double size, const char *text)
{
	cairo_font_extents_t font;
	cairo_text_extents_t extents;
	double left;

	cairo_set_font_size(cairo, size);
	cairo_font_extents(cairo, &font);
	cairo_text_extents(cairo, text, &extents);
	left = (place.width - extents.x_advance) / 2;
	cairo_move_to(cairo, floor(place.x + (left > 0 ? left : 0)),
		      floor(place.y + (place.height + font.ascent - font.descent) / 2));
	cairo_show_text(cairo, text);
}

static void
draw_button(cairo_t *cairo, struct rectangle place, const char *text, bool is_main)
{
	rounded(cairo, place, 8);
	if (is_main)
		cairo_set_source_rgb(cairo, 0.25, 0.47, 0.91);
	else
		cairo_set_source_rgba(cairo, 1, 1, 1, 0.12);
	cairo_fill(cairo);
	cairo_set_source_rgb(cairo, 1, 1, 1);
	write_text(cairo, place, 15, text);
}

static void
draw_users(cairo_t *cairo, struct rectangle users)
{
	/* The color of each picture. The name decides, so that it's always the same. */
	static const double colors[][3] = {
		{ 0.25, 0.47, 0.91 }, { 0.16, 0.62, 0.56 }, { 0.80, 0.42, 0.24 },
		{ 0.58, 0.38, 0.82 }, { 0.80, 0.30, 0.48 },
	};
	int first = first_user();

	for (int i = 0; i < visible_users(); i++) {
		struct rectangle place = slot(users, i), circle, below;
		const char *name = login_name(first + i);
		char letter[2] = { name[0] >= 'a' && name[0] <= 'z' ? name[0] - 32 : name[0], 0 };
		bool is_chosen = first + i == screen.user;
		const double *color;
		unsigned int sum = 0;

		for (const char *c = name; *c; c++)
			sum = sum * 31 + *c;
		color = colors[sum % (sizeof colors / sizeof colors[0])];
		circle = (struct rectangle){ place.x + (SLOT - PICTURE) / 2, place.y, PICTURE,
					     PICTURE };
		below = (struct rectangle){ place.x, place.y + PICTURE + 8, SLOT, 24 };
		cairo_new_path(cairo);
		cairo_arc(cairo, circle.x + PICTURE / 2, circle.y + PICTURE / 2,
			  is_chosen ? PICTURE / 2 : PICTURE / 2 - 6, 0, 2 * M_PI);
		cairo_set_source_rgba(cairo, color[0], color[1], color[2], is_chosen ? 1 : 0.55);
		cairo_fill(cairo);
		cairo_set_source_rgba(cairo, 1, 1, 1, is_chosen ? 1 : 0.6);
		write_text(cairo, circle, 30, letter);
		write_text(cairo, below, is_chosen ? 16 : 14, name);
	}
}

static void
draw_password(cairo_t *cairo, struct rectangle field)
{
	int dots = 0;

	rounded(cairo, field, 8);
	cairo_set_source_rgba(cairo, 0, 0, 0, 0.35);
	cairo_fill_preserve(cairo);
	cairo_set_source_rgba(cairo, 1, 1, 1, 0.25);
	cairo_set_line_width(cairo, 1);
	cairo_stroke(cairo);
	for (int i = 0; i < screen.length; i++)
		dots += (screen.password[i] & 0xc0) != 0x80;
	if (dots == 0) {
		cairo_set_source_rgba(cairo, 1, 1, 1, 0.45);
		write_text(cairo, field, 15, "Password");
		return;
	}
	/* More don't fit, and nobody counts them. */
	if (dots > 18)
		dots = 18;
	cairo_set_source_rgb(cairo, 1, 1, 1);
	for (int i = 0; i < dots; i++) {
		double x = field.x + field.width / 2.0 + (i - (dots - 1) / 2.0) * 13;

		cairo_new_sub_path(cairo);
		cairo_arc(cairo, x, field.y + field.height / 2.0, 4, 0, 2 * M_PI);
	}
	cairo_fill(cairo);
}

static void
draw_card(cairo_t *cairo, struct places at)
{
	rounded(cairo, at.card, 18);
	cairo_set_source_rgba(cairo, 1, 1, 1, 0.08);
	cairo_fill(cairo);
	if (login_users() == 0) {
		cairo_set_source_rgb(cairo, 1, 1, 1);
		write_text(cairo, at.card, 16, "The list of users can't be read.");
		return;
	}
	draw_users(cairo, at.users);
	if (login_has_password(screen.user))
		draw_password(cairo, at.field);
	draw_button(cairo, at.enter, screen.phase == CHECKS ? "Checking..." : "Log in", true);
	cairo_set_source_rgb(cairo, 1, 0.62, 0.58);
	write_text(cairo, at.message, 14, screen.message);
}

static void
draw_moving(cairo_t *cairo, struct rectangle card)
{
	struct rectangle line = card;
	char text[64];

	snprintf(text, sizeof text, "Encrypting your files: %d%%", screen.moved);
	line.height /= 2;
	cairo_set_source_rgb(cairo, 1, 1, 1);
	write_text(cairo, line, 20, text);
	line.y += 32;
	cairo_set_source_rgba(cairo, 1, 1, 1, 0.6);
	write_text(cairo, line, 14, "This happens once, and can take a few minutes");
}

static void
make_colors(struct rectangle all)
{
	cairo_pattern_t *colors = cairo_pattern_create_linear(0, 0, all.width, all.height);
	cairo_t *cairo;

	if (screen.colors)
		cairo_surface_destroy(screen.colors);
	screen.colors = cairo_image_surface_create(CAIRO_FORMAT_RGB24, all.width, all.height);
	cairo = cairo_create(screen.colors);
	cairo_pattern_add_color_stop_rgb(colors, 0, 0.09, 0.11, 0.22);
	cairo_pattern_add_color_stop_rgb(colors, 1, 0.20, 0.13, 0.29);
	cairo_set_source(cairo, colors);
	cairo_paint(cairo);
	cairo_destroy(cairo);
	cairo_pattern_destroy(colors);
}

static void
draw_background(cairo_t *cairo, struct rectangle all)
{
	if (!screen.colors || cairo_image_surface_get_width(screen.colors) != all.width ||
	    cairo_image_surface_get_height(screen.colors) != all.height)
		make_colors(all);
	cairo_save(cairo);
	cairo_set_operator(cairo, CAIRO_OPERATOR_SOURCE);
	cairo_rectangle(cairo, all.x, all.y, all.width, all.height);
	cairo_set_source_surface(cairo, screen.colors, all.x, all.y);
	cairo_fill(cairo);
	cairo_restore(cairo);
}

static void
background_redraw_handler(struct widget *widget, void *data)
{
	cairo_t *cairo = widget_cairo_create(widget);
	struct rectangle all;

	widget_get_allocation(widget, &all);
	draw_background(cairo, all);
	cairo_destroy(cairo);
}

static void
redraw_handler(struct widget *widget, void *data)
{
	struct places at = places();
	cairo_t *cairo = widget_cairo_create(widget);
	double alpha = 1, down = 0, right = 0;

	switch (screen.phase) {
	case APPEARS:
		alpha = progress(APPEAR);
		down = 24 * (1 - alpha);
		break;
	case SHAKES: {
		double done = (double)(now() - screen.since) / SHAKE;

		if (done < 1)
			right = 14 * (1 - done) * sin(done * 6 * M_PI);
		break;
	}
	case LEAVES:
		alpha = 1 - progress(LEAVE);
		down = -24 * (1 - alpha);
		break;
	case GONE:
		alpha = 0;
		break;
	case WAITS:
	case CHECKS:
		break;
	}

	draw_background(cairo, at.all);
	cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
			       CAIRO_FONT_WEIGHT_NORMAL);
	if (screen.phase == GONE && screen.moved >= 0)
		draw_moving(cairo, at.card);
	if (alpha > 0) {
		draw_button(cairo, at.turn_off, "Turn off", false);
		cairo_save(cairo);
		cairo_rectangle(cairo, at.card.x - 24, at.card.y - 32, CARD_WIDTH + 48,
				CARD_HEIGHT + 64);
		cairo_clip(cairo);
		cairo_translate(cairo, round(right), round(down));
		if (alpha < 1)
			cairo_push_group(cairo);
		draw_card(cairo, at);
		if (alpha < 1) {
			cairo_pop_group_to_source(cairo);
			cairo_paint_with_alpha(cairo, alpha);
		}
		cairo_restore(cairo);
	}
	cairo_destroy(cairo);

	if (!screen.is_ready) {
		screen.is_ready = true;
		/* Weston fades in from black now. */
		if (screen.shell)
			weston_desktop_shell_desktop_ready(screen.shell);
		login_is_ready();
		start(APPEARS);
	}
}

static void
type(const char *text)
{
	int length = strlen(text);

	if (!login_has_password(screen.user) || screen.length + length > MAX_PASSWORD)
		return;
	memcpy(screen.password + screen.length, text, length);
	screen.length += length;
	screen.message = "";
}

static void
erase(void)
{
	while (screen.length > 0) {
		char last = screen.password[--screen.length];

		screen.password[screen.length] = 0;
		/* All bytes of one letter. */
		if ((last & 0xc0) != 0x80)
			break;
	}
}

static void
key_handler(struct window *window, struct input *input, uint32_t time, uint32_t key,
	    uint32_t symbol, enum wl_keyboard_key_state state, void *data)
{
	char text[8];

	if (state == WL_KEYBOARD_KEY_STATE_RELEASED || login_users() == 0)
		return;
	/* Keys while it appears or shakes count too, for those who type fast. */
	if (screen.phase == CHECKS || screen.phase == LEAVES || screen.phase == GONE)
		return;
	switch (symbol) {
	case XKB_KEY_Return:
	case XKB_KEY_KP_Enter:
		if (screen.phase != WAITS)
			start(WAITS);
		enter();
		break;
	case XKB_KEY_BackSpace:
		erase();
		break;
	case XKB_KEY_Escape:
		forget_password();
		break;
	case XKB_KEY_Left:
	case XKB_KEY_Up:
		choose(screen.user - 1);
		break;
	case XKB_KEY_Right:
	case XKB_KEY_Down:
		choose(screen.user + 1);
		break;
	case XKB_KEY_Tab:
		choose((screen.user + 1) % login_users());
		break;
	default:
		if (input_get_modifiers(input) & (MOD_CONTROL_MASK | MOD_ALT_MASK))
			return;
		if (xkb_keysym_to_utf8(symbol, text, sizeof text) <= 1)
			return;
		type(text);
	}
	widget_schedule_redraw(screen.widget);
}

static void
button_handler(struct widget *widget, struct input *input, uint32_t time, uint32_t button,
	       enum wl_pointer_button_state state, void *data)
{
	struct places at = places();
	int x, y;

	if (button != BTN_LEFT || state != WL_POINTER_BUTTON_STATE_PRESSED)
		return;
	if (screen.phase == CHECKS || screen.phase == LEAVES || screen.phase == GONE)
		return;
	input_get_position(input, &x, &y);
	if (is_in(at.turn_off, x, y)) {
		login_turn_off();
	} else if (is_in(at.enter, x, y)) {
		if (screen.phase != WAITS)
			start(WAITS);
		enter();
	} else {
		int first = first_user();

		for (int i = 0; i < visible_users(); i++) {
			if (is_in(slot(at.users, i), x, y)) {
				choose(first + i);
				break;
			}
		}
	}
	widget_schedule_redraw(screen.widget);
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
configure(void *data, struct weston_desktop_shell *shell, uint32_t edges,
	  struct wl_surface *surface, int32_t width, int32_t height)
{
	if (width > 0 && height > 0)
		widget_schedule_resize(screen.background_widget, width, height);
}

static void
nobody_locks(void *data, struct weston_desktop_shell *shell)
{
}

static void
nobody_grabs(void *data, struct weston_desktop_shell *shell, uint32_t cursor)
{
}

static const struct weston_desktop_shell_listener shell_listener = {
	configure,
	nobody_locks,
	nobody_grabs,
};

/* Only Weston has this. There, the screen stays black until a program with this says that
 * there is something to see. */
static void
global_handler(struct display *display, uint32_t name, const char *interface, uint32_t version,
	       void *data)
{
	if (strcmp(interface, "weston_desktop_shell") != 0)
		return;
	screen.shell = display_bind(display, name, &weston_desktop_shell_interface, 1);
	weston_desktop_shell_add_listener(screen.shell, &shell_listener, NULL);
}

static void
output_handler(struct output *output, void *data)
{
	/* It has the only screen there is. */
	if (screen.shell == NULL || screen.background != NULL)
		return;
	screen.background = window_create_custom(screen.display);
	screen.background_widget = window_add_widget(screen.background, NULL);
	widget_set_redraw_handler(screen.background_widget, background_redraw_handler);
	widget_set_transparent(screen.background_widget, 0);
	weston_desktop_shell_set_background(screen.shell, output_get_wl_output(output),
					    window_get_wl_surface(screen.background));
}

void
login_show(void)
{
	char name[] = "login";
	char *arguments[] = { name, NULL };
	int count = 1;

	screen.moved = -1;
	screen.message = login_lost_home() ? "Your files couldn't be opened, so you were logged out" : "";
	screen.display = display_create(&count, arguments);
	if (screen.display == NULL)
		return;
	display_set_global_handler(screen.display, global_handler);
	display_set_output_configure_handler(screen.display, output_handler);
	screen.window = window_create(screen.display);
	screen.widget = window_add_widget(screen.window, NULL);
	window_set_title(screen.window, "Log in");
	window_set_appid(screen.window, "login");
	window_set_key_handler(screen.window, key_handler);
	widget_set_redraw_handler(screen.widget, redraw_handler);
	widget_set_transparent(screen.widget, 0);
	widget_set_enter_handler(screen.widget, enter_handler);
	widget_set_motion_handler(screen.widget, motion_handler);
	widget_set_button_handler(screen.widget, button_handler);
	toytimer_init(&screen.timer, CLOCK_MONOTONIC, screen.display, tick);
	window_set_fullscreen(screen.window, 1);
	/* The toolkit never makes a window smaller than its first size, and the compositor ends
	 * programs whose window is larger than the screen. Nothing gets drawn before the
	 * compositor says how large the screen is. */
	window_schedule_resize(screen.window, 1, 1);
	display_run(screen.display);
}
