//! The C libraries that Cargo builds for our own programs, for a sysroot. So programs that
//! CMake or Meson build can use them too.

use crate::{Result, TARGET, check, root, sysroot};
use build_c::clang::tool;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

struct Library {
    /// The crate, and its directory in `user/`.
    name: &'static str,
    /// What comes after `lib` in the name of the archive.
    archive: &'static str,
    /// What pkg-config calls it. Some are several libraries elsewhere.
    packages: &'static [&'static str],
    version: &'static str,
    /// The packages whose functions or headers it uses.
    needs: &'static str,
    /// Where programs look for its headers, in `include/`.
    directory: &'static str,
    /// Where the headers are in the crate, and which. A `*` stands for anything.
    headers: &'static [(&'static str, &'static [&'static str])],
}

const LIBRARIES: &[Library] = &[
    Library {
        name: "pixman",
        archive: "pixman",
        packages: &["pixman-1"],
        version: "0.46.4",
        needs: "",
        directory: "pixman-1",
        headers: &[("source", &["pixman.h"]), ("config", &["pixman-version.h"])],
    },
    Library {
        name: "libjpeg",
        archive: "jpeg",
        packages: &["libjpeg"],
        version: "3.2.2",
        needs: "",
        directory: "",
        headers: &[
            ("source/src", &["jpeglib.h", "jmorecfg.h", "jerror.h"]),
            ("config", &["jconfig.h"]),
        ],
    },
    Library {
        name: "zlib",
        archive: "z",
        packages: &["zlib"],
        version: "1.3.1",
        needs: "",
        directory: "",
        headers: &[("source", &["zlib.h", "zconf.h"])],
    },
    Library {
        name: "libpng",
        archive: "png",
        packages: &["libpng"],
        version: "1.6.57",
        needs: "zlib",
        directory: "",
        headers: &[
            ("source", &["png.h", "pngconf.h"]),
            ("config", &["pnglibconf.h"]),
        ],
    },
    Library {
        name: "expat",
        archive: "expat",
        packages: &["expat"],
        version: "2.11.0",
        needs: "",
        directory: "",
        headers: &[("source", &["expat.h", "expat_external.h"])],
    },
    Library {
        name: "freetype",
        archive: "freetype",
        // It counts its versions in another way for this.
        packages: &["freetype2"],
        version: "26.6.20",
        needs: "zlib libpng",
        directory: "freetype2",
        headers: &[
            ("source/include", &["ft2build.h"]),
            ("source/include/freetype", &["*.h"]),
            ("source/include/freetype/config", &["*.h"]),
        ],
    },
    Library {
        name: "fontconfig",
        archive: "fontconfig",
        packages: &["fontconfig"],
        version: "2.17.1",
        needs: "freetype2 expat",
        directory: "",
        headers: &[
            ("source/fontconfig", &["*.h"]),
            ("config/fontconfig", &["*.h"]),
        ],
    },
    Library {
        name: "harfbuzz",
        archive: "harfbuzz",
        packages: &["harfbuzz"],
        version: "12.3.2",
        needs: "freetype2",
        directory: "harfbuzz",
        headers: &[("source", &["hb.h", "hb-*.h"])],
    },
    Library {
        name: "pixman",
        archive: "pixman",
        packages: &["pixman-1"],
        version: "0.46.4",
        needs: "",
        directory: "pixman-1",
        headers: &[("source", &["pixman.h"]), ("config", &["pixman-version.h"])],
    },
    Library {
        name: "cairo",
        archive: "cairo",
        packages: &["cairo"],
        version: "1.18.4",
        needs: "pixman-1 freetype2 fontconfig libpng",
        directory: "cairo",
        headers: &[
            ("source", &["cairo.h", "cairo-*.h"]),
            ("config", &["cairo-features.h"]),
        ],
    },
    Library {
        name: "libwayland",
        archive: "wayland",
        packages: &[
            "wayland-client",
            "wayland-cursor",
            "wayland-server",
            "wayland-egl",
        ],
        version: "1.26.0",
        needs: "",
        directory: "",
        headers: &[
            ("source/src", &["wayland-*.h"]),
            ("source/cursor", &["wayland-cursor.h"]),
            ("source/egl", &["wayland-egl*.h"]),
            ("config/generated", &["wayland-*.h"]),
        ],
    },
    Library {
        name: "dbus",
        archive: "dbus-1",
        packages: &["dbus-1"],
        version: "1.16.4",
        needs: "",
        directory: "dbus-1.0",
        headers: &[
            (
                "source/dbus",
                &[
                    "dbus.h",
                    "dbus-address.h",
                    "dbus-bus.h",
                    "dbus-connection.h",
                    "dbus-errors.h",
                    "dbus-macros.h",
                    "dbus-memory.h",
                    "dbus-message.h",
                    "dbus-misc.h",
                    "dbus-pending-call.h",
                    "dbus-protocol.h",
                    "dbus-server.h",
                    "dbus-shared.h",
                    "dbus-signature.h",
                    "dbus-syntax.h",
                    "dbus-threads.h",
                    "dbus-types.h",
                ],
            ),
            ("config/dbus", &["dbus-arch-deps.h"]),
        ],
    },
    // Only what `tls.h` has. That's enough for a client.
    Library {
        name: "mbedtls",
        archive: "mbedtls",
        packages: &["libtls"],
        version: "4.1.0",
        needs: "",
        directory: "",
        headers: &[("include", &["tls.h"])],
    },
    Library {
        name: "xkbcommon",
        archive: "xkbcommon",
        packages: &["xkbcommon"],
        version: "1.13.1",
        needs: "",
        directory: "",
        headers: &[("source/include/xkbcommon", &["*.h"])],
    },
    Library {
        name: "libdrm",
        archive: "drm",
        packages: &["libdrm"],
        version: "2.4.134",
        needs: "",
        directory: "libdrm",
        headers: &[
            ("source", &["xf86drm.h", "xf86drmMode.h", "libsync.h"]),
            ("source/include/drm", &["*.h"]),
        ],
    },
    Library {
        name: "mesa",
        archive: "mesa",
        packages: &["egl", "glesv2", "gbm"],
        version: "26.2.8",
        needs: "libdrm wayland-client",
        directory: "",
        headers: &[
            ("source/include/EGL", &["*.h"]),
            ("source/include/GLES", &["*.h"]),
            ("source/include/GLES2", &["*.h"]),
            ("source/include/GLES3", &["*.h"]),
            ("source/include/KHR", &["*.h"]),
            ("source/src/gbm/main", &["gbm.h"]),
        ],
    },
    // For Qt, which would only make its programs larger with Mesa: it draws in memory. Its
    // headers are Mesa's.
    Library {
        name: "nogl",
        archive: "nogl",
        packages: &["nogl"],
        version: "3.2",
        needs: "",
        directory: "",
        headers: &[],
    },
];

