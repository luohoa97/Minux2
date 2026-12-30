//! KDE's everyday programs, which nobody has to have: each is a `.hatpak`. They are built
//! with the libraries of KDE's desktop, and with a few more that only they use.
//!
//! What we change is in `user/kde/programs/patches`. For each program, `about` says what it
//! is and `NAME.needs` what it may use, in `user/kde/programs/NAME`.

use super::{Build, HOST_SETTINGS, forget, hash_of, packages::Package, settings, source};
use crate::{Entry, Result, entries, lxqt::below, prebuilt, qt, recipes, root, sysroot};
use hatpak_core::{About, NEEDS};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Libraries without CMake, which have recipes. Those after others may need them.
const FROM_RECIPES: &[&str] = &["gmp", "mpfr", "mpc", "bzip2", "lcms2", "ffmpeg"];

/// In this order.
const LIBRARIES: &[Package] = &[
    Package {
        name: "libzstd",
        path: "pool/main/libz/libzstd/libzstd_1.6.0+dfsg.orig.tar.xz",
        sha256: "48a893bf7b1a2e216a1d6710604ffd447d1d5b7b857da50fd347f70f5d6cd204",
        settings: &[
            // Its own settings for the linker break the test for this.
            "CMAKE_HAVE_LIBC_PTHREAD=ON",
            "ZSTD_BUILD_PROGRAMS=OFF",
            "ZSTD_BUILD_SHARED=OFF",
            "ZSTD_BUILD_TESTS=OFF",
        ],
    },
    Package {
        name: "xz-utils",
        path: "pool/main/x/xz-utils/xz-utils_5.8.4.orig.tar.xz",
        sha256: "4ce24038fd4221e0d13bc1a2de7a4db56e90b92b3bf75321f6c14be73f65de4b",
        settings: &[
            "XZ_DOC=OFF",
            "XZ_NLS=OFF",
            "XZ_TOOL_LZMADEC=OFF",
            "XZ_TOOL_LZMAINFO=OFF",
            "XZ_TOOL_SCRIPTS=OFF",
            "XZ_TOOL_XZ=OFF",
            "XZ_TOOL_XZDEC=OFF",
        ],
    },
    Package {
        name: "libarchive",
        path: "pool/main/liba/libarchive/libarchive_3.8.9.orig.tar.xz",
        sha256: "888c934f9d95648ecb9163dc8e23ab80a476ecb81a8f1154704a227b5b676dde",
        settings: &[
            "ENABLE_ACL=OFF",
            "ENABLE_CAT=OFF",
            "ENABLE_CPIO=OFF",
            "ENABLE_EXPAT=OFF",
            "ENABLE_LIBB2=OFF",
            "ENABLE_LIBXML2=OFF",
            "ENABLE_LZ4=OFF",
            "ENABLE_OPENSSL=OFF",
            "ENABLE_TAR=OFF",
            "ENABLE_TEST=OFF",
            "ENABLE_UNZIP=OFF",
            "ENABLE_XATTR=OFF",
        ],
    },
    Package {
        name: "libzip",
        path: "pool/universe/libz/libzip/libzip_1.12.1.orig.tar.xz",
        sha256: "c40062022a1963c80573d48f6070792297cecd7c6bffe3aefcac0d8b9bee8913",
        settings: &[
            "BUILD_DOC=OFF",
            "BUILD_EXAMPLES=OFF",
            "BUILD_OSSFUZZ=OFF",
            "BUILD_REGRESS=OFF",
            "BUILD_TOOLS=OFF",
            "ENABLE_GNUTLS=OFF",
            "ENABLE_OPENSSL=OFF",
        ],
    },
    Package {
        name: "tiff",
        path: "pool/main/t/tiff/tiff_4.7.2.orig.tar.bz2",
        sha256: "c5086d8f7c5ba51ca98241f24a8bd1cb66218c399077aeccbf6a236cf3152acc",
        settings: &[
            // Rare inside pictures, and every program would have to find them too.
            "lzma=OFF",
            "zstd=OFF",
            "tiff-contrib=OFF",
            "tiff-docs=OFF",
            "tiff-tests=OFF",
            "tiff-tools=OFF",
        ],
    },
    Package {
        name: "openjpeg2",
        path: "pool/main/o/openjpeg2/openjpeg2_2.5.4.orig.tar.xz",
        sha256: "6f6cf917e9587bc2df83aee5b51aa22dd56111640b3bad290b93443b6a4682b7",
        settings: &["BUILD_CODEC=OFF"],
    },
    Package {
        name: "poppler",
        path: "pool/main/p/poppler/poppler_26.11.0.orig.tar.xz",
        sha256: "41c32680160addf5a8dd7a830e4869c01e9f6bee1abb91e44fabd1ba9d7828fb",
        settings: &[
            "BUILD_MANUAL_TESTS=OFF",
            "BUILD_QT5_TESTS=OFF",
            "BUILD_QT6_TESTS=OFF",
            "ENABLE_BOOST=OFF",
            "ENABLE_BROTLI=OFF",
            "ENABLE_CPP=OFF",
            "ENABLE_GLIB=OFF",
            "ENABLE_GPGME=OFF",
            "ENABLE_HARFBUZZ=OFF",
            "ENABLE_LIBCURL=OFF",
            "ENABLE_NSS3=OFF",
            "ENABLE_QT5=OFF",
            "ENABLE_UTILS=OFF",
        ],
    },
    Package {
        name: "exiv2",
        path: "pool/main/e/exiv2/exiv2_0.28.9+dfsg.orig.tar.xz",
        sha256: "f03f61788c2ca563f844a21f3011dbc4b7a9fe22ba5db9d6bf340462ce7e71b7",
        settings: &[
            "EXIV2_BUILD_EXIV2_COMMAND=OFF",
            "EXIV2_ENABLE_BROTLI=OFF",
            "EXIV2_ENABLE_INIH=OFF",
        ],
    },
    Package {
        name: "qt6-multimedia",
        path: "pool/universe/q/qt6-multimedia/qt6-multimedia_6.11.2.orig.tar.xz",
        sha256: "967b5e02ec6b793cdb360622cd6e703132836af983208d678dae4b50f109cd9f",
        settings: &[
            "FEATURE_ffmpeg=ON",
            "FEATURE_gstreamer=OFF",
            "FEATURE_pipewire=OFF",
            "FEATURE_pulseaudio=OFF",
            "FEATURE_spatialaudio=OFF",
        ],
    },
    Package {
        name: "qt6-speech",
        path: "pool/universe/q/qt6-speech/qt6-speech_6.11.2.orig.tar.xz",
        sha256: "9c1d05dc9d710049f20a67680fc6b4293c9b584a90f04f4cf6cc36e758c5cb98",
        settings: &[],
    },
    Package {
        name: "kf6-threadweaver",
        path: "pool/universe/k/kf6-threadweaver/kf6-threadweaver_6.30.0.orig.tar.xz",
        sha256: "e5400968a41820393e76190ab5dbb276c09513263d1b185d64b40f82dcd9b457",
        settings: &[],
    },
    Package {
        name: "kf6-syntax-highlighting",
        path: "pool/universe/k/kf6-syntax-highlighting/kf6-syntax-highlighting_6.30.0.orig.tar.xz",
        sha256: "fc429b093058bec4878306cbbfb3aa0560ff4a3f166c69504036c507fe72afcc",
        settings: &[],
    },
    Package {
        name: "kf6-ktexteditor",
        path: "pool/universe/k/kf6-ktexteditor/kf6-ktexteditor_6.30.0.orig.tar.xz",
        sha256: "d90f24e33a7aa0e6a179af253dfdeca0977992adb62bf1b6f7ad11537ab6e3e7",
        settings: &["ENABLE_KAUTH=OFF", "ENABLE_PCH=OFF"],
    },
    Package {
        name: "kdegraphics-mobipocket",
        path: "pool/universe/k/kdegraphics-mobipocket/kdegraphics-mobipocket_26.08.3.orig.tar.xz",
        sha256: "ea5d978c66332fd377f97d683b4c3902133f22b7aec586fcc9e810307f2f1f38",
        settings: &[],
    },
    Package {
        name: "utfcpp",
        path: "pool/universe/u/utfcpp/utfcpp_5.0.1.orig.tar.gz",
        sha256: "88580ac24e3a589572cb6b2ba90d81334498e7582ee832bd7e418437ecf1bf9f",
        settings: &[],
    },
    Package {
        name: "taglib",
        path: "pool/main/t/taglib/taglib_2.3.2.orig.tar.gz",
        sha256: "11cdff78882d714c175c08442e8c746eef4b0d58eca37eec865495d7cf7e8ee9",
        settings: &["BUILD_BINDINGS=OFF"],
    },
    // The desktop has `kf6-kfilemetadata` too, but without what reads the names of songs.
    Package {
        name: "kfilemetadata-music",
        path: "pool/universe/k/kf6-kfilemetadata/kf6-kfilemetadata_6.30.0.orig.tar.xz",
        sha256: "5e14cd8e395e927042cb3eb7cff47e0effda5e8bf2520cf18d1082a9403b2e62",
        settings: &[],
    },
    // Kdenlive's video engine, and what that and Kdenlive need.
    Package {
        name: "libxml2",
        path: "pool/main/libx/libxml2/libxml2_2.15.4+dfsg.orig.tar.xz",
        sha256: "5868d20db42ee21e4881bc53050c7fa226286a277cb3d0543f76b81f7571e934",
        settings: &[
            "LIBXML2_WITH_PROGRAMS=OFF",
            "LIBXML2_WITH_TESTS=OFF",
            "LIBXML2_WITH_MODULES=OFF",
            "LIBXML2_WITH_ICONV=OFF",
            "LIBXML2_WITH_CATALOG=OFF",
        ],
    },
    Package {
        name: "mlt",
        path: "pool/universe/m/mlt/mlt_7.42.0.orig.tar.gz",
        sha256: "8800e343f43aaa885bd5d9d23553030fa220aa3e2f0c94d9fd6a936d41638cdd",
        settings: &[
            "CLANG_FORMAT=OFF",
            "CMAKE_DISABLE_FIND_PACKAGE_FFTW3=ON",
            "CMAKE_DISABLE_FIND_PACKAGE_SWIG=ON",
            "MOD_DECKLINK=OFF",
            "MOD_FREI0R=OFF",
            "MOD_GDK=OFF",
            "MOD_JACKRACK=OFF",
            "MOD_MOVIT=OFF",
            "MOD_OPENFX=OFF",
            "MOD_PLACEBO=OFF",
            "MOD_RESAMPLE=OFF",
            "MOD_RNNOISE=OFF",
            "MOD_RTAUDIO=OFF",
            "MOD_RUBBERBAND=OFF",
            "MOD_SOX=OFF",
            "MOD_VIDSTAB=OFF",
            "MOD_VORBIS=OFF",
            "MOD_XINE=OFF",
            "USE_AVDEVICE=OFF",
            "MINUX_SKIP=src/melt",
        ],
    },
    Package {
        name: "nlohmann-json3",
        path: "pool/main/n/nlohmann-json3/nlohmann-json3_3.12.0.orig.tar.gz",
        sha256: "4b92eb0c06d10683f7447ce9406cb97cd4b453be18d7279320f7b2f025c10187",
        settings: &["JSON_BuildTests=OFF"],
    },
    Package {
        name: "kddockwidgets",
        path: "pool/universe/k/kddockwidgets/kddockwidgets_2.5.1+ds.orig.tar.xz",
        sha256: "33a1e507f00f87555467232565b4f9c2d76de496f12f2935d76537c6771db1f5",
        settings: &[
            "KDDockWidgets_EXAMPLES=OFF",
            "KDDockWidgets_FRONTENDS=qtwidgets",
            "KDDockWidgets_NO_SPDLOG=ON",
            "KDDockWidgets_STATIC=ON",
        ],
    },
    Package {
        name: "qt6-networkauth",
        path: "pool/universe/q/qt6-networkauth/qt6-networkauth_6.11.2.orig.tar.xz",
        sha256: "0c83c23077ab7824393fa15bb0015c3c5acaf5678544aa789e3fcbb4d41fa05b",
        settings: &[],
    },
];

