/* What a monitor says about itself. Minux doesn't ask it, so there is never a
 * `struct di_info`, and nothing calls these. */

#pragma once

#include <stdbool.h>
#include <stddef.h>

struct di_info;

struct di_chromaticity_cie1931 {
    float x, y;
};

struct di_color_primaries {
    bool has_primaries, has_default_white_point;
    struct di_chromaticity_cie1931 primary[3], default_white;
};

struct di_hdr_static_metadata {
    float desired_content_max_luminance;
    float desired_content_max_frame_avg_luminance;
    float desired_content_min_luminance;
};

static inline float di_info_get_default_gamma(const struct di_info *info) { return 0; }

static inline const struct di_color_primaries *
di_info_get_default_color_primaries(const struct di_info *info) {
    return NULL;
}

static inline const struct di_hdr_static_metadata *
di_info_get_hdr_static_metadata(const struct di_info *info) {
    return NULL;
}
