//! Builds GTK 4 for Minux, what it needs, and programs that use it.
//!
//! All of it comes from the releases, with the changes in `user/gtk/patches`. Each package
//! gets installed into a directory that looks like the root of a system, where the next one
//! finds it. GLib's own programs for that are built for this computer first.

use crate::{
    Entry, Result, add_missing, check, download, entries, prebuilt,
    qt::{self, Tools},
    root,
};
use build_c::clang::{LLVM_VERSION, tool};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Ubuntu keeps every state of its archive here, so these never go away.
const ARCHIVE: &str = "https://snapshot.ubuntu.com/ubuntu/20261228T000000Z/pool";

/// From Python's package index.
const MESON: &str = "https://files.pythonhosted.org/packages/03/61/c3c6dffe016ccdbb39811912124207cbc184720c37db79fc16536c738038/meson-1.13.1-py3-none-any.whl";
const MESON_SHA256: &str = "a00d772ab99f1388b360f9641563927261b27856f61d0f34e3efee791967acf7";

enum With {
    Meson,
    CMake,
}

struct Package {
    name: &'static str,
    /// Its directory in the archive.
    directory: &'static str,
    /// After [`ARCHIVE`].
    path: &'static str,
    sha256: &'static str,
    with: With,
    settings: &'static [&'static str],
}

const PCRE2: Package = Package {
    name: "pcre2",
    directory: "pcre2-10.49",
    path: "main/p/pcre2/pcre2_10.49.orig.tar.gz",
    sha256: "929f0b20e62879252a15886b06c89f1edef61a363cbd5826fb041080a5e557ae",
    with: With::CMake,
    settings: &[
        "-DPCRE2_SUPPORT_UNICODE=ON",
        "-DPCRE2_BUILD_TESTS=OFF",
        "-DPCRE2_BUILD_PCRE2GREP=OFF",
        "-DPCRE2_STATIC_PIC=OFF",
    ],
};

const GLIB: Package = Package {
    name: "glib",
    directory: "glib-2.90.1",
    path: "main/g/glib2.0/glib2.0_2.90.1.orig.tar.xz",
    sha256: "93c941aa17d5eb1d53fe838365f29a8b4e539c222a256d974ec8f30fc413e396",
    with: With::Meson,
    settings: &[
        "-Dtests=false",
        "-Dintrospection=disabled",
        "-Dnls=disabled",
        "-Dselinux=disabled",
        "-Dlibmount=disabled",
        "-Dlibelf=disabled",
        "-Dsysprof=disabled",
        "-Dman-pages=disabled",
        "-Dxattr=false",
        "-Dglib_debug=disabled",
    ],
};

/// GTK's theme is written for this. Built with `user/gtk/sass`, only for this computer.
const LIBSASS: Package = Package {
    name: "libsass",
    directory: "libsass-3.6.6",
    path: "main/libs/libsass/libsass_3.6.6.orig.tar.gz",
    sha256: "11f0bb3709a4f20285507419d7618f3877a425c0131ea8df40fe6196129df15d",
    with: With::Meson,
    settings: &[],
};
const SASSC: Package = Package {
    name: "sassc",
    directory: "sassc-3.6.1+20201027",
    path: "universe/s/sassc/sassc_3.6.1+20201027.orig.tar.xz",
    sha256: "8377ba728fc94cd32a13fc31a6da06891984e8e5bc36b1ddd0c15be403c48791",
    with: With::Meson,
    settings: &[],
};

const GTK: Package = Package {
    name: "gtk",
    directory: "gtk-4.24.1",
    path: "main/g/gtk4/gtk4_4.24.1+ds.orig.tar.xz",
    sha256: "d148acf2132b9b5ad85e62f1544c9d765a7991ec18567c36ffb12765f50f4bf3",
    with: With::Meson,
    settings: &[
        "-Dx11-backend=false",
        "-Dwayland-backend=true",
        "-Dmedia-gstreamer=disabled",
        "-Dprint-cups=disabled",
        "-Dvulkan=disabled",
        // Instructions that not every computer has, and Minux only allows SSE2.
        "-Df16c=disabled",
        "-Dintrospection=disabled",
        "-Dbuild-demos=true",
        "-Dbuild-testsuite=false",
        "-Dbuild-examples=false",
        "-Dbuild-tests=false",
    ],
};

