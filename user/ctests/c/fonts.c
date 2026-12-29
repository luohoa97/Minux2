/* Finds fonts by name, and writes with them. `xtask` compares the checksum with what the
 * same versions of the libraries get on Linux. */

#include "tests.h"

#include <cairo-ft.h>
#include <expat.h>
#include <fontconfig/fontconfig.h>
#include <ft2build.h>
#include <hb-ft.h>
#include <hb.h>
#include <math.h>
#include <stdint.h>
#include <string.h>
#include FT_FREETYPE_H

#define WIDTH 320
#define HEIGHT 120

/* Whether fontconfig picks the file with this name at the end of its path. */
static int finds(const char *name, const char *file) {
    FcPattern *wanted = FcNameParse((const FcChar8 *)name);
    FcConfigSubstitute(NULL, wanted, FcMatchPattern);
    FcDefaultSubstitute(wanted);
    FcResult result;
    FcPattern *found = FcFontMatch(NULL, wanted, &result);
    FcChar8 *path = (FcChar8 *)"";
    if (found)
        FcPatternGetString(found, FC_FILE, 0, &path);
    size_t length = strlen((char *)path), end = strlen(file);
    int is_same = length > end && strcmp((char *)path + length - end, file) == 0;
    if (!is_same)
        printf("%s is %s\n", name, (char *)path);
    if (found)
        FcPatternDestroy(found);
    FcPatternDestroy(wanted);
    return is_same;
}

static void test_names(void) {
    CHECK(FcGetVersion() == FC_VERSION);
    CHECK(FcInit());
    CHECK(finds("monospace", "/JetBrainsMono-Regular.ttf"));
    CHECK(finds("mono:bold", "/JetBrainsMono-Bold.ttf"));
    CHECK(finds("Courier New:italic", "/JetBrainsMono-Italic.ttf"));
    CHECK(finds("sans", "/Inter-Regular.otf"));
    CHECK(finds("sans-serif:bold:italic", "/Inter-BoldItalic.otf"));
    CHECK(finds("system-ui", "/Inter-Regular.otf"));
    CHECK(finds("No such font", "/Inter-Regular.otf"));
}

/* What a terminal needs: every character is as wide, and lines and arrows are there. */
static void test_terminal(cairo_t *cairo) {
    static const FT_ULong needed[] = {'A', 0xe9, 0x2014, 0x2026, 0x2190, 0x2192, 0x2500,
                                      0x2502, 0x250c, 0x253c, 0x2588, 0x2591};
    cairo_select_font_face(cairo, "monospace", CAIRO_FONT_SLANT_NORMAL,
                           CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cairo, 15);
    cairo_font_extents_t font;
    cairo_font_extents(cairo, &font);
    CHECK(font.max_x_advance == 9);
    CHECK(font.height >= 15 && font.height < 24);
    static const char *const letters[] = {"i", "W", "\xe2\x94\x80", "\xe2\x86\x92"};
    for (int i = 0; i < 4; i++) {
        cairo_text_extents_t letter;
        cairo_text_extents(cairo, letters[i], &letter);
        CHECK(letter.x_advance == font.max_x_advance);
    }
    cairo_scaled_font_t *scaled = cairo_get_scaled_font(cairo);
    CHECK(cairo_scaled_font_get_type(scaled) == CAIRO_FONT_TYPE_FT);
    FT_Face face = cairo_ft_scaled_font_lock_face(scaled);
    CHECK(face && strcmp(face->family_name, "JetBrains Mono") == 0);
    if (face)
        for (size_t i = 0; i < sizeof needed / sizeof *needed; i++)
            CHECK(FT_Get_Char_Index(face, needed[i]) != 0);
    cairo_ft_scaled_font_unlock_face(scaled);
}

