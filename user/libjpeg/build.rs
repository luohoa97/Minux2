use build_c::{Library, export_headers};
use std::{env, fs};

fn main() {
    // `config` has the settings that its own build picks. Without assembly.
    export_headers(&["source/src", "config"]);
    let mut library = Library::new().include("config").include("source/src");
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    for part in ["source/src", "source/src/wrapper"] {
        println!("cargo:rerun-if-changed={dir}/{part}");
        for file in fs::read_dir(format!("{dir}/{part}")).unwrap() {
            let name = file.unwrap().file_name().into_string().unwrap();
            // Those others only include, some of them once for each number of bits.
            let included = |name: &str| {
                let first = name.trim_end_matches(".c");
                PARTS.contains(&first)
                    || fs::exists(format!("{dir}/source/src/wrapper/{first}-8.c")).unwrap()
            };
            if name.ends_with(".c") && !included(&name) {
                library = library.file(format!("{part}/{name}"));
            }
        }
    }
    library.compile("jpeg");
}

const PARTS: &[&str] = &[
    "jccolext", "jdcolext", "jdcol565", "jdmrgext", "jdmrg565", "jstdhuff",
];