/// What to build for Minux, in this order.
const PACKAGES: &[&Package] = &[
    &PCRE2,
    &GLIB,
    &Package {
        name: "wayland-protocols",
        directory: "wayland-protocols-1.50",
        path: "main/w/wayland-protocols/wayland-protocols_1.50.orig.tar.xz",
        sha256: "4460c20cfcf68b994a5ee206ed15fc19ad312f16c96075186e83b0e3f4aa48a5",
        with: With::Meson,
        settings: &["-Dtests=false"],
    },
    &Package {
        name: "fribidi",
        directory: "fribidi-1.0.16",
        path: "main/f/fribidi/fribidi_1.0.16.orig.tar.xz",
        sha256: "1b1cde5b235d40479e91be2f0e88a309e3214c8ab470ec8a2744d82a5a9ea05c",
        with: With::Meson,
        settings: &["-Ddocs=false", "-Dbin=false", "-Dtests=false"],
    },
    &Package {
        name: "harfbuzz",
        directory: "harfbuzz-14.4.0",
        path: "main/h/harfbuzz/harfbuzz_14.4.0+ds.orig.tar.xz",
        sha256: "3542659ee10c06c59e5de9209ba72d5453300a1c66b5afede2f21bc60ffc0735",
        with: With::Meson,
        settings: &[
            "-Dfreetype=enabled",
            "-Dglib=enabled",
            "-Dgobject=disabled",
            "-Dcairo=disabled",
            "-Dchafa=disabled",
            "-Dicu=disabled",
            "-Dpng=disabled",
            "-Dzlib=disabled",
            "-Draster=disabled",
            "-Dvector=disabled",
            "-Dgpu=disabled",
            "-Dgpu_demo=disabled",
            "-Dtests=disabled",
            "-Dintrospection=disabled",
            "-Ddocs=disabled",
            "-Dutilities=disabled",
        ],
    },
    &Package {
        name: "cairo",
        directory: "cairo-1.18.6",
        path: "main/c/cairo/cairo_1.18.6.orig.tar.xz",
        sha256: "1c767308174337a74694da0f3ec069c271452163a1ef4540964c50c301f157d4",
        with: With::Meson,
        settings: &[
            "-Dfontconfig=enabled",
            "-Dfreetype=enabled",
            "-Dpng=enabled",
            "-Dzlib=enabled",
            "-Dglib=enabled",
            "-Dtests=disabled",
            "-Dspectre=disabled",
            "-Dsymbol-lookup=disabled",
            "-Dlzo=disabled",
            "-Dtee=disabled",
            "-Dxcb=disabled",
            "-Dxlib=disabled",
        ],
    },
    &Package {
        name: "pango",
        directory: "pango-1.58.2",
        path: "main/p/pango1.0/pango1.0_1.58.2.orig.tar.xz",
        sha256: "342385b6ca3b7c73455d7c80a13b7dbe4489e00bc3bd4c5bd6ed4dce421e374a",
        with: With::Meson,
        settings: &[
            "-Dintrospection=disabled",
            "-Dbuild-testsuite=false",
            "-Dbuild-examples=false",
            "-Dfontconfig=enabled",
            "-Dfreetype=enabled",
            "-Dcairo=enabled",
            "-Dlibthai=disabled",
            "-Dsysprof=disabled",
            "-Dxft=disabled",
        ],
    },
    &Package {
        name: "tiff",
        directory: "libtiff-v4.7.2",
        path: "main/t/tiff/tiff_4.7.2.orig.tar.bz2",
        sha256: "c5086d8f7c5ba51ca98241f24a8bd1cb66218c399077aeccbf6a236cf3152acc",
        with: With::CMake,
        settings: &[
            "-Dtiff-tools=OFF",
            "-Dtiff-tests=OFF",
            "-Dtiff-contrib=OFF",
            "-Dtiff-docs=OFF",
            "-Dtiff-opengl=OFF",
            "-Dcxx=OFF",
            "-Djpeg=ON",
            "-Dzlib=ON",
            "-Dlzma=OFF",
            "-Dzstd=OFF",
            "-Dwebp=OFF",
            "-Djbig=OFF",
            "-Dlerc=OFF",
            "-Dlibdeflate=OFF",
        ],
    },
    &Package {
        name: "gdk-pixbuf",
        directory: "gdk-pixbuf-2.44.8",
        path: "main/g/gdk-pixbuf/gdk-pixbuf_2.44.8+dfsg.orig.tar.xz",
        sha256: "d8353493a93fb9eddc66946e17e60a38c2e998f26f3822d11078938b9e962bc5",
        with: With::Meson,
        settings: &[
            "-Dbuiltin_loaders=all",
            "-Dglycin=disabled",
            "-Dintrospection=disabled",
            "-Dman=false",
            "-Dtests=false",
            "-Dinstalled_tests=false",
            "-Dgio_sniffing=false",
            "-Dthumbnailer=disabled",
        ],
    },
    &Package {
        name: "graphene",
        directory: "graphene-1.10.8",
        path: "main/g/graphene/graphene_1.10.8.orig.tar.xz",
        sha256: "52e3f69828a2e1895a29d08d8a457ecad7a7a554901596069284fd9cf092fcf9",
        with: With::Meson,
        settings: &[
            "-Dintrospection=disabled",
            "-Dtests=false",
            "-Dinstalled_tests=false",
        ],
    },
    &Package {
        name: "libepoxy",
        directory: "libepoxy-1.5.10",
        path: "main/libe/libepoxy/libepoxy_1.5.10.orig.tar.gz",
        sha256: "a7ced37f4102b745ac86d6a70a9da399cc139ff168ba6b8002b4d8d43c900c15",
        with: With::Meson,
        settings: &["-Dglx=no", "-Degl=yes", "-Dx11=false", "-Dtests=false"],
    },
    &GTK,
    &Package {
        name: "adwaita-icon-theme",
        directory: "adwaita-icon-theme-51.0",
        path: "main/a/adwaita-icon-theme/adwaita-icon-theme_51.0.orig.tar.xz",
        sha256: "ba561cf3c96305a47179fa5605856ad695c9238ea07f7093aebd9ba80c4e323b",
        with: With::Meson,
        settings: &[],
    },
    &Package {
        name: "libadwaita",
        directory: "libadwaita-1.10.0",
        path: "main/liba/libadwaita-1/libadwaita-1_1.10.0.orig.tar.xz",
        sha256: "b1bf56239269d101a6391ad4553c910eff9cc6170b803916405477ef60a66c84",
        with: With::Meson,
        settings: &[
            // This one comes with it.
            "--force-fallback-for=ministream",
            "-Dintrospection=disabled",
            "-Dvapi=false",
            "-Dtests=false",
            "-Dexamples=true",
        ],
    },
    &Package {
        name: "libxml2",
        directory: "libxml2-2.15.4",
        path: "main/libx/libxml2/libxml2_2.15.4+dfsg.orig.tar.xz",
        sha256: "5868d20db42ee21e4881bc53050c7fa226286a277cb3d0543f76b81f7571e934",
        with: With::CMake,
        settings: &[
            "-DLIBXML2_WITH_PROGRAMS=OFF",
            "-DLIBXML2_WITH_TESTS=OFF",
            "-DLIBXML2_WITH_MODULES=OFF",
            "-DLIBXML2_WITH_ICONV=OFF",
            "-DLIBXML2_WITH_CATALOG=OFF",
        ],
    },
    &Package {
        name: "gtksourceview",
        directory: "gtksourceview-5.22.1",
        path: "main/g/gtksourceview5/gtksourceview5_5.22.1.orig.tar.xz",
        sha256: "b06b636c44e6bd6381ba7f9f737953492b1ef493ab2b18985426192001bcc2b3",
        with: With::Meson,
        settings: &[
            "-Dbuild-testsuite=false",
            "-Dintrospection=disabled",
            "-Dvapi=false",
        ],
    },
    &Package {
        name: "libspelling",
        directory: "libspelling-0.4.11",
        path: "main/libs/libspelling/libspelling_0.4.11.orig.tar.xz",
        sha256: "52e53ec3fba0f604cfd0931e26af7f7241a0d4f0208dd5574f43b3589f6d28b2",
        with: With::Meson,
        settings: &[
            // There are no dictionaries yet.
            "-Denchant=disabled",
            "-Dintrospection=disabled",
            "-Dvapi=false",
            "-Ddocs=false",
            "-Dsysprof=false",
            "-Dinstall-static=true",
        ],
    },
    &Package {
        name: "gnome-text-editor",
        directory: "gnome-text-editor-51.0",
        path: "main/g/gnome-text-editor/gnome-text-editor_51.0.orig.tar.xz",
        sha256: "2b76e6da1506346c54b36ba1a3aeedcd28f4cb7d6a8793d217f209456c92dd4c",
        with: With::Meson,
        settings: &["-Deditorconfig=disabled"],
    },
];

