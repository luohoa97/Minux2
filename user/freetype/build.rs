use build_c::{Library, export_headers};

/// The base, and every module in `config/minux-modules.h`. Most of these include the
/// other files of their directory.
const FILES: &[&str] = &[
    "autofit/autofit",
    "base/ftbase",
    "base/ftbbox",
    "base/ftbdf",
    "base/ftbitmap",
    "base/ftcid",
    "base/ftdebug",
    "base/ftfstype",
    "base/ftgasp",
    "base/ftglyph",
    "base/ftgxval",
    "base/ftinit",
    "base/ftmm",
    "base/ftotval",
    "base/ftpatent",
    "base/ftpfr",
    "base/ftstroke",
    "base/ftsynth",
    "base/ftsystem",
    "base/fttype1",
    "base/ftwinfnt",
    "bdf/bdf",
    "cache/ftcache",
    "cff/cff",
    "cid/type1cid",
    "gzip/ftgzip",
    "lzw/ftlzw",
    "pcf/pcf",
    "pfr/pfr",
    "psaux/psaux",
    "pshinter/pshinter",
    "psnames/psnames",
    "raster/raster",
    "sdf/sdf",
    "sfnt/sfnt",
    "smooth/smooth",
    "svg/svg",
    "truetype/truetype",
    "type1/type1",
    "type42/type42",
    "winfonts/winfnt",
];

fn main() {
    export_headers(&["source/include"]);
    let mut library = Library::new()
        .flag("-DFT2_BUILD_LIBRARY")
        .flag("-DFT_CONFIG_MODULES_H=<minux-modules.h>")
        // The zlib and libpng that Minux has already.
        .flag("-DFT_CONFIG_OPTION_SYSTEM_ZLIB")
        .flag("-DFT_CONFIG_OPTION_USE_PNG")
        .include("config")
        .include("source/include")
        .uses("zlib")
        .uses("png");
    for file in FILES {
        library = library.file(format!("source/src/{file}.c"));
    }
    library.compile("freetype");
}