/* HarfBuzz moves letters closer together, and picks other ones where they meet. */
static void test_shaping(cairo_t *cairo) {
    cairo_select_font_face(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL,
                           CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cairo, 40);
    cairo_scaled_font_t *scaled = cairo_get_scaled_font(cairo);
    FT_Face face = cairo_ft_scaled_font_lock_face(scaled);
    CHECK(face != NULL);
    if (!face)
        return;
    hb_font_t *font = hb_ft_font_create_referenced(face);
    static const char *const texts[] = {"AVATAR", "a->b", "\xc3\xa9" "e\xcc\x81", "\xd8\xa7"};
    uint32_t hash = 2166136261u;
    for (int i = 0; i < 4; i++) {
        hb_buffer_t *buffer = hb_buffer_create();
        hb_buffer_add_utf8(buffer, texts[i], -1, 0, -1);
        hb_buffer_guess_segment_properties(buffer);
        hb_shape(font, buffer, NULL, 0);
        unsigned count;
        hb_glyph_info_t *letters = hb_buffer_get_glyph_infos(buffer, &count);
        hb_glyph_position_t *places = hb_buffer_get_glyph_positions(buffer, &count);
        if (i == 0) {
            CHECK(count == 6 && letters[0].codepoint == letters[2].codepoint);
            int alone = hb_font_get_glyph_h_advance(font, letters[0].codepoint);
            CHECK(places[0].x_advance < alone);
        }
        /* An accent of its own becomes part of the letter. */
        if (i == 2)
            CHECK(count == 2 && letters[0].codepoint == letters[1].codepoint);
        for (unsigned j = 0; j < count; j++)
            hash = ((hash ^ letters[j].codepoint) * 16777619u ^ (uint32_t)places[j].x_advance) *
                   16777619u;
        hb_buffer_destroy(buffer);
    }
    printf("shaping %08x\n", hash);
    hb_font_destroy(font);
    cairo_ft_scaled_font_unlock_face(scaled);
}

static void write(cairo_t *cairo, const char *family, int slant, int weight, int y) {
    cairo_select_font_face(cairo, family, slant, weight);
    cairo_set_font_size(cairo, 15);
    cairo_move_to(cairo, 6, y);
    cairo_show_text(cairo, "Minux \xe2\x80\x94 {fi} \xc3\xa9 0123 gjpq \xe2\x86\x92");
}

int test_fonts(void) {
    CHECK(XML_ExpatVersionInfo().major == XML_MAJOR_VERSION);
    test_names();

    cairo_surface_t *surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, WIDTH, HEIGHT);
    cairo_t *cairo = cairo_create(surface);
    test_terminal(cairo);
    test_shaping(cairo);
    cairo_set_source_rgb(cairo, 0.1, 0.1, 0.12);
    cairo_paint(cairo);
    cairo_set_source_rgb(cairo, 0.95, 0.95, 0.95);
    write(cairo, "monospace", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL, 25);
    write(cairo, "monospace", CAIRO_FONT_SLANT_ITALIC, CAIRO_FONT_WEIGHT_BOLD, 50);
    write(cairo, "sans-serif", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL, 75);
    write(cairo, "sans-serif", CAIRO_FONT_SLANT_ITALIC, CAIRO_FONT_WEIGHT_BOLD, 100);
    CHECK(cairo_status(cairo) == CAIRO_STATUS_SUCCESS);
    cairo_destroy(cairo);
    cairo_surface_flush(surface);

    const unsigned char *data = cairo_image_surface_get_data(surface);
    uint32_t hash = 2166136261u;
    for (int y = 0; y < HEIGHT; y++)
        for (int x = 0; x < WIDTH * 4; x++)
            hash = (hash ^ data[y * cairo_image_surface_get_stride(surface) + x]) * 16777619u;
    printf("fonts %08x\n", hash);
#ifdef PICTURE
    cairo_surface_write_to_png(surface, PICTURE);
#endif
    cairo_surface_destroy(surface);
    cairo_debug_reset_static_data();
    FcFini();
    return failures;
}
