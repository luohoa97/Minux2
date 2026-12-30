include!("../embed.rs");

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    println!("cargo:rerun-if-changed=../embed.rs");
    embed(&[
        "names",
        "memory",
        "serial",
        "adder",
        "demo",
        "greeter",
        "home-demo",
        "display",
        "keyboard",
        "easton",
        "files",
        "disk",
        "terminal",
        "netcard",
        "tpm",
        "net",
        "soundcard",
        "gpu",
        "sound",
        "updates",
    ]);
}
