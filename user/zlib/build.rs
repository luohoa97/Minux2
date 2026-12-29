use build_c::{Library, export_headers};

/// Without the parts for `.gz` files, which nothing needs yet.
const FILES: &[&str] = &[
    "adler32", "compress", "crc32", "deflate", "inffast", "inflate", "inftrees", "trees",
    "uncompr", "zutil",
];

fn main() {
    export_headers(&["source"]);
    let mut library = Library::new().flag("-DHAVE_UNISTD_H").include("source");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    library.compile("z");
}