struct Program {
    /// Its command is called the same.
    package: Package,
    /// What CMake calls the program.
    target: &'static str,
    /// Its icon in the menu, in its source.
    icon: &'static str,
    /// What it would load while it runs, besides [`PLUGINS`]: patterns for `find.cmake`.
    plugins: &'static str,
    /// What it needs from `share` besides the directory with its own name.
    share: &'static [&'static str],
    /// Whether some of those plugins are from its own package. Then that gets built twice, because
    /// the program has to have them inside.
    has_own_plugins: bool,
}

/// What each program would load while it runs.
const PLUGINS: &str = "\
    plugins/platforms/libqwayland;\
    plugins/wayland-shell-integration/libxdg-shell;\
    plugins/platforminputcontexts/libcompose*;\
    plugins/imageformats/*;\
    plugins/iconengines/*;\
    plugins/kiconthemes6/*;\
    plugins/kf6/kio/libkio_file;\
    plugins/kf6/kwindowsystem/*;\
    plugins/styles/*;\
    plugins/platformthemes/libKDE*";

const PROGRAMS: &[Program] = &[
    Program {
        package: Package {
            name: "kcalc",
            path: "pool/universe/k/kcalc/kcalc_26.08.3.orig.tar.xz",
            sha256: "234817c21817d604da78e204bd040027a7dad390bd67ecd38cd819135f6d7736",
            settings: &[],
        },
        target: "kcalc",
        icon: "icons/128-apps-accessories-calculator.png",
        plugins: "",
        share: &[],
        has_own_plugins: false,
    },
    Program {
        // Its other plugins need programs such as `unrar`.
        package: Package {
            name: "ark",
            path: "pool/universe/a/ark/ark_26.08.3.orig.tar.xz",
            sha256: "97063f4f714ceb76ce02b9ed806c3177216b3a39f6ddd05980d2dbb3f8c7ca7a",
            settings: &[
                "BUILD_DOC=OFF",
                "MINUX_SKIP=plugins/cli7zplugin;plugins/cliarjplugin;plugins/clirarplugin;plugins/cliunarchiverplugin;plugins/clizipplugin",
            ],
        },
        target: "ark",
        icon: "app/icons/128-apps-ark.png",
        plugins: "plugins/kerfuffle/*;plugins/kf6/parts/libarkpart",
        share: &[],
        has_own_plugins: true,
    },
    Program {
        package: Package {
            name: "gwenview",
            path: "pool/universe/g/gwenview/gwenview_26.08.3.orig.tar.xz",
            sha256: "14cd907c8290e49450e2e26dd894854eaed3a7d5dc383c744ab7cc4728ea2bee",
            settings: &[
                "GWENVIEW_IMAGEANNOTATOR=OFF",
                "GWENVIEW_NO_WAYLAND_GESTURES=ON",
                "GWENVIEW_SEMANTICINFO_BACKEND=None",
                "MINUX_SKIP=importer;part",
                "WITHOUT_X11=ON",
            ],
        },
        target: "gwenview",
        icon: "icons/128-apps-gwenview.png",
        plugins: "",
        share: &[],
        has_own_plugins: false,
    },
    Program {
        // The skipped plugins need other programs, whole directories or a server.
        package: Package {
            name: "kate",
            path: "pool/universe/k/kate/kate_26.08.3.orig.tar.xz",
            sha256: "e929ad9dd8aeebb9c6269dbde523b80a7aeedb853855eb326e28fc3f9e6d71c2",
            settings: &[
                "ENABLE_PCH=OFF",
                "MINUX_FIND=QuickWidgets",
                "MINUX_SKIP=apps/kwrite;addons/backtracebrowser;addons/cmake-tools;addons/compiler-explorer;addons/eslint;addons/externaltools;addons/filebrowser;addons/format;addons/gdbplugin;addons/git-blame;addons/kate-ctags;addons/katebuild-plugin;addons/kategpgplugin;addons/katesql;addons/konsole;addons/lspclient;addons/preview;addons/project;addons/rbql;addons/replicode;addons/template;addons/textfilter",
            ],
        },
        target: "kate-bin",
        icon: "apps/kate/icons/unix/128-apps-kate.png",
        plugins: "plugins/kf6/ktexteditor/*",
        share: &[],
        has_own_plugins: true,
    },
    Program {
        package: Package {
            name: "okular",
            path: "pool/universe/o/okular/okular_26.08.3.orig.tar.xz",
            sha256: "8db527297b4e6aa17b3063739f8e1a4fe206691428ffc4ff544053e111187412",
            settings: &[
                "FORCE_NOT_REQUIRED_DEPENDENCIES=KF6Wallet;KF6DocTools;KF6Purpose;Qt6TextToSpeech;Phonon4Qt6;LibSpectre;KExiv2Qt6;DjVuLibre;EPub;Discount",
                "CMAKE_DISABLE_FIND_PACKAGE_Qt6TextToSpeech=ON",
            ],
        },
        target: "okular",
        icon: "icons/128-apps-okular.png",
        plugins: "plugins/okular_generators/*;plugins/kf6/parts/okularpart",
        share: &[],
        has_own_plugins: true,
    },
    Program {
        package: Package {
            name: "elisa",
            path: "pool/universe/e/elisa-player/elisa-player_26.08.3.orig.tar.xz",
            sha256: "1f1ad0cffcf3a11643b9f07d6ec4f1faa0067045252a75a544116b74eb8d5804",
            settings: &["MINUX_QML=ON"],
        },
        target: "elisa",
        icon: "icons/128-apps-elisa.png",
        plugins: "\
            plugins/kf6/kfilemetadata/*taglib*;\
            plugins/kf6/kirigami/*;\
            plugins/multimedia/*ffmpeg*;\
            plugins/sqldrivers/*;\
            qml/Qt/labs/folderlistmodel/*;\
            qml/Qt/labs/platform/*;\
            qml/Qt/labs/qmlmodels/*;\
            qml/QtCore/*;\
            qml/QtQml/*;\
            qml/QtQuick/*;\
            qml/org/kde/breeze/*;\
            qml/org/kde/config/*;\
            qml/org/kde/coreaddons/*;\
            qml/org/kde/desktop/*;\
            qml/org/kde/iconthemes/*;\
            qml/org/kde/ki18n/*;\
            qml/org/kde/kirigami/*;\
            qml/org/kde/kirigamiaddons/components/*;\
            qml/org/kde/kirigamiaddons/dateandtime/*;\
            qml/org/kde/kirigamiaddons/delegates/*;\
            qml/org/kde/kirigamiaddons/formcard/*;\
            qml/org/kde/kirigamiaddons/private/*;\
            qml/org/kde/kirigamiaddons/treeview/*;\
            qml/org/kde/kitemmodels/*;\
            qml/org/kde/qqc2desktopstyle/*;\
            qml/org/kde/sonnet/*",
        share: &[],
        has_own_plugins: false,
    },
    Program {
        package: Package {
            name: "kdenlive",
            path: "pool/universe/k/kdenlive/kdenlive_26.08.3.orig.tar.xz",
            sha256: "4bfa3dc856ecabd1f1b3283741591350e33fd0141f878bcf6331450ee4adcaee",
            settings: &[
                "USE_DBUS=OFF",
                "BUILD_RUN_QMLLINT=OFF",
                "MINUX_WITHOUT=Canberra",
                "MINUX_QML=ON",
            ],
        },
        target: "kdenlive",
        icon: "data/icons/128-apps-kdenlive.png",
        plugins: "\
            plugins/kf6/kirigami/*;\
            plugins/multimedia/*ffmpeg*;\
            qml/Qt/labs/folderlistmodel/*;\
            qml/Qt/labs/platform/*;\
            qml/Qt/labs/qmlmodels/*;\
            qml/QtCore/*;\
            qml/QtMultimedia/*;\
            qml/QtQml/*;\
            qml/QtQuick/*;\
            qml/org/kde/breeze/*;\
            qml/org/kde/desktop/*;\
            qml/org/kde/iconthemes/*;\
            qml/org/kde/ki18n/*;\
            qml/org/kde/kirigami/*;\
            qml/org/kde/qqc2desktopstyle/*;\
            qml/org/kde/sonnet/*",
        share: &["mlt-7"],
        has_own_plugins: false,
    },
];