/// For every build with Meson.
const MESON_SETTINGS: &[&str] = &[
    "--prefix=/usr",
    "--libdir=lib",
    "--buildtype=release",
    "--default-library=static",
    // Nothing gets downloaded behind our back.
    "--wrap-mode=nofallback",
    // So that packages are found where they are now.
    "-Dpkgconfig.relocatable=true",
    "-Dwarning_level=0",
];

/// GTK for Minux, and what it's built with.
struct Gtk {
    tools: Tools,
    place: PathBuf,
}

impl Gtk {
    /// The root of GLib for this computer.
    fn host(&self) -> PathBuf {
        self.place.join("host")
    }

    /// The root of the system with everything for Minux.
    fn tree(&self) -> PathBuf {
        self.place.join("root")
    }

    fn meson(&self) -> Command {
        let mut command = Command::new("python3");
        command.arg(root().join("user/gtk/host/meson.py"));
        command
    }

    /// Finds our own programs first. `system` is where pkg-config finds packages.
    fn with_programs(&self, command: &mut Command, system: &Path) {
        let host = self.host();
        let clang = tool("clang");
        let mut path = programs(&host, &self.tools);
        path.extend(clang.parent().map(Path::to_path_buf));
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        command
            .env("PATH", std::env::join_paths(path).unwrap_or_default())
            .env("LC_ALL", "C.UTF-8")
            // Some put the version of the repository that they're in into the program, and
            // that would be ours.
            .env("GIT_CEILING_DIRECTORIES", root())
            .env("NINJA", &self.tools.ninja)
            .env("PKG_CONFIG", &self.tools.pkg_config)
            .env(
                "PKG_CONFIG_LIBDIR",
                format!(
                    "{0}/lib/pkgconfig:{0}/share/pkgconfig",
                    system.join("usr").display()
                ),
            )
            .env_remove("PKG_CONFIG_PATH")
            .env_remove("CFLAGS")
            .env_remove("CXXFLAGS")
            .env_remove("LDFLAGS");
    }

