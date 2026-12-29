/* Turns key numbers into text with libxkbcommon, as Weston does. */

#include "tests.h"

#include <stdint.h>
#include <stdlib.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon.h>

/* Linux key numbers. XKB adds 8. */
enum { KEY_1 = 2, KEY_Q = 16, KEY_A = 30, KEY_BACKSLASH = 43, KEY_Z = 44, KEY_SPACE = 57, KEY_LEFTSHIFT = 42, KEY_RIGHTALT = 100, KEY_CAPSLOCK = 58 };

static struct xkb_state *state;

static void press(int key, int down) {
    xkb_state_update_key(state, key + 8, down ? XKB_KEY_DOWN : XKB_KEY_UP);
}

/* What a key types now. */
static const char *typed(int key) {
    static char text[16];
    xkb_state_key_get_utf8(state, key + 8, text, sizeof text);
    return text;
}

/* Every key of a US keyboard that types something, with and without Shift. */
static void check_rows(int is_shifted) {
    static const struct {
        int first;
        const char *plain, *shifted;
    } rows[] = {
        {KEY_1, "1234567890-=", "!@#$%^&*()_+"},
        {KEY_Q, "qwertyuiop[]", "QWERTYUIOP{}"},
        {KEY_A, "asdfghjkl;'`", "ASDFGHJKL:\"~"},
        {KEY_BACKSLASH, "\\zxcvbnm,./", "|ZXCVBNM<>?"},
        {KEY_SPACE, " ", " "},
    };
    for (size_t i = 0; i < sizeof rows / sizeof *rows; i++) {
        const char *row = is_shifted ? rows[i].shifted : rows[i].plain;
        for (int j = 0; row[j]; j++) {
            const char expected[] = {row[j], 0};
            CHECK(strcmp(typed(rows[i].first + j), expected) == 0);
        }
    }
}

/* `KEYBOARD_DATA` is where the layouts are, on Linux. */
#ifndef KEYBOARD_DATA
#define KEYBOARD_DATA "/usr/share/xkb"
#endif

int test_keyboard(void) {
    struct xkb_context *context = xkb_context_new(XKB_CONTEXT_NO_DEFAULT_INCLUDES);
    CHECK(context != NULL);
    CHECK(!xkb_context_include_path_append(context, "/not/there"));
    CHECK(xkb_context_include_path_append(context, KEYBOARD_DATA));
    const struct xkb_rule_names names = {
        .rules = "evdev", .model = "pc105", .layout = "us,de", .options = "grp:alt_shift_toggle"};
    struct xkb_keymap *keymap = xkb_keymap_new_from_names(context, &names, 0);
    CHECK(keymap != NULL);
    if (!keymap)
        return failures;
    CHECK(xkb_keymap_num_layouts(keymap) == 2);
    CHECK(strcmp(xkb_keymap_layout_get_name(keymap, 0), "English (US)") == 0);
    CHECK(strcmp(xkb_keymap_layout_get_name(keymap, 1), "German") == 0);

    state = xkb_state_new(keymap);
    CHECK(state != NULL);
    CHECK(strcmp(typed(KEY_Z), "z") == 0);
    check_rows(0);
    press(KEY_LEFTSHIFT, 1);
    check_rows(1);
    press(KEY_LEFTSHIFT, 0);
    press(KEY_LEFTSHIFT, 1);
    CHECK(strcmp(typed(KEY_Z), "Z") == 0);
    press(KEY_LEFTSHIFT, 0);
    press(KEY_CAPSLOCK, 1);
    press(KEY_CAPSLOCK, 0);
    CHECK(strcmp(typed(KEY_Q), "Q") == 0);
    CHECK(xkb_state_led_name_is_active(state, XKB_LED_NAME_CAPS) == 1);
    press(KEY_CAPSLOCK, 1);
    press(KEY_CAPSLOCK, 0);
    /* The German layout swaps y and z, and has @ on the right Alt key. */
    xkb_state_update_mask(state, 0, 0, 0, 0, 0, 1);
    CHECK(strcmp(typed(KEY_Z), "y") == 0);
    press(KEY_RIGHTALT, 1);
    CHECK(strcmp(typed(KEY_Q), "@") == 0);
    press(KEY_RIGHTALT, 0);
    xkb_state_unref(state);

    /* Weston sends programs the whole keymap as text, and they read it again. */
    char *text = xkb_keymap_get_as_string(keymap, XKB_KEYMAP_FORMAT_TEXT_V1);
    CHECK(text != NULL);
    uint32_t hash = 2166136261u;
    for (const char *c = text; *c; c++)
        hash = (hash ^ (unsigned char)*c) * 16777619u;
    printf("keymap %zu %08x\n", strlen(text), hash);
    struct xkb_keymap *again =
        xkb_keymap_new_from_string(context, text, XKB_KEYMAP_FORMAT_TEXT_V1, 0);
    CHECK(again != NULL);
    char *text_again = xkb_keymap_get_as_string(again, XKB_KEYMAP_FORMAT_TEXT_V1);
    CHECK(text_again && strcmp(text, text_again) == 0);
    free(text);
    free(text_again);
    xkb_keymap_unref(again);
    xkb_keymap_unref(keymap);

    static const char compose[] = "<dead_acute> <e> : \"\xc3\xa9\" eacute\n";
    struct xkb_compose_table *table = xkb_compose_table_new_from_buffer(
        context, compose, sizeof compose - 1, "C", XKB_COMPOSE_FORMAT_TEXT_V1, 0);
    CHECK(table != NULL);
    struct xkb_compose_state *sequence = xkb_compose_state_new(table, 0);
    xkb_compose_state_feed(sequence, XKB_KEY_dead_acute);
    xkb_compose_state_feed(sequence, XKB_KEY_e);
    CHECK(xkb_compose_state_get_status(sequence) == XKB_COMPOSE_COMPOSED);
    CHECK(xkb_compose_state_get_one_sym(sequence) == XKB_KEY_eacute);
    xkb_compose_state_unref(sequence);
    xkb_compose_table_unref(table);
    xkb_context_unref(context);
    return failures;
}