/// Where each program has a directory with what goes into its `.hatpak`.
const PACKED: &str = "packed";

/// The name and the version of each program.
pub fn hatpaks() -> impl Iterator<Item = Result<(&'static str, String)>> {
    PROGRAMS.iter().map(|program| {
        let name = program.package.name;
        let about = fs::read_to_string(ours(name).join("about"))?;
        let about = About::parse(&about).map_err(|why| format!("{name}: {why}"))?;
        Ok((name, about.version.to_owned()))
    })
}

/// The files for the `.hatpak` of a program, if it's one of these.
pub fn hatpak(name: &str) -> Result<Option<Vec<Entry>>> {
    if !PROGRAMS.iter().any(|program| program.package.name == name) {
        return Ok(None);
    }
    let place = prebuilt::get(&prebuilt::HATPAKS, || Ok(build()?.place))?;
    let packed = place.join(PACKED).join(name);
    let stripped = place.join(name).with_extension("stripped");
    qt::strip(&packed.join("bin").join(name), &stripped)?;
    let mut files = below("share/", entries(&packed.join("share"))?);
    files.retain(|entry| entry.contents.is_some());
    for (path, file) in [
        ("about".to_owned(), ours(name).join("about")),
        (format!("bin/{name}"), stripped),
        (
            format!("{NEEDS}/{name}.needs"),
            ours(name).join(name).with_extension("needs"),
        ),
    ] {
        let contents = Some(fs::read(file)?);
        files.push(Entry { path, contents });
    }
    Ok(Some(files))
}

