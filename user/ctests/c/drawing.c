/* Draws with Cairo, and prints a checksum of each picture. `xtask` compares them with
 * what the same version gets on Linux. */

#include "tests.h"

#include <cairo.h>
#include <math.h>
#include <stdint.h>

#define SIZE 128
#define PI 3.14159265358979323846

static cairo_surface_t *surface;

static cairo_t *start(void) {
    surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, SIZE, SIZE);
    CHECK(cairo_surface_status(surface) == CAIRO_STATUS_SUCCESS);
    return cairo_create(surface);
}

static uint32_t pixel(int x, int y) {
    const unsigned char *data = cairo_image_surface_get_data(surface);
    return ((const uint32_t *)data)[y * cairo_image_surface_get_stride(surface) / 4 + x];
}

static void finish(const char *name, cairo_t *cairo) {
    CHECK(cairo_status(cairo) == CAIRO_STATUS_SUCCESS);
    cairo_destroy(cairo);
    cairo_surface_flush(surface);
    uint32_t hash = 2166136261u;
    for (int y = 0; y < SIZE; y++)
        for (int x = 0; x < SIZE; x++)
            for (int byte = 0; byte < 4; byte++)
                hash = (hash ^ (pixel(x, y) >> 8 * byte & 0xff)) * 16777619u;
    printf("%s %08x\n", name, hash);
}

/* Like a window's frame: round corners, a gradient and an outline. */
static void test_shapes(void) {
    cairo_t *cairo = start();
    cairo_arc(cairo, 24, 24, 16, PI, 1.5 * PI);
    cairo_arc(cairo, SIZE - 24, 24, 16, 1.5 * PI, 2 * PI);
    cairo_line_to(cairo, SIZE - 8, SIZE - 8);
    cairo_curve_to(cairo, 90, 90, 40, 140, 8, SIZE - 8);
    cairo_close_path(cairo);
    cairo_pattern_t *gradient = cairo_pattern_create_linear(0, 0, 0, SIZE);
    cairo_pattern_add_color_stop_rgb(gradient, 0, 1, 1, 1);
    cairo_pattern_add_color_stop_rgb(gradient, 1, 0.2, 0.4, 0.8);
    cairo_set_source(cairo, gradient);
    cairo_fill_preserve(cairo);
    cairo_pattern_destroy(gradient);
    cairo_set_source_rgba(cairo, 0, 0, 0, 0.5);
    cairo_set_line_width(cairo, 3);
    cairo_stroke(cairo);
    CHECK(pixel(0, 0) == 0);
    CHECK(pixel(64, 64) >> 24 == 0xff);
    finish("shapes", cairo);
    cairo_surface_destroy(surface);
}

static void test_lines(void) {
    static const double dashes[] = {9, 5, 2};
    cairo_t *cairo = start();
    cairo_translate(cairo, SIZE / 2, SIZE / 2);
    for (int i = 0; i < 12; i++) {
        cairo_rotate(cairo, PI / 6);
        cairo_set_line_cap(cairo, i % 3);
        cairo_set_line_join(cairo, i / 4);
        cairo_set_dash(cairo, dashes, i % 2 ? 3 : 0, i);
        cairo_set_line_width(cairo, 1 + i / 2.0);
        cairo_set_source_rgba(cairo, i / 12.0, 1 - i / 12.0, 0.5, 0.8);
        cairo_move_to(cairo, 10, 0);
        cairo_line_to(cairo, 45, 5);
        cairo_line_to(cairo, 40, 20);
        cairo_stroke(cairo);
    }
    finish("lines", cairo);
    cairo_surface_destroy(surface);
}

/* Draws one picture into another, turned, blurred at the edge, and clipped. */
static void test_pictures_in_pictures(void) {
    cairo_t *cairo = start();
    cairo_set_source_rgb(cairo, 0.9, 0.5, 0.1);
    cairo_paint(cairo);
    cairo_set_operator(cairo, CAIRO_OPERATOR_CLEAR);
    cairo_rectangle(cairo, 32, 32, 64, 64);
    cairo_fill(cairo);
    cairo_destroy(cairo);
    cairo_surface_t *inner = surface;

    cairo = start();
    cairo_pattern_t *light = cairo_pattern_create_radial(64, 64, 10, 64, 64, 64);
    cairo_pattern_add_color_stop_rgba(light, 0, 0, 0, 0, 1);
    cairo_pattern_add_color_stop_rgba(light, 1, 0, 0, 0, 0);
    cairo_arc(cairo, 64, 64, 50, 0, 2 * PI);
    cairo_clip(cairo);
    cairo_translate(cairo, 64, 10);
    cairo_rotate(cairo, PI / 4);
    cairo_scale(cairo, 0.7, 0.6);
    cairo_set_source_surface(cairo, inner, 0, 0);
    cairo_identity_matrix(cairo);
    cairo_mask(cairo, light);
    cairo_pattern_destroy(light);
    finish("clip", cairo);
    cairo_surface_destroy(surface);
    cairo_surface_destroy(inner);
}

/* In the font that Cairo has built in, which this name always gets. */
static void test_words(void) {
    cairo_t *cairo = start();
    cairo_set_source_rgb(cairo, 1, 1, 1);
    cairo_select_font_face(cairo, "@cairo:sans", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_BOLD);
    cairo_set_font_size(cairo, 20);
    cairo_text_extents_t extents;
    cairo_text_extents(cairo, "Minux", &extents);
    CHECK(extents.width > 40 && extents.width < 80);
    CHECK(extents.height > 8 && extents.height < 24);
    cairo_move_to(cairo, (SIZE - extents.width) / 2 - extents.x_bearing, 40);
    cairo_show_text(cairo, "Minux");
    cairo_select_font_face(cairo, "@cairo:mono", CAIRO_FONT_SLANT_ITALIC, CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cairo, 13);
    cairo_move_to(cairo, 4, 80);
    cairo_show_text(cairo, "06:35 {agj} 100%");
    finish("words", cairo);
    cairo_surface_destroy(surface);
}

int test_drawing(void) {
    CHECK(cairo_version() == CAIRO_VERSION);
    test_shapes();
    test_lines();
    test_pictures_in_pictures();
    test_words();
    cairo_debug_reset_static_data();
    return failures;
}