    /// Builds something for this computer.
    fn build_host(&self, name: &str, source: &Path, with: &With, settings: &[&str]) -> Result<()> {
        let build = self.place.join("build-host").join(name);
        let host = self.host();
        let mut command = match with {
            With::Meson => {
                let mut command = self.meson();
                command.arg("setup").args(MESON_SETTINGS);
                command
            }
            With::CMake => {
                let mut command = Command::new(&self.tools.cmake);
                command.args(CMAKE_SETTINGS).arg(format!(
                    "-DCMAKE_MAKE_PROGRAM={}",
                    self.tools.ninja.display()
                ));
                command
            }
        };
        command.args(settings);
        match with {
            With::Meson => command.arg(&build).arg(source),
            With::CMake => command.arg("-S").arg(source).arg("-B").arg(&build),
        };
        self.with_programs(&mut command, &host);
        qt::quietly(&mut command, &build.with_extension("log"))?;
        self.install(&build, &host, &host)
    }

    fn install(&self, build: &Path, tree: &Path, system: &Path) -> Result<()> {
        let mut command = Command::new(&self.tools.ninja);
        command.args(["-k0", "-C"]).arg(build).arg("install");
        self.with_programs(&mut command, system);
        command.env("DESTDIR", tree);
        qt::quietly(&mut command, &build.with_extension("log"))?;
        // Meson does this on its own.
        for directory in ["usr/lib/pkgconfig", "usr/share/pkgconfig"] {
            let directory = tree.join(directory);
            if !directory.exists() {
                continue;
            }
            for entry in fs::read_dir(directory)? {
                let path = entry?.path();
                let text = fs::read_to_string(&path)?;
                let here = text.replace("prefix=/usr\n", "prefix=${pcfiledir}/../..\n");
                if here != text {
                    fs::write(path, here)?;
                }
            }
        }
        Ok(())
    }

