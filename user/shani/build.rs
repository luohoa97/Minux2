use build_c::Library;

fn main() {
    let mut library = Library::new();
    // Tests run on the computer that builds this, where programs can be anywhere in memory.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "none" {
        library = library.flag("-fPIC");
    }
    library.file("src/sha256.c").compile("shani");
}