/// Builds everything here, and says what of it hatpaks need.
pub fn contents() -> Result<prebuilt::Contents> {
    let place = build()?.place;
    let programs = PROGRAMS.iter().map(|program| {
        let name = program.package.name;
        (format!("{PACKED}/{name}/bin/{name}"), place.join(name))
    });
    let programs = programs.collect();
    Ok(prebuilt::Contents {
        place,
        files: vec![PACKED.to_owned()],
        programs,
        path: vec![qt::programs()],
    })
}

fn ours(name: &str) -> PathBuf {
    root().join("user/kde/programs").join(name)
}

/// Builds what is missing.
fn build() -> Result<Build> {
    let desktop = super::build(None)?;
    let place = desktop.place.with_file_name("kde-programs");
    let tree = place.join("root");
    let patches = root().join("user/kde/programs/patches");
    let mut keys = BTreeMap::new();
    let all = PROGRAMS.iter().map(|program| &program.package);
    for package in LIBRARIES.iter().chain(all) {
        keys.insert(package.name, source(&desktop.sources, &patches, package)?);
    }
    let glue = root().join("user/kde/glue");
    let mut settings = settings(&desktop.tools, &desktop.place, &tree, &glue);
    settings.push(format!(
        "KATEHIGHLIGHTINGINDEXER_EXECUTABLE={}",
        place.join("host/bin/katehighlightingindexer").display()
    ));
    settings.push(format!("CMAKE_INCLUDE_PATH={}/usr/include", tree.display()));
    settings.push(format!("CMAKE_LIBRARY_PATH={}/usr/lib", tree.display()));

    // The programs have to be built again with another desktop below them.
    let below = fs::read_to_string(desktop.place.join("done"))?;
    let below_file = place.join("desktop");
    if !fs::read_to_string(&below_file).is_ok_and(|old| old == below) {
        // Only what is installed. Ninja sees which files are other ones now.
        if tree.exists() {
            fs::remove_dir_all(&tree)?;
        }
        forget(&place.join("done"))?;
        copy(&desktop.tree, &tree)?;
        fs::write(&below_file, &below)?;
    }
    let mut parts = keys.values().map(String::as_str).collect::<String>();
    parts += &settings.concat();
    parts += &below;
    parts += include_str!("programs.rs");
    for name in FROM_RECIPES {
        parts += &fs::read_to_string(root().join("recipes").join(name).join("recipe.toml"))?;
    }
    for package in LIBRARIES {
        parts += &fs::read_to_string(patches.join(package.name).with_extension("patch"))
            .unwrap_or_default();
    }
    let state = hash_of(parts.as_bytes());
    let mut build = Build {
        tools: desktop.tools,
        sources: desktop.sources,
        place,
        tree,
        settings,
        keys,
    };
    let mut packages = build
        .tools
        .packages
        .take()
        .unwrap_or_default()
        .into_os_string();
    packages.push(":");
    packages.push(build.tree.join("usr/lib/pkgconfig"));
    build.tools.packages = Some(packages.into());

    let done = build.place.join("done");
    if !fs::read_to_string(&done).is_ok_and(|old| old == state) {
        build.tools_for_this_computer()?;
        for library in recipes::libraries(FROM_RECIPES)? {
            sysroot::copy(&library, &build.tree.join("usr"))?;
        }
        for package in LIBRARIES {
            println!("Building {}", package.name);
            build.package(package, &[], &below)?;
        }
    }
    for program in PROGRAMS {
        build.program(program, &below)?;
    }
    fs::write(done, state)?;
    Ok(build)
}