    /// Prepares the build of a package for Minux.
    fn configure(&self, package: &Package, source: &Path, build: &Path) -> Result<()> {
        let tree = self.tree();
        let mut command;
        match package.with {
            With::Meson => {
                command = self.meson();
                command
                    .arg("setup")
                    .args(MESON_SETTINGS)
                    .arg("--cross-file")
                    .arg(self.tools.sysroot.join("share/meson/minux.ini"))
                    .arg("--cross-file")
                    .arg(self.place.join("cross.ini"))
                    .args(package.settings)
                    .arg(build)
                    .arg(source);
            }
            With::CMake => {
                command = Command::new(&self.tools.cmake);
                command
                    .args(CMAKE_SETTINGS)
                    .arg(format!(
                        "-DCMAKE_MAKE_PROGRAM={}",
                        self.tools.ninja.display()
                    ))
                    .arg(format!(
                        "-DCMAKE_TOOLCHAIN_FILE={}/share/cmake/minux.cmake",
                        self.tools.sysroot.display()
                    ))
                    .args(package.settings)
                    .arg("-S")
                    .arg(source)
                    .arg("-B")
                    .arg(build);
            }
        }
        self.with_programs(&mut command, &tree);
        qt::quietly(&mut command, &build.with_extension("log"))
    }

    /// Goes into every program, and keeps what it has to say.
    fn messages(&self) -> PathBuf {
        self.place.join("messages.o")
    }

    fn build_messages(&self) -> Result<()> {
        let settings = self.tools.sysroot.join("etc/x86_64-unknown-minux.cfg");
        check(
            Command::new(tool("clang"))
                .arg(format!("--config={}", settings.display()))
                .args(["-O2", "-c"])
                .arg(root().join("user/lxqt/glue/messages.c"))
                .arg("-o")
                .arg(self.messages()),
        )
    }

