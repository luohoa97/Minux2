fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    embed(&[
        "names", "serial", "adder", "demo", "greeter", "display", "keyboard",
    ]);
}

/// Tells the source where to find programs to include. `cargo xtask` builds them
/// first. Empty files stand in for any that are missing.
fn embed(programs: &[&str]) {
    println!("cargo:rerun-if-env-changed=MINUX_PROGRAMS");
    let built = std::env::var("MINUX_PROGRAMS");
    for program in programs {
        let path = match &built {
            Ok(dir) if std::fs::exists(format!("{dir}/{program}")).unwrap() => {
                format!("{dir}/{program}")
            }
            _ => {
                let path = format!("{}/{program}", std::env::var("OUT_DIR").unwrap());
                std::fs::write(&path, "").unwrap();
                path
            }
        };
        println!("cargo:rerun-if-changed={path}");
        println!("cargo:rustc-env=PROGRAM_{}={path}", program.to_uppercase());
    }
}