/// Other names that programs look for, and the archive that has it all.
const ALIASES: &[(&str, &str)] = &[("EGL", "mesa"), ("GLESv2", "mesa")];

/// Adds all of them to a sysroot.
pub fn add(sysroot: &Path) -> Result<()> {
    let built = build()?;
    let renames = sysroot::library()?.join("renames");
    let library = sysroot.join("lib");
    let packages = library.join("pkgconfig");
    fs::create_dir_all(&packages)?;
    for (name, archive) in ALIASES {
        fs::write(
            library.join(format!("lib{name}.a")),
            format!("INPUT(-l{archive})\n"),
        )?;
    }
    for this in LIBRARIES {
        let archive = format!("lib{}.a", this.archive);
        // CMake doesn't know what a static library needs. The linker does if the library
        // is a text that names all of it.
        let alone = format!("{}-alone", this.archive);
        let needs = this.needs.split_whitespace().map(archive_of);
        let all: String = needs.map(|needed| format!(" -l{needed}")).collect();
        fs::write(library.join(&archive), format!("INPUT(-l{alone}{all})\n"))?;
        let from = built
            .iter()
            .map(|out| out.join(&archive))
            .find(|path| path.exists())
            .ok_or_else(|| format!("Cargo didn't build {archive}"))?;
        // For Rust programs, some functions of the C library have other names.
        check(
            Command::new(sysroot::rust_tool("rust-objcopy")?)
                .arg(format!("--redefine-syms={}", renames.display()))
                .arg(from)
                .arg(library.join(format!("lib{alone}.a"))),
        )?;
        let headers = sysroot.join("include").join(this.directory);
        for (directory, patterns) in this.headers {
            // What follows these is how programs name the header.
            let inside = [
                "source/include/drm",
                "source/include",
                "source/src/gbm/main",
                "source/src",
                "source/egl",
                "source/cursor",
                "config/generated",
            ]
            .iter()
            .chain(&["source", "config", "include"])
            .find_map(|start| Path::new(directory).strip_prefix(start).ok())
            .ok_or("headers are in source, config or include")?;
            let from = root().join("user").join(this.name).join(directory);
            copy_headers(&from, &headers.join(inside), patterns)?;
        }
        let for_cmake = root().join("user").join(this.name).join("cmake");
        if for_cmake.exists() {
            sysroot::copy(&for_cmake, &library.join("cmake"))?;
        }
        for package in this.packages {
            if *package != this.packages[0] || package.starts_with("wayland") {
                // Only a way to say the name of the real one.
                fs::write(
                    library.join(format!("lib{package}.a")),
                    format!("INPUT(-l{})\n", this.archive),
                )?;
            }
            fs::write(
                packages.join(format!("{package}.pc")),
                format!(
                    "prefix=${{pcfiledir}}/../..\nincludedir=${{prefix}}/include\n\
                     Name: {package}\nDescription: {package} for Minux\nVersion: {}\n\
                     Requires: {}\nCflags: -I${{includedir}}/{}\n\
                     Libs: -L${{prefix}}/lib -l{}\n",
                    this.version, this.needs, this.directory, this.archive
                ),
            )?;
        }
    }
    Ok(())
}

