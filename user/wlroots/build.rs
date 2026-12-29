use build_c::{Library, export_headers};
use std::fs;

/// The same files as in `meson.build` of wlroots, without what needs Vulkan,
/// Linux or X11.
const FILES: &[(&str, &[&str])] = &[
    (
        "backend",
        &[
            "backend",
            "headless/backend",
            "headless/output",
            "multi/backend",
        ],
    ),
    (
        "render",
        &[
            "color",
            "color_fallback",
            "dmabuf",
            "dmabuf_fallback",
            "drm_format_set",
            "drm_syncobj_merger",
            "drm_syncobj",
            "egl",
            "pass",
            "pixel_format",
            "swapchain",
            "wlr_renderer",
            "wlr_texture",
        ],
    ),
    ("render/allocator", &["allocator", "drm_dumb", "gbm", "shm"]),
    (
        "render/gles2",
        &["pass", "pixel_format", "renderer", "texture"],
    ),
    ("render/pixman", &["pass", "pixel_format", "renderer"]),
    (
        "types",
        &[
            "data_device/wlr_data_device",
            "data_device/wlr_data_offer",
            "data_device/wlr_data_source",
            "data_device/wlr_drag",
            "ext_image_capture_source_v1/base",
            "ext_image_capture_source_v1/output",
            "ext_image_capture_source_v1/foreign_toplevel",
            "ext_image_capture_source_v1/scene",
            "output/cursor",
            "output/output",
            "output/render",
            "output/state",
            "output/swapchain",
            "scene/drag_icon",
            "scene/subsurface_tree",
            "scene/surface",
            "scene/wlr_scene",
            "scene/output_layout",
            "scene/xdg_shell",
            "scene/layer_shell_v1",
            "seat/wlr_seat_keyboard",
            "seat/wlr_seat_pointer",
            "seat/wlr_seat_touch",
            "seat/wlr_seat",
            "tablet_v2/wlr_tablet_v2_pad",
            "tablet_v2/wlr_tablet_v2_tablet",
            "tablet_v2/wlr_tablet_v2_tool",
            "tablet_v2/wlr_tablet_v2",
            "xdg_shell/wlr_xdg_popup",
            "xdg_shell/wlr_xdg_positioner",
            "xdg_shell/wlr_xdg_shell",
            "xdg_shell/wlr_xdg_surface",
            "xdg_shell/wlr_xdg_toplevel",
            "buffer/buffer",
            "buffer/client",
            "buffer/dmabuf",
            "buffer/readonly_data",
            "buffer/resource",
            "wlr_alpha_modifier_v1",
            "wlr_color_management_v1",
            "wlr_color_representation_v1",
            "wlr_compositor",
            "wlr_content_type_v1",
            "wlr_cursor",
            "wlr_cursor_shape_v1",
            "wlr_damage_ring",
            "wlr_data_control_v1",
            "wlr_drm",
            "wlr_export_dmabuf_v1",
            "wlr_ext_data_control_v1",
            "wlr_ext_foreign_toplevel_list_v1",
            "wlr_ext_image_copy_capture_v1",
            "wlr_ext_workspace_v1",
            "wlr_fixes",
            "wlr_foreign_toplevel_management_v1",
            "wlr_fractional_scale_v1",
            "wlr_gamma_control_v1",
            "wlr_idle_inhibit_v1",
            "wlr_idle_notify_v1",
            "wlr_input_device",
            "wlr_input_method_v2",
            "wlr_keyboard",
            "wlr_keyboard_group",
            "wlr_keyboard_shortcuts_inhibit_v1",
            "wlr_layer_shell_v1",
            "wlr_linux_dmabuf_v1",
            "wlr_linux_drm_syncobj_v1",
            "wlr_output_layer",
            "wlr_output_layout",
            "wlr_output_management_v1",
            "wlr_output_power_management_v1",
            "wlr_output_swapchain_manager",
            "wlr_pointer_constraints_v1",
            "wlr_pointer_gestures_v1",
            "wlr_pointer",
            "wlr_presentation_time",
            "wlr_primary_selection_v1",
            "wlr_primary_selection",
            "wlr_region",
            "wlr_relative_pointer_v1",
            "wlr_screencopy_v1",
            "wlr_security_context_v1",
            "wlr_server_decoration",
            "wlr_session_lock_v1",
            "wlr_shm",
            "wlr_single_pixel_buffer_v1",
            "wlr_subcompositor",
            "wlr_switch",
            "wlr_tablet_pad",
            "wlr_tablet_tool",
            "wlr_tearing_control_v1",
            "wlr_text_input_v3",
            "wlr_touch",
            "wlr_transient_seat_v1",
            "wlr_viewporter",
            "wlr_virtual_keyboard_v1",
            "wlr_virtual_pointer_v1",
            "wlr_xcursor_manager",
            "wlr_xdg_activation_v1",
            "wlr_xdg_decoration_v1",
            "wlr_xdg_dialog_v1",
            "wlr_xdg_foreign_v1",
            "wlr_xdg_foreign_v2",
            "wlr_xdg_foreign_registry",
            "wlr_xdg_output_v1",
            "wlr_xdg_system_bell_v1",
            "wlr_xdg_toplevel_icon_v1",
            "wlr_xdg_toplevel_tag_v1",
        ],
    ),
    (
        "util",
        &[
            "addon",
            "array",
            "box",
            "env",
            "fd",
            "global",
            "log",
            "matrix",
            "mem",
            "rect_union",
            "region",
            "set",
            "shm",
            "time",
            "token",
            "transform",
            "utf8",
            "version",
        ],
    ),
    ("xcursor", &["wlr_xcursor", "xcursor"]),
];

fn main() {
    let headers = ["source/include", "config", "config/generated", "other"];
    export_headers(&headers);
    let mut library = Library::new()
        .flag("-DWLR_USE_UNSTABLE")
        .flag("-DWLR_PRIVATE=")
        .flag("-DWLR_LITTLE_ENDIAN=1")
        .flag("-DWLR_BIG_ENDIAN=0")
        .flag("-D_WLR_REL_SRC_DIR=\"\"")
        .include("config/private")
        .include("config/generated/gles2");
    for dir in headers {
        library = library.include(dir);
    }
    library = library
        .uses("drm")
        .uses("mesa")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .file("src/backend.c");
    for (dir, files) in FILES {
        for file in *files {
            // The one in `src/backend.c` takes its place.
            let flags: &[&str] = match (*dir, *file) {
                ("backend", "backend") => &["-Dwlr_backend_autocreate=wlr_backend_guess"],
                _ => &[],
            };
            library = library.file_with(format!("source/{dir}/{file}.c"), flags);
        }
    }
    let mut generated: Vec<_> = fs::read_dir("config/generated")
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "c"))
        .collect();
    generated.sort();
    for file in generated {
        library = library.file(file);
    }
    library.compile("wlroots");
}
