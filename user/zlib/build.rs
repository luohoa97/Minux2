use build_c::{Library, export_headers};

const FILES: &[&str] = &[
    "adler32", "compress", "crc32", "deflate", "gzclose", "gzlib", "gzread", "gzwrite", "inffast",
    "inflate", "inftrees", "trees", "uncompr", "zutil",
];

fn main() {
    export_headers(&["source"]);
    let mut library = Library::new().flag("-DHAVE_UNISTD_H").include("source");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    library.compile("z");
}