/// Makes `lib/minux-opengl.o`, which is Mesa with one function to find it by. That's for
/// programs such as Chromium, which have an OpenGL of their own that calls the system's, with the
/// same names. They call `minux_eglGetProcAddress`, and that returns all others, also those of
/// EGL. What Mesa needs from Wayland and the C library is still open.
pub fn hide_opengl(sysroot: &Path) -> Result<()> {
    const FUNCTION: &str = "minux_eglGetProcAddress";
    let library = sysroot.join("lib");
    let whole = library.join("mesa-whole.o");
    let archive = |name: &str| library.join(format!("lib{name}-alone.a"));
    check(
        Command::new(tool("ld.lld"))
            // Without the second one, a section could give way to one of the program's.
            .args(["-r", "--force-group-allocation"])
            // Mesa has the same generated file twice.
            .args(["-z", "muldefs", "--whole-archive"])
            .arg(archive("mesa"))
            .arg("--no-whole-archive")
            .arg(archive("drm"))
            .arg("-o")
            .arg(&whole),
    )?;
    let change = |arguments: &[String], from: &Path, to: &Path| {
        let mut command = Command::new(tool("llvm-objcopy"));
        check(command.args(arguments).arg(from).arg(to))
    };
    let rename = format!("--redefine-sym=eglGetProcAddress={FUNCTION}");
    change(&[rename], &whole, &whole)?;
    let keep = format!("--keep-global-symbol={FUNCTION}");
    let to = library.join("minux-opengl.o");
    change(&[keep, "--strip-debug".into()], &whole, &to)?;
    fs::remove_file(whole)?;
    Ok(())
}

/// The archive of what pkg-config calls `package`.
fn archive_of(package: &str) -> &'static str {
    let library = LIBRARIES.iter().find(|l| l.packages.contains(&package));
    library
        .expect("a library needs one that isn't here")
        .archive
}

/// Builds the crates, and returns the directories with what they made.
fn build() -> Result<Vec<PathBuf>> {
    let output = Command::new(env!("CARGO"))
        .current_dir(root())
        .args(["build", "--quiet", "--release", "--target", TARGET])
        .arg("--message-format=json")
        .arg("--target-dir")
        .arg(root().join("target"))
        .args(LIBRARIES.iter().flat_map(|this| ["--package", this.name]))
        .env(
            "CARGO_TARGET_X86_64_UNKNOWN_NONE_RUSTFLAGS",
            "-Crelocation-model=static",
        )
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!("cargo failed: {}", output.status).into());
    }
    let mut directories = Vec::new();
    for line in String::from_utf8(output.stdout)?.lines() {
        let message: Value = serde_json::from_str(line)?;
        if message["reason"] == "build-script-executed"
            && let Some(directory) = message["out_dir"].as_str()
        {
            directories.push(directory.into());
        }
    }
    Ok(directories)
}

fn copy_headers(from: &Path, to: &Path, patterns: &[&str]) -> Result<()> {
    fs::create_dir_all(to)?;
    let fits = |name: &str| {
        patterns
            .iter()
            .any(|pattern| match pattern.split_once('*') {
                Some((start, end)) => name.starts_with(start) && name.ends_with(end),
                None => name == *pattern,
            })
    };
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_str().is_some_and(fits) {
            fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}
