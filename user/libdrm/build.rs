use build_c::{Library, export_headers};

/// Linux has directories about devices, which these read. `devices.c` has others in their
/// place.
const REPLACED: &[&str] = &[
    "drmGetDevice",
    "drmGetDevice2",
    "drmGetDeviceFromDevId",
    "drmGetDeviceNameFromFd",
    "drmGetDeviceNameFromFd2",
    "drmGetDevices",
    "drmGetDevices2",
    "drmGetNodeTypeFromDevId",
    "drmGetNodeTypeFromFd",
    "drmGetPrimaryDeviceNameFromFd",
    "drmGetRenderDeviceNameFromFd",
];

fn main() {
    export_headers(&["source", "source/include/drm"]);
    let renames = REPLACED.iter().map(|name| format!("-D{name}=linux_{name}"));
    let renames: Vec<_> = renames.collect();
    let renames: Vec<_> = renames.iter().map(String::as_str).collect();
    Library::new()
        .flag("-D_GNU_SOURCE")
        .flag("-DHAVE_VISIBILITY=1")
        .flag("-DHAVE_LIBDRM_ATOMIC_PRIMITIVES=1")
        .flag("-DMAJOR_IN_SYSMACROS=1")
        .flag("-DHAVE_SYS_SYSCTL_H=0")
        .include("source")
        .include("source/include/drm")
        .include("generated")
        .file_with("source/xf86drm.c", &renames)
        .file("source/xf86drmHash.c")
        .file("source/xf86drmMode.c")
        .file("source/xf86drmRandom.c")
        .file("src/devices.c")
        .compile("drm");
}
