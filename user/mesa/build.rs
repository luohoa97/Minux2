use build_c::Library;
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// What is ours, and a file of Mesa's that has the flags for it.
const OURS: &[(&str, Option<&str>)] = &[
    ("src/backend.c", Some(BACKEND)),
    ("src/readback.c", Some(TARGET)),
    ("src/runtime.cpp", None),
];
const BACKEND: &str = "source/src/gbm/main/backend.c";
const TARGET: &str = "source/src/gallium/targets/dri/dri_target.c";

/// More flags for single files, so that they use ours. See there.
const CHANGES: &[(&str, &[&str])] = &[
    (
        BACKEND,
        &[
            "-Dloader_open_driver_lib=mesa_open_backend",
            "-Ddlsym=mesa_find_in_backend",
            "-Ddlclose=mesa_close_backend",
        ],
    ),
    (TARGET, &["-DGALLIUM_SOFTPIPE"]),
];

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    unpack(&here.join("generated.tar.xz"), &out);
    let headers = ["source/include", "source/src/gbm/main"].map(|name| here.join(name));
    let headers = env::join_paths(headers).unwrap();
    println!("cargo:include={}", headers.to_str().unwrap());

    let place = |name: &str| match name.starts_with("generated/") {
        true => out.join(name),
        false => here.join(name),
    };
    let mut library = Library::new()
        // Before all headers, see there.
        .flag("-include")
        .flag(here.join("src/minux.h").to_str().unwrap())
        .include("src")
        .uses("drm")
        .uses("wayland");
    println!("cargo:rerun-if-changed=files.txt");
    let list = fs::read_to_string(here.join("files.txt")).unwrap();
    let mut flags: Vec<String> = Vec::new();
    let mut had_file = false;
    let mut by_file = HashMap::new();
    for line in list.lines() {
        if let Some(file) = line.strip_prefix("  ") {
            by_file.insert(file, flags.clone());
            let changes = CHANGES.iter().filter(|(changed, _)| *changed == file);
            let changes = changes.flat_map(|(_, changes)| *changes).copied();
            let flags = flags.iter().map(String::as_str);
            let mut flags: Vec<_> = flags.chain(changes).collect();
            if file.ends_with(".cpp") {
                // Programs in Rust have no C++ library. `runtime.cpp` has the rest.
                flags.extend(["-fno-exceptions", "-fno-rtti"]);
            }
            library = library.file_with(place(file), &flags);
            had_file = true;
            continue;
        }
        if had_file {
            flags.clear();
            had_file = false;
        }
        flags.push(match line.strip_prefix("-I") {
            Some(directory) => format!("-I{}", place(directory).display()),
            None => line.into(),
        });
    }
    for (file, like) in OURS {
        let flags = like.map(|like| &by_file[like]).into_iter().flatten();
        let flags: Vec<_> = flags.map(String::as_str).collect();
        library = library.file_with(file, &flags);
    }
    library.compile("mesa");
}

/// The files keep their times, so Cargo doesn't take them for new ones.
fn unpack(archive: &Path, to: &Path) {
    println!("cargo:rerun-if-changed={}", archive.display());
    // Files from an older one would be found too.
    let _ = fs::remove_dir_all(to.join("generated"));
    let mut tar = Command::new("tar");
    let status = tar.arg("-xJf").arg(archive).arg("-C").arg(to).status();
    assert!(status.unwrap().success(), "can't unpack Mesa's tables");
}
