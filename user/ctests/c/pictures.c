/* Draws with Pixman, and prints a checksum of each picture. Pixman promises the same
 * pixels on every computer, so `xtask` compares them with what Linux gets. */

#include "tests.h"

#include <pixman.h>
#include <stdint.h>
#include <stdlib.h>

#define SIZE 64

static uint32_t pixels[SIZE * SIZE], others[SIZE * SIZE], mask_pixels[SIZE * SIZE];

static uint32_t checksum(void) {
    uint32_t hash = 2166136261u;
    for (int i = 0; i < SIZE * SIZE; i++)
        for (int byte = 0; byte < 4; byte++)
            hash = (hash ^ (pixels[i] >> 8 * byte & 0xff)) * 16777619u;
    return hash;
}

/* The same numbers everywhere. */
static uint32_t next_random(void) {
    static uint32_t state = 1;
    state ^= state << 13;
    state ^= state >> 17;
    return state ^= state << 5;
}

static void fill_random(uint32_t *picture) {
    for (int i = 0; i < SIZE * SIZE; i++) {
        /* Colors can't be more than alpha. */
        uint32_t alpha = next_random() >> 24, color = next_random();
        uint32_t red = (color & 0xff) * alpha / 255;
        uint32_t green = (color >> 8 & 0xff) * alpha / 255;
        uint32_t blue = (color >> 16 & 0xff) * alpha / 255;
        picture[i] = alpha << 24 | red << 16 | green << 8 | blue;
    }
}

static pixman_image_t *image(pixman_format_code_t format, uint32_t *bits) {
    pixman_image_t *new = pixman_image_create_bits(format, SIZE, SIZE, bits, SIZE * 4);
    CHECK(new != NULL);
    return new;
}

static void composite(pixman_op_t op, pixman_image_t *from, pixman_image_t *mask,
                      pixman_image_t *to) {
    pixman_image_composite32(op, from, mask, to, 0, 0, 0, 0, 0, 0, SIZE, SIZE);
}

static void test_operators(void) {
    static const pixman_format_code_t formats[] = {PIXMAN_a8r8g8b8, PIXMAN_x8r8g8b8,
                                                   PIXMAN_a8b8g8r8, PIXMAN_r5g6b5, PIXMAN_a8,
                                                   PIXMAN_a2r10g10b10};
    uint32_t all = 0;
    for (size_t f = 0; f < sizeof formats / sizeof *formats; f++) {
        for (int op = PIXMAN_OP_CLEAR; op <= PIXMAN_OP_HSL_LUMINOSITY; op++) {
            if (op > PIXMAN_OP_SATURATE && op < PIXMAN_OP_MULTIPLY)
                continue;
            fill_random(pixels);
            pixman_image_t *from = image(formats[f], others);
            pixman_image_t *mask = op % 2 ? image(PIXMAN_a8, mask_pixels) : NULL;
            pixman_image_t *to = image(PIXMAN_a8r8g8b8, pixels);
            composite(op, from, mask, to);
            all = all * 31 + checksum();
            pixman_image_unref(from);
            pixman_image_unref(to);
            if (mask)
                pixman_image_unref(mask);
        }
    }
    printf("operators %08x\n", all);
}

static void test_transforms(void) {
    static const pixman_filter_t filters[] = {PIXMAN_FILTER_NEAREST, PIXMAN_FILTER_BILINEAR};
    static const pixman_repeat_t repeats[] = {PIXMAN_REPEAT_NONE, PIXMAN_REPEAT_NORMAL,
                                              PIXMAN_REPEAT_PAD, PIXMAN_REPEAT_REFLECT};
    uint32_t all = 0;
    for (int f = 0; f < 2; f++) {
        for (int r = 0; r < 4; r++) {
            pixman_transform_t transform;
            pixman_transform_init_rotate(&transform, pixman_double_to_fixed(0.8),
                                         pixman_double_to_fixed(0.6));
            pixman_transform_scale(&transform, NULL, pixman_double_to_fixed(1.5),
                                   pixman_double_to_fixed(0.75));
            fill_random(pixels);
            pixman_image_t *from = image(PIXMAN_a8r8g8b8, others);
            pixman_image_t *to = image(PIXMAN_x8r8g8b8, pixels);
            CHECK(pixman_image_set_transform(from, &transform));
            CHECK(pixman_image_set_filter(from, filters[f], NULL, 0));
            pixman_image_set_repeat(from, repeats[r]);
            composite(PIXMAN_OP_OVER, from, NULL, to);
            all = all * 31 + checksum();
            pixman_image_unref(from);
            pixman_image_unref(to);
        }
    }
    printf("transforms %08x\n", all);
}