    /// What Meson has to know besides the file in the sysroot.
    fn write_cross_file(&self) -> Result<()> {
        let sysroot = self.tools.sysroot.display();
        let usr = self.tree().join("usr");
        let usr = usr.display();
        let ar = tool("llvm-ar");
        let pkg_config = self.tools.pkg_config.display();
        let text = format!(
            "[binaries]\n\
             c = ['clang', '--config={sysroot}/etc/x86_64-unknown-minux.cfg']\n\
             cpp = ['clang++', '--config={sysroot}/etc/x86_64-unknown-minux.cfg']\n\
             ar = '{}'\npkg-config = '{pkg_config}'\n\n\
             [properties]\npkg_config_libdir = ['{usr}/lib/pkgconfig', \
             '{usr}/share/pkgconfig', '{sysroot}/lib/pkgconfig']\n\n\
             [built-in options]\nc_args = ['-idirafter', '{}']\n\
             c_link_args = ['{}']\n",
            ar.display(),
            root().join("user/gtk/headers").display(),
            self.messages().display(),
        );
        let file = self.place.join("cross.ini");
        // Meson would look at everything again.
        if !fs::read_to_string(&file).is_ok_and(|old| old == text) {
            fs::write(file, text)?;
        }
        Ok(())
    }
}

/// Where the programs are that builds must take before those of this computer.
fn programs(host: &Path, tools: &Tools) -> Vec<PathBuf> {
    vec![
        root().join("user/gtk/host/bin"),
        host.join("usr/bin"),
        tools.programs.clone(),
    ]
}

const CMAKE_SETTINGS: &[&str] = &[
    "-GNinja",
    "-Wno-dev",
    "-DCMAKE_BUILD_TYPE=Release",
    "-DBUILD_SHARED_LIBS=OFF",
    "-DCMAKE_INSTALL_PREFIX=/usr",
    "-DCMAKE_INSTALL_LIBDIR=lib",
];

/// Builds what is missing.
/// Builds what is missing of `packages`, the first ones of [`PACKAGES`].
fn gtk(packages: &[&Package]) -> Result<Gtk> {
    let tools = qt::prepare()?;
    let target = root().join("target");
    // `meson.py` starts it.
    download(&target.join("meson-1.13.1"), MESON, MESON_SHA256)?;
    // Another version of anything gets another directory.
    let mut hash = Sha256::new();
    for package in PACKAGES {
        hash.update(package.sha256);
        for setting in package.settings {
            hash.update(setting);
        }
    }
    // Our changes, what stands in for other programs, and what goes into every program.
    let mut ours = entries(&root().join("user/gtk"))?;
    ours.sort_by(|one, other| one.path.cmp(&other.path));
    for Entry { path, contents } in ours {
        // These only say what a program gets when it runs, nothing here uses the test, and
        // another patch only means that Ninja has something to do.
        if !path.ends_with(".needs") && !path.starts_with("test") && !path.starts_with("patches") {
            hash.update(path);
            hash.update(contents.unwrap_or_default());
        }
    }
    hash.update(fs::read(root().join("user/lxqt/glue/messages.c"))?);
    for setting in [MESON_SETTINGS, CMAKE_SETTINGS].concat() {
        hash.update(setting);
    }
    hash.update(LLVM_VERSION);
    let hash = format!("{:x}", hash.finalize());
    let place = target.join("gtk").join(&hash[..8]);
    fs::create_dir_all(&place)?;
    let gtk = Gtk { tools, place };
    let built = gtk.host().join("built");
    let patches = [&PCRE2, &GLIB, &LIBSASS, &SASSC].map(patch);
    let patches: Vec<u8> = patches
        .into_iter()
        .flatten()
        .flat_map(|patch| patch.1)
        .collect();
    if !fs::read(&built).is_ok_and(|old| old == patches) {
        println!("Building GLib's own tools");
        let ours = root().join("user/gtk/host");
        gtk.build_host("ours", &ours, &With::Meson, &[])?;
        for package in [&PCRE2, &GLIB] {
            let source = source(package)?;
            gtk.build_host(package.name, &source, &package.with, package.settings)?;
        }
        let sources = [
            format!("-Dlibsass={}", source(&LIBSASS)?.display()),
            format!("-Dsassc={}", source(&SASSC)?.display()),
        ];
        let sources = sources.each_ref().map(String::as_str);
        let ours = root().join("user/gtk/sass");
        gtk.build_host("sassc", &ours, &With::Meson, &sources)?;
        fs::write(built, patches)?;
    }
    gtk.build_messages()?;
    gtk.write_cross_file()?;
    for package in packages {
        let build = gtk.place.join("build").join(package.name);
        let configured = build.join("configured");
        // This also brings our changes up to date.
        let source = source(package)?;
        if !configured.exists() {
            println!("Building {} for Minux", package.name);
            gtk.configure(package, &source, &build)?;
            fs::write(configured, "")?;
        }
        gtk.install(&build, &gtk.tree(), &gtk.tree())?;
    }
    Ok(gtk)
}

