use build_c::{Library, export_headers};

fn main() {
    export_headers(&["source"]);
    Library::new()
        .include("config")
        .include("source")
        .file("source/random_getentropy.c")
        .file("source/xcs.c")
        .file("source/xmlparse.c")
        .file("source/xmlrole.c")
        .file("source/xmltok.c")
        .compile("expat");
}