impl Build {
    fn tools_for_this_computer(&self) -> Result<()> {
        let build = self.place.join("host");
        self.start(&build, &["kf6-syntax-highlighting"])?;
        let sources = format!("KDE={}", self.sources.display());
        let settings = [HOST_SETTINGS, &[&sources]].concat();
        let tools = root().join("user/kde/programs/tools");
        self.tools.configure_host(&tools, &build, &settings)?;
        self.tools.build(&build, &[])
    }

    fn program(&self, program: &Program, key: &str) -> Result<()> {
        let package = &program.package;
        let name = package.name;
        let directory = self.place.join(name);
        self.tools.forget_old(&directory.join("bin").join(name))?;
        println!("Building {name}");
        if program.has_own_plugins {
            self.package(package, &[], key)?;
        }
        let target = format!("MINUX_PROGRAMS={}", program.target);
        let plugins = format!("MINUX_PLUGINS={PLUGINS};{}", program.plugins);
        self.package(package, &[&target, &plugins], key)?;

        // Only what belongs to the program itself.
        let to = self.place.join(PACKED).join(name);
        if to.exists() {
            fs::remove_dir_all(&to)?;
        }
        for directory in ["bin", "share/applications", "share/icons"] {
            fs::create_dir_all(to.join(directory))?;
        }
        let usr = self.tree.join("usr");
        // With the time of the program, so that nobody strips it again.
        let mut keep = std::process::Command::new("cp");
        keep.arg("-p");
        keep.arg(usr.join("bin").join(name)).arg(to.join("bin"));
        crate::check(&mut keep)?;
        // It finds this through `XDG_DATA_DIRS`.
        for own in [&name].into_iter().chain(program.share) {
            let own_files = usr.join("share").join(own);
            if own_files.exists() {
                copy(&own_files, &to.join("share").join(own))?;
            }
        }
        fs::copy(
            self.sources.join(name).join(program.icon),
            to.join(format!("share/icons/{name}.png")),
        )?;
        fs::write(
            to.join(format!("share/applications/{name}.desktop")),
            menu_entry(name, &usr.join("share/applications"))?,
        )?;
        Ok(())
    }
}