/// Our changes to a package.
fn patch(package: &Package) -> Option<(PathBuf, Vec<u8>)> {
    let path = root().join(format!("user/gtk/patches/{}.patch", package.name));
    let contents = fs::read(&path).ok()?;
    Some((path, contents))
}

/// Downloads a release once, and changes what our patch says.
fn source(package: &Package) -> Result<PathBuf> {
    let patch = root().join(format!("user/gtk/patches/{}.patch", package.name));
    let dir = root().join("target/gtk/sources").join(package.directory);
    let source = dir.join(package.directory);
    let applied = dir.join("applied.patch");
    if !qt::update_patch(&applied, &patch, &source)? {
        download(&dir, &format!("{ARCHIVE}/{}", package.path), package.sha256)?;
        if patch.exists() {
            qt::apply(&patch, &source)?;
            fs::copy(patch, applied)?;
        } else {
            fs::write(applied, "")?;
        }
    }
    Ok(source)
}

/// The programs with a window that go into an image.
const PROGRAMS: &[&str] = &["adwaita-1-demo", "gnome-text-editor", "gtk4-widget-factory"];

/// What programs with GTK read from `/usr/share`. The rest is for building other programs.
const SHARED: &[&str] = &["applications", "gtksourceview-5", "icons", "licenses"];

/// All settings that programs have, in `/usr/share`.
const SCHEMAS: &str = "glib-2.0/schemas/gschemas.compiled";
/// GTK's list of directories for icons.
const ICON_THEME: &str = "hicolor.index.theme";

/// Builds everything that images need, and returns the directory with it.
fn finish() -> Result<PathBuf> {
    Ok(finished()?.place)
}

fn finished() -> Result<Gtk> {
    let gtk = gtk(PACKAGES)?;
    let schemas = gtk.tree().join("usr/share/glib-2.0/schemas");
    let mut command = Command::new(gtk.host().join("usr/bin/glib-compile-schemas"));
    check(command.arg("--strict").arg(&schemas))?;
    fs::copy(
        source(&GTK)?.join("gtk/icons/hicolor.index.theme"),
        gtk.place.join(ICON_THEME),
    )?;
    Ok(gtk)
}

/// Builds everything here, and says what of it images need.
pub fn contents() -> Result<prebuilt::Contents> {
    let gtk = finished()?;
    let path = programs(&gtk.host(), &gtk.tools);
    let place = gtk.place;
    let shared = SHARED.iter().chain([&SCHEMAS]);
    let mut files: Vec<_> = shared
        .map(|name| format!("root/usr/share/{name}"))
        .filter(|path| place.join(path).exists())
        .collect();
    files.push(ICON_THEME.to_owned());
    // A program has the name of its package, or comes with a library.
    let package = |name| match name {
        "adwaita-1-demo" => "libadwaita",
        "gtk4-widget-factory" => "gtk",
        other => other,
    };
    let programs = PROGRAMS.iter().map(|&name| {
        let build = place.join("build").join(package(name));
        (format!("root/usr/bin/{name}"), build)
    });
    let programs = programs.collect();
    Ok(prebuilt::Contents {
        place,
        files,
        programs,
        path,
    })
}