static void test_gradients(void) {
    const pixman_gradient_stop_t stops[] = {
        {pixman_int_to_fixed(0), {0xffff, 0, 0, 0xffff}},
        {pixman_double_to_fixed(0.5), {0, 0x8000, 0, 0x8000}},
        {pixman_int_to_fixed(1), {0, 0, 0xffff, 0xffff}},
    };
    const pixman_point_fixed_t start = {0, 0},
                               end = {pixman_int_to_fixed(SIZE), pixman_int_to_fixed(SIZE)},
                               center = {end.x / 2, end.y / 2};
    pixman_image_t *gradients[] = {
        pixman_image_create_linear_gradient(&start, &end, stops, 3),
        pixman_image_create_radial_gradient(&center, &center, pixman_int_to_fixed(2),
                                            pixman_int_to_fixed(30), stops, 3),
        pixman_image_create_conical_gradient(&center, pixman_int_to_fixed(30), stops, 3),
    };
    static const char *const names[] = {"linear", "radial", "conical"};
    for (int i = 0; i < 3; i++) {
        CHECK(gradients[i] != NULL);
        memset(pixels, 0xff, sizeof pixels);
        pixman_image_t *to = image(PIXMAN_a8r8g8b8, pixels);
        composite(PIXMAN_OP_OVER, gradients[i], NULL, to);
        printf("%s %08x\n", names[i], checksum());
        pixman_image_unref(to);
        pixman_image_unref(gradients[i]);
    }
}

static void test_shapes(void) {
    const pixman_color_t color = {0x4000, 0x2000, 0x6000, 0x8000};
    pixman_image_t *ink = pixman_image_create_solid_fill(&color);
    memset(pixels, 0, sizeof pixels);
    pixman_image_t *to = image(PIXMAN_a8r8g8b8, pixels);
    const pixman_triangle_t triangle = {{pixman_int_to_fixed(5), pixman_int_to_fixed(5)},
                                        {pixman_int_to_fixed(60), pixman_int_to_fixed(20)},
                                        {pixman_int_to_fixed(20), pixman_int_to_fixed(60)}};
    pixman_composite_triangles(PIXMAN_OP_OVER, ink, to, PIXMAN_a8, 0, 0, 0, 0, 1, &triangle);

    /* A frame that is drawn only where it is allowed. */
    pixman_region32_t outside, inside, frame;
    pixman_region32_init_rect(&outside, 2, 2, 50, 50);
    pixman_region32_init_rect(&inside, 10, 10, 30, 30);
    pixman_region32_init(&frame);
    CHECK(pixman_region32_subtract(&frame, &outside, &inside));
    int count;
    pixman_region32_rectangles(&frame, &count);
    CHECK(count == 4);
    CHECK(pixman_region32_contains_point(&frame, 5, 5, NULL));
    CHECK(!pixman_region32_contains_point(&frame, 20, 20, NULL));
    CHECK(pixman_image_set_clip_region32(to, &frame));
    composite(PIXMAN_OP_OVER, ink, NULL, to);
    /* Half see-through, once, twice, and not at all. */
    CHECK(pixels[3 * SIZE + 3] == 0x80402060);
    CHECK(pixels[8 * SIZE + 10] == 0xc0603090 || pixels[8 * SIZE + 10] == 0xbf5f3090);
    CHECK(pixels[63 * SIZE + 63] == 0);
    printf("shapes %08x\n", checksum());
    pixman_region32_fini(&outside);
    pixman_region32_fini(&inside);
    pixman_region32_fini(&frame);
    pixman_image_unref(to);
    pixman_image_unref(ink);
}

int test_pictures(void) {
    CHECK(pixman_version() == PIXMAN_VERSION);
    fill_random(others);
    fill_random(mask_pixels);
    test_operators();
    test_transforms();
    test_gradients();
    test_shapes();
    return failures;
}
