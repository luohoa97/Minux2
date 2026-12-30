/* Stands in for libdisplay-info, which reads what a monitor says about itself. The screen
 * here says nothing, so there is never anything to read. */
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

struct di_info;
struct di_edid;
struct di_edid_ext;
struct di_edid_display_descriptor;
struct di_displayid;
struct di_displayid_data_block;

struct di_edid_vendor_product {
	char manufacturer[3];
	uint16_t product;
	uint32_t serial;
	int manufacture_week, manufacture_year, model_year;
};
struct di_edid_screen_size {
	int width_cm, height_cm;
};
struct di_edid_detailed_timing_def {
	int horiz_video, vert_video, horiz_image_mm, vert_image_mm;
};
struct di_edid_misc_features {
	bool preferred_timing_is_native;
};
struct di_edid_chromaticity_coords {
	float red_x, red_y, green_x, green_y, blue_x, blue_y, white_x, white_y;
};
struct di_edid_display_range_limits {
	int min_vert_rate_hz;
};
enum di_edid_display_descriptor_tag {
	DI_EDID_DISPLAY_DESCRIPTOR_PRODUCT_SERIAL = 0xff,
	DI_EDID_DISPLAY_DESCRIPTOR_PRODUCT_NAME = 0xfc,
};
struct di_displayid_display_params {
	int horiz_pixels, vert_pixels;
};
struct di_displayid_type_i_ii_vii_timing {
	bool preferred;
	int horiz_active, vert_active;
};
struct di_chromaticity_cie1931 {
	float x, y;
};
struct di_color_primaries {
	bool has_primaries, has_default_white_point;
	struct di_chromaticity_cie1931 primary[3], default_white;
};
struct di_hdr_static_metadata {
	float desired_content_max_luminance, desired_content_max_frame_avg_luminance, desired_content_min_luminance;
	bool pq;
};
struct di_supported_signal_colorimetry {
	bool bt2020_cycc, bt2020_ycc, bt2020_rgb;
};

#define MINUX_NOTHING(type, name, from) \
	static inline const type *name(const struct from *thing) { return 0; }

static inline struct di_info *di_info_parse_edid(const void *data, size_t size) { return 0; }
static inline void di_info_destroy(struct di_info *info) {}
MINUX_NOTHING(struct di_edid, di_info_get_edid, di_info)
MINUX_NOTHING(struct di_color_primaries, di_info_get_default_color_primaries, di_info)
MINUX_NOTHING(struct di_hdr_static_metadata, di_info_get_hdr_static_metadata, di_info)
MINUX_NOTHING(struct di_supported_signal_colorimetry, di_info_get_supported_signal_colorimetry, di_info)
MINUX_NOTHING(struct di_edid_vendor_product, di_edid_get_vendor_product, di_edid)
MINUX_NOTHING(struct di_edid_screen_size, di_edid_get_screen_size, di_edid)
MINUX_NOTHING(struct di_edid_misc_features, di_edid_get_misc_features, di_edid)
MINUX_NOTHING(struct di_edid_chromaticity_coords, di_edid_get_chromaticity_coords, di_edid)
MINUX_NOTHING(struct di_edid_detailed_timing_def *const, di_edid_get_detailed_timing_defs, di_edid)
MINUX_NOTHING(struct di_edid_display_descriptor *const, di_edid_get_display_descriptors, di_edid)
MINUX_NOTHING(struct di_edid_ext *const, di_edid_get_extensions, di_edid)
MINUX_NOTHING(struct di_edid_display_range_limits, di_edid_display_descriptor_get_range_limits, di_edid_display_descriptor)
MINUX_NOTHING(char, di_edid_display_descriptor_get_string, di_edid_display_descriptor)
static inline enum di_edid_display_descriptor_tag di_edid_display_descriptor_get_tag(const struct di_edid_display_descriptor *thing) { return DI_EDID_DISPLAY_DESCRIPTOR_PRODUCT_NAME; }
MINUX_NOTHING(struct di_displayid, di_edid_ext_get_displayid, di_edid_ext)
MINUX_NOTHING(struct di_displayid_data_block *const, di_displayid_get_data_blocks, di_displayid)
MINUX_NOTHING(struct di_displayid_display_params, di_displayid_data_block_get_display_params, di_displayid_data_block)
MINUX_NOTHING(struct di_displayid_type_i_ii_vii_timing *const, di_displayid_data_block_get_type_i_timings, di_displayid_data_block)
MINUX_NOTHING(struct di_displayid_type_i_ii_vii_timing *const, di_displayid_data_block_get_type_ii_timings, di_displayid_data_block)