/// Adds programs with GTK, and what they need, to what is in `/usr`.
pub fn add_to_usr(usr: &mut Vec<Entry>) -> Result<()> {
    let place = prebuilt::get(&prebuilt::GTK, finish)?;
    let tree = place.join("root");
    let share = tree.join("usr/share");
    let mut all = Vec::new();
    for name in SHARED {
        let from = share.join(name);
        if from.exists() {
            all.push(directory(name));
            let entries = entries(&from)?.into_iter().filter(is_for_programs);
            all.extend(entries.map(|entry| Entry {
                path: format!("share/{name}/{}", entry.path),
                ..entry
            }));
        }
    }
    // GTK starts out with a layout of its own, until labwc says which one it is.
    all.push(directory("xkb"));
    let layouts = entries(&root().join("user/xkbcommon/data"))?;
    all.extend(layouts.into_iter().map(|entry| Entry {
        path: format!("share/xkb/{}", entry.path),
        ..entry
    }));
    // Programs read the settings that they have, and what those start out as, from one file.
    all.push(directory("glib-2.0"));
    all.push(directory("glib-2.0/schemas"));
    all.push(Entry {
        path: "share/glib-2.0/schemas/gschemas.compiled".to_owned(),
        contents: Some(fs::read(share.join(SCHEMAS))?),
    });
    // LXQt's own list of directories for icons is short, and hides what these programs bring.
    let path = "share/icons/hicolor/index.theme";
    usr.retain(|entry| entry.path != path);
    all.push(Entry {
        path: path.to_owned(),
        contents: Some(fs::read(place.join(ICON_THEME))?),
    });
    add_missing(usr, &all);
    for name in PROGRAMS {
        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&tree.join("usr/bin").join(name), &stripped)?;
        crate::add_program(usr, name, stripped, &format!("user/gtk/{name}.needs"))?;
    }
    Ok(())
}

/// Leaves out menu entries of programs that aren't there, and GNOME's mouse pointers, which
/// are large. labwc has its own.
fn is_for_programs(entry: &Entry) -> bool {
    if entry.path.starts_with("Adwaita/cursors") {
        return false;
    }
    let Some(contents) = &entry.contents else {
        return true;
    };
    let runs = |line: &str| {
        let command = line.strip_prefix("Exec=")?.split_whitespace().next()?;
        Some(PROGRAMS.contains(&command))
    };
    let text = String::from_utf8_lossy(contents);
    !entry.path.ends_with(".desktop") || text.lines().find_map(runs) == Some(true)
}

fn directory(name: &str) -> Entry {
    Entry {
        path: format!("share/{name}"),
        contents: None,
    }
}

/// Only GLib, with GIO, for programs that don't use GTK. Returns the root of its system.
pub fn glib() -> Result<PathBuf> {
    Ok(gtk(&[&PCRE2, &GLIB])?.tree())
}

/// Builds the program in `user/gtk/test/`, and returns where it is.
pub fn spawn_test() -> Result<PathBuf> {
    let gtk = gtk(&[&PCRE2, &GLIB])?;
    let mut command = Command::new(&gtk.tools.pkg_config);
    gtk.with_programs(&mut command, &gtk.tree());
    let output = command
        .env("PKG_CONFIG_SYSROOT_DIR", gtk.tree())
        .args(["--cflags", "--libs", "--static", "glib-2.0"])
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into());
    }
    let flags = String::from_utf8(output.stdout)?;
    let settings = gtk.tools.sysroot.join("etc/x86_64-unknown-minux.cfg");
    let program = gtk.place.join("spawn-test");
    check(
        Command::new(tool("clang"))
            .arg(format!("--config={}", settings.display()))
            .args([
                "-O2",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-unused-parameter",
            ])
            .arg(root().join("user/gtk/test/spawn-test.c"))
            .args(flags.split_whitespace())
            .arg("-o")
            .arg(&program),
    )?;
    Ok(program)
}

pub fn build() -> Result<()> {
    let gtk = gtk(PACKAGES)?;
    println!("{}", gtk.tree().display());
    Ok(())
}
