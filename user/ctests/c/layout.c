/* Pango, which needs GLib, FriBidi, HarfBuzz, fontconfig and Cairo to lay out text. */

#include "tests.h"

#include <pango/pangocairo.h>

/* How wide and tall the text is, in pixels. */
static void measure(PangoLayout *layout, const char *text, int *width, int *height) {
    pango_layout_set_text(layout, text, -1);
    pango_layout_get_pixel_size(layout, width, height);
}

/* How many pixels in this part aren't white. */
static int ink(cairo_surface_t *surface, int from, int to) {
    cairo_surface_flush(surface);
    const unsigned char *data = cairo_image_surface_get_data(surface);
    int count = 0;
    for (int y = 0; y < cairo_image_surface_get_height(surface); y++) {
        const unsigned *row = (const void *)(data + y * cairo_image_surface_get_stride(surface));
        for (int x = from; x < to; x++)
            count += (row[x] & 0xffffff) != 0xffffff;
    }
    return count;
}

/* How many pieces with one font each the text has. */
static int runs(PangoLayout *layout, const char *text) {
    pango_layout_set_text(layout, text, -1);
    return g_slist_length(pango_layout_get_line_readonly(layout, 0)->runs);
}

int test_layout(void) {
    cairo_surface_t *surface = cairo_image_surface_create(CAIRO_FORMAT_RGB24, 400, 100);
    cairo_t *cairo = cairo_create(surface);
    cairo_set_source_rgb(cairo, 1, 1, 1);
    cairo_paint(cairo);
    cairo_set_source_rgb(cairo, 0, 0, 0);

    PangoLayout *layout = pango_cairo_create_layout(cairo);
    PangoFontDescription *sans = pango_font_description_from_string("sans 12");
    PangoFontDescription *fixed = pango_font_description_from_string("monospace 12");
    CHECK(pango_font_description_get_size(sans) == 12 * PANGO_SCALE);

    /* In a font for code, all letters have the same width. */
    int narrow, wide, height, tall;
    pango_layout_set_font_description(layout, fixed);
    measure(layout, "iiii", &narrow, &height);
    measure(layout, "WWWW", &wide, &height);
    CHECK(narrow == wide && narrow > 0);
    pango_layout_set_font_description(layout, sans);
    measure(layout, "iiii", &narrow, &height);
    measure(layout, "WWWW", &wide, &height);
    CHECK(narrow > 0 && 2 * narrow < wide);
    CHECK(pango_layout_get_unknown_glyphs_count(layout) == 0);

    /* It wraps lines, or cuts them off. */
    const char *words = "Minux has real menus with real text now";
    measure(layout, words, &wide, &height);
    pango_layout_set_width(layout, 100 * PANGO_SCALE);
    measure(layout, words, &narrow, &tall);
    CHECK(narrow <= 100 && pango_layout_get_line_count(layout) >= 3);
    CHECK(tall == height * pango_layout_get_line_count(layout));
    pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_END);
    measure(layout, words, &narrow, &tall);
    CHECK(narrow <= 100 && tall == height && pango_layout_is_ellipsized(layout));
    pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_NONE);
    pango_layout_set_width(layout, -1);

    /* Hebrew goes from right to left, so its first letter is on the right. */
    PangoRectangle first, last;
    pango_layout_set_text(layout, "אבג", -1);
    pango_layout_index_to_pos(layout, 0, &first);
    pango_layout_index_to_pos(layout, 4, &last);
    CHECK(first.x > last.x);

    /* Markup, and drawing. */
    pango_layout_set_markup(layout, "a<b>b</b>", -1);
    CHECK_TEXT("ab", "%s", pango_layout_get_text(layout));
    CHECK(pango_layout_get_attributes(layout) != NULL);
    measure(layout, "Hello", &wide, &height);
    pango_layout_set_attributes(layout, NULL);
    cairo_move_to(cairo, 100, 10);
    pango_cairo_show_layout(cairo, layout);
    CHECK(ink(surface, 0, 99) == 0);
    CHECK(ink(surface, 99, 102 + wide) > 100);
    CHECK(ink(surface, 102 + wide, 400) == 0);

    /* How many different runs there are: text, a face, a flag, and a number in a box. A heart is
     * text, unless something asks for an emoji. */
    CHECK(runs(layout, "ab") == 1);
    CHECK(runs(layout, "a😀b") == 3);
    CHECK(runs(layout, "a🇦🇺b") == 3);
    CHECK(runs(layout, "a👩‍👧b") == 3);
    CHECK(runs(layout, "a1️⃣b") == 3);
    CHECK(runs(layout, "a❤️b") == 3);

    /* A name that no font has still finds one. */
    PangoFontDescription *unknown = pango_font_description_from_string("No Such Font 12");
    pango_layout_set_font_description(layout, unknown);
    measure(layout, "Hello", &narrow, &height);
    CHECK(narrow > 0);

    pango_font_description_free(unknown);
    pango_font_description_free(fixed);
    pango_font_description_free(sans);
    g_object_unref(layout);
    cairo_destroy(cairo);
    cairo_surface_destroy(surface);
    return failures;
}