/// The program's own entry for the menu. Okular has one more for each kind of file that it
/// opens, which all go into this one.
fn menu_entry(name: &str, applications: &Path) -> Result<String> {
    let main = fs::read_to_string(applications.join(format!("org.kde.{name}.desktop")))?;
    let types = |text: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix("MimeType="));
        line.unwrap_or_default().to_owned()
    };
    let mut all: Vec<String> = Vec::new();
    let mut files: Vec<_> = entries(applications)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let start = format!("{name}Application_");
    let others = files.iter().filter(|entry| entry.path.starts_with(&start));
    let others =
        others.map(|entry| String::from_utf8_lossy(entry.contents.as_deref().unwrap_or_default()));
    let texts = [main.as_str().into()].into_iter().chain(others);
    for text in texts {
        // Nobody can hand a whole directory to a program.
        let kinds = types(&text);
        let kinds = kinds.split(';');
        for kind in kinds.filter(|kind| !["", "inode/directory"].contains(kind)) {
            if !all.iter().any(|other| other == kind) {
                all.push(kind.to_owned());
            }
        }
    }
    let mut entry = String::new();
    for line in main.lines().filter(|line| !line.starts_with("MimeType=")) {
        entry += &format!("{line}\n");
        if line == "[Desktop Entry]" && !all.is_empty() {
            entry += &format!("MimeType={};\n", all.join(";"));
        }
    }
    Ok(entry)
}

/// Copies with the times of the files, so that Ninja builds nothing again without a reason.
fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    let mut command = std::process::Command::new("cp");
    command.args(["-a", "--reflink=auto", "--"]);
    crate::check(command.arg(from.join(".")).arg(to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use start_page::Needs;

    #[test]
    fn describes_hatpaks() {
        for (program, about) in PROGRAMS.iter().zip(hatpaks()) {
            let (name, version) = about.unwrap();
            // Ours can have another number behind that of its makers.
            let file = program.package.path.rsplit('/').next().unwrap();
            let theirs = file.split_once('_').unwrap().1;
            let theirs = theirs.split_once(".orig").unwrap().0;
            assert!(version.starts_with(theirs), "{name}");
            let needs = ours(name).join(name).with_extension("needs");
            let needs = fs::read_to_string(needs).unwrap();
            let needs = Needs::parse(&needs).unwrap();
            // Nothing in the list that nobody can allow.
            assert_eq!(needs.only().count(), needs.for_download().only().count());
        }
    }
}
