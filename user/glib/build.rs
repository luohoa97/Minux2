use build_c::{Library, export_headers};

/// The same files as in GLib's own `meson.build`, without regular expressions, which need
/// PCRE2.
const GLIB: &[&str] = &[
    "deprecated/gallocator",
    "deprecated/gcache",
    "deprecated/gcompletion",
    "deprecated/grel",
    "deprecated/gthread-deprecated",
    "garcbox",
    "garray",
    "gasyncqueue",
    "gatomic",
    "gbacktrace",
    "gbase64",
    "gbitlock",
    "gbookmarkfile",
    "gbytes",
    "gcharset",
    "gchecksum",
    "gconvert",
    "gdataset",
    "gdate",
    "gdatetime",
    "gdatetime-private",
    "gdir",
    "genviron",
    "gerror",
    "gfileutils",
    "ggettext",
    "ghash",
    "ghmac",
    "ghook",
    "ghostutils",
    "giochannel",
    "gkeyfile",
    "glib-init",
    "glib-private",
    "glist",
    "gmain",
    "gmappedfile",
    "gmarkup",
    "gmem",
    "gmessages",
    "gnode",
    "goption",
    "gpathbuf",
    "gpattern",
    "gpoll",
    "gprimes",
    "gqsort",
    "gquark",
    "gqueue",
    "grand",
    "grcbox",
    "grefcount",
    "grefstring",
    "gscanner",
    "gsequence",
    "gshell",
    "gslice",
    "gslist",
    "gspawn",
    "gstdio",
    "gstrfuncs",
    "gstring",
    "gstringchunk",
    "gstrvbuilder",
    "gtestutils",
    "gthread",
    "gthreadpool",
    "gtimer",
    "gtimezone",
    "gtrace",
    "gtranslit",
    "gtrashstack",
    "gtree",
    "guniprop",
    "gutf8",
    "gunibreak",
    "gunicollate",
    "gunidecomp",
    "guri",
    "gutils",
    "guuid",
    "gvariant",
    "gvariant-core",
    "gvariant-parser",
    "gvariant-serialiser",
    "gvarianttypeinfo",
    "gvarianttype",
    "gversion",
    "gwakeup",
    "gprint",
    "gprintf",
    "giounix",
    "gthread-posix",
    "gspawn-posix",
];
const GOBJECT: &[&str] = &[
    "gatomicarray",
    "gbinding",
    "gbindinggroup",
    "gboxed",
    "gclosure",
    "genums",
    "gmarshal",
    "gobject",
    "gparam",
    "gparamspecs",
    "gsignal",
    "gsignalgroup",
    "gsourceclosure",
    "gtype",
    "gtypemodule",
    "gtypeplugin",
    "gvalue",
    "gvaluearray",
    "gvaluetransform",
    "gvaluetypes",
];
/// Only what Pango needs so far.
const GIO: &[&str] = &["glistmodel"];

fn main() {
    let headers = [
        "source",
        "source/glib",
        "source/gmodule",
        "config",
        "config/glib",
        "config/gmodule",
        "config/gobject",
    ];
    export_headers(&headers);
    let mut library = Library::new()
        // The host's compiler thinks that it's for Linux.
        .flag("-U__linux__")
        .flag("-DG_DISABLE_CAST_CHECKS")
        .flag("-DLIBDIR=\"/usr/lib\"");
    for dir in headers {
        library = library.include(dir);
    }
    library = library
        .include("source/gobject")
        .include("config/gio")
        .include("source/gio");
    library = library.file_with(
        "source/glib/libcharset/localcharset.c",
        // It reads a file that Minux doesn't have, so this is never used.
        &["-DGLIB_COMPILATION", "-Dfscanf(...)=0"],
    );
    for (dir, files, flags) in [
        (
            "glib",
            GLIB,
            ["-DG_LOG_DOMAIN=\"GLib\"", "-DGLIB_COMPILATION"],
        ),
        (
            "gobject",
            GOBJECT,
            ["-DG_LOG_DOMAIN=\"GLib-GObject\"", "-DGOBJECT_COMPILATION"],
        ),
        (
            "gio",
            GIO,
            ["-DG_LOG_DOMAIN=\"GLib-GIO\"", "-DGIO_COMPILATION"],
        ),
    ] {
        for file in files {
            library = library.file_with(format!("source/{dir}/{file}.c"), &flags);
        }
    }
    library
        .file("src/regex.c")
        // What it does on GNU's Hurd, where a file can't be asked for its name either.
        .file_with(
            "source/glib/glib-unix.c",
            &["-DG_LOG_DOMAIN=\"GLib\"", "-DGLIB_COMPILATION", "-D__GNU__"],
        )
        .file_with(
            "config/gobject/glib-enumtypes.c",
            &["-DGOBJECT_COMPILATION"],
        )
        .compile("glib");
}
