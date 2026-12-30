//! The packages of KDE, in the order they get built. The addresses are those of Ubuntu's
//! copies of what KDE and Qt released, because that server keeps every old file.

pub struct Package {
    pub name: &'static str,
    /// Below [`super::SERVER`], or a whole address.
    pub path: &'static str,
    pub sha256: &'static str,
    /// For CMake, without the `-D`.
    pub settings: &'static [&'static str],
}

pub const PACKAGES: &[Package] = &[
    Package {
        name: "qt6-shadertools",
        path: "pool/universe/q/qt6-shadertools/qt6-shadertools_6.11.2.orig.tar.xz",
        sha256: "805046b8b7757665586890b375940047e874ae3ab00adb6d3f2b38fc6b200b1c",
        settings: &[],
    },
    Package {
        name: "qt6-svg",
        path: "pool/universe/q/qt6-svg/qt6-svg_6.11.2.orig.tar.xz",
        sha256: "d594337feca84c26fb67fe87b85e6a5c12fda404b611d905f9d138210c311876",
        settings: &[],
    },
    Package {
        name: "qt6-declarative",
        path: "pool/universe/q/qt6-declarative/qt6-declarative_6.11.2+dfsg.orig.tar.xz",
        sha256: "c769019a1ff611999e8e571484c17c4b3f5d95e10b67bb10e5400af3e80b6158",
        settings: &[
            "FEATURE_qml_jit=OFF",
            "FEATURE_qml_debug=OFF",
            "FEATURE_qml_ssl=OFF",
            "FEATURE_quick_designer=OFF",
            "FEATURE_quick_vectorimage=OFF",
            "QT_UNITY_BUILD=ON",
            "FEATURE_qml_preview=OFF",
            "FEATURE_qml_profiler=OFF",
            "FEATURE_quickcontrols2_imagine=OFF",
            "FEATURE_quickcontrols2_material=OFF",
            "FEATURE_quickcontrols2_universal=OFF",
            "FEATURE_quickcontrols2_fluentwinui3=OFF",
            "FEATURE_quickcontrols2_ios=OFF",
            "FEATURE_quickcontrols2_macos=OFF",
            "FEATURE_quickcontrols2_windows=OFF",
        ],
    },
    Package {
        name: "kf6-extra-cmake-modules",
        path: "pool/universe/k/kf6-extra-cmake-modules/kf6-extra-cmake-modules_6.30.0.orig.tar.xz",
        sha256: "22c9f7ff930dae7329faebf2942d2424f4a298c43bb3f11e217be6b12f227f6e",
        settings: &["BUILD_DOC=OFF", "BUILD_HTML_DOCS=OFF", "BUILD_MAN_DOCS=OFF"],
    },
    Package {
        name: "plasma-wayland-protocols",
        path: "pool/universe/p/plasma-wayland-protocols/plasma-wayland-protocols_1.23.0.orig.tar.xz",
        sha256: "16c5ad917bde2ed795942dacba76654819ddc6a1566842325ef34e0b553ef138",
        settings: &[],
    },
    Package {
        name: "kf6-kconfig",
        path: "pool/universe/k/kf6-kconfig/kf6-kconfig_6.30.0.orig.tar.xz",
        sha256: "0e98bac324cd716849202d4b246a948e363d6792a8eb09c78417cdde9559f56e",
        settings: &[],
    },
    Package {
        name: "kf6-kcoreaddons",
        path: "pool/universe/k/kf6-kcoreaddons/kf6-kcoreaddons_6.30.0.orig.tar.xz",
        sha256: "cc68fe15beb0fca2036cff8742f468c1345406bf99793fffacbf8f2a3f89bc4b",
        settings: &["HAVE_DLADDR=OFF"],
    },
    Package {
        name: "kf6-ki18n",
        path: "pool/universe/k/kf6-ki18n/kf6-ki18n_6.30.0.orig.tar.xz",
        sha256: "dfbfc8af89b3bc68810b094bf87746db87c3eeb35b75caeb1882681ebed563bd",
        settings: &[],
    },
    Package {
        name: "kf6-karchive",
        path: "pool/universe/k/kf6-karchive/kf6-karchive_6.30.0.orig.tar.xz",
        sha256: "4cf89d91e429d2ece3110e78f7ef7011952b0412cb15011329516b46f21e98e2",
        settings: &[
            "WITH_BZIP2=OFF",
            "WITH_LIBLZMA=OFF",
            "WITH_OPENSSL=OFF",
            "WITH_LIBZSTD=OFF",
        ],
    },
    Package {
        name: "kf6-kcodecs",
        path: "pool/universe/k/kf6-kcodecs/kf6-kcodecs_6.30.0.orig.tar.xz",
        sha256: "a42c79ff3237b73789d1c63cdfd848c0d59671ce5e93723a2efa128f00cb3450",
        settings: &[],
    },
    Package {
        name: "kf6-kdbusaddons",
        path: "pool/universe/k/kf6-kdbusaddons/kf6-kdbusaddons_6.30.0.orig.tar.xz",
        sha256: "063ef80460f76d86dc4b033ef04b65b69ba82ee0de410440fe609465e7f5a997",
        settings: &[],
    },
    Package {
        name: "kf6-kguiaddons",
        path: "pool/universe/k/kf6-kguiaddons/kf6-kguiaddons_6.30.0.orig.tar.xz",
        sha256: "e98864228d1c5e23f3428025eb9928697374fdc3eddebb3a9dec570de028a62d",
        settings: &["WITH_X11=OFF", "BUILD_GEO_SCHEME_HANDLER=OFF"],
    },
    Package {
        name: "kf6-kwidgetsaddons",
        path: "pool/universe/k/kf6-kwidgetsaddons/kf6-kwidgetsaddons_6.30.0.orig.tar.xz",
        sha256: "ab1333c258678caa7562120a1c03bb71779f7232f1a0e75b9525d921dee3e0a3",
        settings: &[],
    },
    Package {
        name: "kf6-kitemviews",
        path: "pool/universe/k/kf6-kitemviews/kf6-kitemviews_6.30.0.orig.tar.xz",
        sha256: "9452f2b0cc5dd0214b88c4ce33297866be89af4177af14f5390cfb616e49c153",
        settings: &[],
    },
    Package {
        name: "kf6-kitemmodels",
        path: "pool/universe/k/kf6-kitemmodels/kf6-kitemmodels_6.30.0.orig.tar.xz",
        sha256: "f807e5b37aa913d2563ee1a21b2bce7d34495f32f38c7f35f16262d736bdfd55",
        settings: &[],
    },
    Package {
        name: "kf6-kcolorscheme",
        path: "pool/universe/k/kf6-kcolorscheme/kf6-kcolorscheme_6.30.0.orig.tar.xz",
        sha256: "a4128e82e47cd474c777754c4dd8af28a00a57ecf388da1a62f8173d898890d0",
        settings: &[],
    },
    Package {
        name: "kf6-kcompletion",
        path: "pool/universe/k/kf6-kcompletion/kf6-kcompletion_6.30.0.orig.tar.xz",
        sha256: "96ad9c429ca53b830359c45614ca4c32ed6b759f3023f1b3db1650ba1c19bd58",
        settings: &[],
    },
    Package {
        name: "kf6-kwindowsystem",
        path: "pool/universe/k/kf6-kwindowsystem/kf6-kwindowsystem_6.30.0.orig.tar.xz",
        sha256: "639a501b877446b19905399d27e2be2b6ebb0bb481abe3209dc4d535a12e12ca",
        settings: &["KWINDOWSYSTEM_X11=OFF"],
    },
    Package {
        name: "kf6-kcrash",
        path: "pool/universe/k/kf6-kcrash/kf6-kcrash_6.30.0.orig.tar.xz",
        sha256: "b17f8242309e1502119c48b1ef5059a396a3068596a84fb79fdef6d9e2cd4f49",
        settings: &["WITH_X11=OFF"],
    },
    Package {
        name: "kf6-kconfigwidgets",
        path: "pool/universe/k/kf6-kconfigwidgets/kf6-kconfigwidgets_6.30.0.orig.tar.xz",
        sha256: "6efd9fc7786a7e979b32904aeadf1d2d8e69a5da110f8ebd45f95ec02de41f77",
        settings: &[],
    },
    Package {
        name: "kf6-breeze-icons",
        path: "pool/universe/k/kf6-breeze-icons/kf6-breeze-icons_6.30.0.orig.tar.xz",
        sha256: "93866c19791838fc9757b305e010e23bb38cb5f201e4ecc96cc8ef5f1173ebe6",
        settings: &["WITH_ICON_GENERATION=OFF", "WITH_ICONS_LIBRARY=OFF"],
    },
    Package {
        name: "kf6-kiconthemes",
        path: "pool/universe/k/kf6-kiconthemes/kf6-kiconthemes_6.30.0.orig.tar.xz",
        sha256: "c0c684823d0e087f35168cd79f1053fd358bb8fb47b27996a11c7d7ee3da6f4d",
        settings: &["USE_BreezeIcons=OFF"],
    },
    Package {
        name: "kf6-kglobalaccel",
        path: "pool/universe/k/kf6-kglobalaccel/kf6-kglobalaccel_6.30.0.orig.tar.xz",
        sha256: "e532ebd4cbfc8d6d79c6c38c556f1871315fedae8db2b69b574b9c496f171473",
        settings: &[],
    },
    Package {
        name: "kf6-kxmlgui",
        path: "pool/universe/k/kf6-kxmlgui/kf6-kxmlgui_6.30.0.orig.tar.xz",
        sha256: "10fb8a0f7b874248ff60d9a8ee4e1f06a0efcf01b0d34d7635dfff86e848c352",
        settings: &[],
    },
    Package {
        name: "kf6-knotifications",
        path: "pool/universe/k/kf6-knotifications/kf6-knotifications_6.30.0.orig.tar.xz",
        sha256: "09ad50570b26aada0408bb9ccfaabf629c56ec89a9972c8b0e155ab780f577cf",
        settings: &[],
    },
    Package {
        name: "kf6-kservice",
        path: "pool/universe/k/kf6-kservice/kf6-kservice_6.30.0.orig.tar.xz",
        sha256: "e63062504ede4ebfda4c93e3484a63817731e1157cdcac6e33fb47fe6abc1657",
        settings: &[],
    },
    Package {
        name: "kf6-solid",
        path: "pool/universe/k/kf6-solid/kf6-solid_6.30.0.orig.tar.xz",
        sha256: "bdbfdc9f26b87e12b951097825af2956f2dee3f14c701d780277b69701f2c74e",
        settings: &["MINUX_WITHOUT=BISON;FLEX"],
    },
    Package {
        name: "kf6-kjobwidgets",
        path: "pool/universe/k/kf6-kjobwidgets/kf6-kjobwidgets_6.30.0.orig.tar.xz",
        sha256: "bf36e3619df1c6ad3d900bd36433d97ab295be41c1cc401ff0e766380788bbae",
        settings: &[],
    },
    Package {
        name: "kf6-kbookmarks",
        path: "pool/universe/k/kf6-kbookmarks/kf6-kbookmarks_6.30.0.orig.tar.xz",
        sha256: "680120f09929d51da0a65e96a1f7d20ffbbdd2795a165719b0d07e00475e77c4",
        settings: &[],
    },
    Package {
        name: "kf6-kauth",
        path: "pool/universe/k/kf6-kauth/kf6-kauth_6.30.0.orig.tar.xz",
        sha256: "60b75e02abc2bfbb247c586e3ab94def7ecd7b4e1ddb8260358951d84d9ea8c9",
        settings: &["KAUTH_BACKEND_NAME=FAKE"],
    },
    Package {
        name: "kf6-sonnet",
        path: "pool/universe/k/kf6-sonnet/kf6-sonnet_6.30.0.orig.tar.xz",
        sha256: "1574ef5c17f38e315de104b94580ccc1b7ec1db2650cb4bace2e14159bf61e10",
        settings: &["SONNET_NO_BACKENDS=ON"],
    },
    Package {
        name: "kf6-kio",
        path: "pool/universe/k/kf6-kio/kf6-kio_6.30.0.orig.tar.xz",
        sha256: "c19cbd4878347b67a9e05ee6541083f51dd90f9e58ee245b4d7634e09f9c04b2",
        settings: &[],
    },
    Package {
        name: "kf6-kparts",
        path: "pool/universe/k/kf6-kparts/kf6-kparts_6.30.0.orig.tar.xz",
        sha256: "99f5a0e3a4da10e1a0fbfb505ae966cd87627f887dd07929a920afe41c862ac0",
        settings: &[],
    },
    Package {
        name: "kf6-kpackage",
        path: "pool/universe/k/kf6-kpackage/kf6-kpackage_6.30.0.orig.tar.xz",
        sha256: "58939af0c553f24963652e10d248e2f8f2b2ca2b87dc26d3220675ed0cf33019",
        settings: &[],
    },
    Package {
        name: "kf6-attica",
        path: "pool/universe/k/kf6-attica/kf6-attica_6.30.0.orig.tar.xz",
        sha256: "3eec8d2d9c77ad5f7cfd38e44e4b1492c5d0dec695b13f711c09f7d6187c276c",
        settings: &[],
    },
    Package {
        name: "kf6-syndication",
        path: "pool/universe/k/kf6-syndication/kf6-syndication_6.30.0.orig.tar.xz",
        sha256: "2d44e45b05766d342d3fe19e92d2b039c916a7a83f9e4dff0f9fa15860e140ee",
        settings: &[],
    },
    Package {
        name: "kf6-kirigami",
        path: "pool/universe/k/kf6-kirigami/kf6-kirigami_6.30.0.orig.tar.xz",
        sha256: "6de811e559c20dc1086c0cf2c34bb98712dbe4d45f960c62c3c3f887332c95f8",
        settings: &[],
    },
    Package {
        name: "kf6-knewstuff",
        path: "pool/universe/k/kf6-knewstuff/kf6-knewstuff_6.30.0.orig.tar.xz",
        sha256: "85408768b5c3f4b0b51ee6a14ae73fea263f451404e266e286c55e0c17e44037",
        settings: &[],
    },
    Package {
        name: "kf6-kcmutils",
        path: "pool/universe/k/kf6-kcmutils/kf6-kcmutils_6.30.0.orig.tar.xz",
        sha256: "0159f80d030ac250b0b353113a55c013ed7e38cb0b678df44d2f0d0b2aca944c",
        settings: &[],
    },
    Package {
        name: "kf6-kfilemetadata",
        path: "pool/universe/k/kf6-kfilemetadata/kf6-kfilemetadata_6.30.0.orig.tar.xz",
        sha256: "5e14cd8e395e927042cb3eb7cff47e0effda5e8bf2520cf18d1082a9403b2e62",
        settings: &[],
    },
    Package {
        name: "kf6-ktextwidgets",
        path: "pool/universe/k/kf6-ktextwidgets/kf6-ktextwidgets_6.30.0.orig.tar.xz",
        sha256: "b06b11bb727bf9c3578797b1e40daad5f48e10433e456a337f1c40b4082879c8",
        settings: &["WITH_TEXT_TO_SPEECH=OFF"],
    },
    Package {
        name: "kf6-kstatusnotifieritem",
        path: "pool/universe/k/kf6-kstatusnotifieritem/kf6-kstatusnotifieritem_6.30.0.orig.tar.xz",
        sha256: "373fb23fe6a5c0c5c755c473e7cf272796ea59891c05157c3a7e9607a4c4af4f",
        settings: &[],
    },
    Package {
        name: "kdecoration",
        path: "pool/universe/k/kdecoration/kdecoration_6.7.5.orig.tar.xz",
        sha256: "7ff1fe2854ca08a21a1ba47f1b0c97d12ea24f1db618631319cba4023ca53d86",
        settings: &[],
    },
    Package {
        name: "breeze",
        path: "pool/universe/b/breeze/breeze_6.7.5.orig.tar.xz",
        sha256: "aa05c0c31c852ed5b137327e7798fd763a54c643875d5d8070625475e0af6976",
        settings: &[
            "BUILD_QT5=OFF",
            "BUILD_CURSOR=OFF",
            "BUILD_WITH_QTQUICK=OFF",
            "WITH_DECORATIONS=ON",
            "WITH_WALLPAPERS=OFF",
        ],
    },
    Package {
        name: "plasma-integration",
        path: "pool/universe/p/plasma-integration/plasma-integration_6.7.5.orig.tar.xz",
        sha256: "0786c49f2f357744e0f4cfda49f55284faa1a97da85a667ca6cf1d8ab07aff89",
        settings: &["BUILD_QT5=OFF"],
    },
    Package {
        name: "icu",
        path: "pool/main/i/icu/icu_79.1.orig.tar.gz",
        sha256: "a1230e023f3f1d678cd6c490efaf65fbceca8bcc368892b0e639665d71b790b6",
        settings: &[],
    },
    Package {
        name: "kf6-kpty",
        path: "pool/universe/k/kf6-kpty/kf6-kpty_6.30.0.orig.tar.xz",
        sha256: "ad66149c20470de29d483f0ccdcb057d42ccf778f3f8cc8e68aefca5380bace7",
        settings: &["CMAKE_DISABLE_FIND_PACKAGE_UTEMPTER=ON"],
    },
    Package {
        name: "kf6-knotifyconfig",
        path: "pool/universe/k/kf6-knotifyconfig/kf6-knotifyconfig_6.30.0.orig.tar.xz",
        sha256: "4a133decdb0d3731dbaa1d3625b30f057089e5c59c8326ff88a047cef35b2efb",
        settings: &["MINUX_WITHOUT=Canberra"],
    },
    Package {
        name: "konsole",
        path: "pool/universe/k/konsole/konsole_26.08.3.orig.tar.xz",
        sha256: "3189d1d048300fbe0628eab001b8ea11bfd6fe4fb6c0bbabc7c5aa0461dad430",
        settings: &[
            // On the bus, it lets other programs type into its shells.
            "USE_DBUS=OFF",
            "ENABLE_PLUGIN_QUICKCOMMANDS=OFF",
            "ENABLE_PLUGIN_SSHMANAGER=OFF",
            "WITH_LIBSSH=OFF",
            "MINUX_WITHOUT=Canberra;ICU;Qt6Multimedia",
            "MINUX_PROGRAMS=konsole",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*",
        ],
    },
    Package {
        name: "dolphin",
        path: "pool/universe/d/dolphin/dolphin_26.08.3.orig.tar.xz",
        sha256: "8d73851ba561f81b9aa27bba53157a59d9eeaa548fd82f0c9c2167b5a7c4a65d",
        settings: &[
            "MINUX_PROGRAMS=dolphin",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kio/libkio_trash;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             plugins/kf6/kio_dnd/*",
        ],
    },
    Package {
        name: "kf6-kdeclarative",
        path: "pool/universe/k/kf6-kdeclarative/kf6-kdeclarative_6.30.0.orig.tar.xz",
        sha256: "7ec3583a2cf2cd7143e39936ffb39e22d20563f4c87a8462e0e9d12c59ea89a6",
        settings: &[],
    },
    Package {
        name: "kf6-ksvg",
        path: "pool/universe/k/kf6-ksvg/kf6-ksvg_6.30.0.orig.tar.xz",
        sha256: "7b7aba4e9baa88bfb303977e139e8a105b5cd243443029ee773954307b51eb91",
        settings: &[],
    },
    Package {
        name: "kf6-kquickcharts",
        path: "pool/universe/k/kf6-kquickcharts/kf6-kquickcharts_6.30.0.orig.tar.xz",
        sha256: "9fe8c0c78ffd23ccfb99cc36477550a229c114ad057def938f38cdec35f82ab1",
        settings: &[],
    },
    Package {
        name: "kf6-qqc2-desktop-style",
        path: "pool/universe/k/kf6-qqc2-desktop-style/kf6-qqc2-desktop-style_6.30.0.orig.tar.xz",
        sha256: "74c6402fa697a76254e1c68ebd86136be49e03fad86482e86a27e5478f662c41",
        settings: &[],
    },
    Package {
        name: "kf6-krunner",
        path: "pool/universe/k/kf6-krunner/kf6-krunner_6.30.0.orig.tar.xz",
        sha256: "0885d0936aec6dc8553c673f1c685013e345b933a52812a07c5bddd1eebdb551",
        settings: &[],
    },
    Package {
        name: "kf6-kidletime",
        path: "pool/universe/k/kf6-kidletime/kf6-kidletime_6.30.0.orig.tar.xz",
        sha256: "22873204292ddb757e5a0a57004c57debe1285cd0fd4e796d07e9de2402e60c3",
        settings: &[],
    },
    Package {
        name: "kf6-kunitconversion",
        path: "pool/universe/k/kf6-kunitconversion/kf6-kunitconversion_6.30.0.orig.tar.xz",
        sha256: "3dcaa45875bab5a2dcadc34cf57cf06689b8d86ff40e20fee01ca2b18987175f",
        settings: &[],
    },
    Package {
        name: "kf6-kholidays",
        path: "pool/universe/k/kf6-kholidays/kf6-kholidays_6.30.0.orig.tar.xz",
        sha256: "02bfbc33296fe86b364491f6d5cad9d83360bb4fdd2923386a325b309eac0b9b",
        settings: &["MINUX_WITHOUT=BISON;FLEX"],
    },
    Package {
        name: "kwayland",
        path: "pool/universe/k/kwayland/kwayland_6.7.5.orig.tar.xz",
        sha256: "8d4c83524919dc87b5dec546d0fb14c591c03957888cb7b240a4a9d1bbdc8269",
        settings: &[],
    },
    Package {
        name: "plasma-activities",
        path: "pool/universe/p/plasma-activities/plasma-activities_6.7.5.orig.tar.xz",
        sha256: "d93f31b6f33733ad3803098f4f622e55e3ef52cb5cd97e621a7b803e6f0e3f7c",
        settings: &[],
    },
    Package {
        name: "plasma-activities-stats",
        path: "pool/universe/p/plasma-activities-stats/plasma-activities-stats_6.7.5.orig.tar.xz",
        sha256: "9896396e29d5841c7a0f42814ced01ab58fcad406a552ddee2c950f205549acf",
        settings: &[],
    },
    Package {
        name: "libplasma",
        path: "pool/universe/libp/libplasma/libplasma_6.7.5.orig.tar.xz",
        sha256: "27b28823254aa489c094c40a314ce1575fd7906eeb521e636bb8fd2dc2981f2f",
        settings: &[],
    },
    Package {
        name: "layer-shell-qt",
        path: "pool/universe/l/layer-shell-qt/layer-shell-qt_6.7.5.orig.tar.xz",
        sha256: "ccdcfec7081ca956f7a52c9113a4df3a226575bfbe98b56a2a9a4d7d7e19e8f0",
        settings: &[],
    },
    Package {
        name: "libkscreen",
        path: "pool/universe/libk/libkscreen/libkscreen_6.7.5.orig.tar.xz",
        sha256: "df317e03acfadfcbc68981b78131750103fadf4d5c5df6368c9e91e698677219",
        settings: &[],
    },
    Package {
        name: "plasma5support",
        path: "pool/universe/p/plasma5support/plasma5support_6.7.5.orig.tar.xz",
        sha256: "dcd58d280b9c3f9570b1790134f692374ecae633cd15c60b1ee76947d5543e80",
        settings: &["WITH_X11=OFF"],
    },
    Package {
        name: "knighttime",
        path: "pool/universe/k/knighttime/knighttime_6.7.5.orig.tar.xz",
        sha256: "5cb23e736e4be4952e63c855cfb45850e1085d650e67b7cae3cbf9721921cb9f",
        settings: &[
            "MINUX_WITHOUT=Qt6Positioning",
            "MINUX_SKIP=src/daemon;autotests;examples",
        ],
    },
    Package {
        name: "qrencode",
        path: "pool/universe/q/qrencode/qrencode_4.1.1.orig.tar.bz2",
        sha256: "e455d9732f8041cf5b9c388e345a641fd15707860f928e94507b1961256a6923",
        settings: &[
            "CMAKE_POLICY_VERSION_MINIMUM=3.5",
            "WITHOUT_PNG=ON",
            "WITH_TOOLS=OFF",
        ],
    },
    Package {
        name: "kf6-prison",
        path: "pool/universe/k/kf6-prison/kf6-prison_6.30.0.orig.tar.xz",
        sha256: "2cdb0a2689ab45b907c76c9a01c1dc14855b8e5329ad0a9cf65c1ad64e5fed1b",
        settings: &["WITH_DMTX=OFF", "WITH_MULTIMEDIA=OFF", "WITH_ZXING=OFF"],
    },
    Package {
        name: "kglobalacceld",
        path: "pool/universe/k/kglobalacceld/kglobalacceld_6.7.5.orig.tar.xz",
        sha256: "83e9a4e226e695fe1544cfa19a9659c5f1000be46c669fe3a9e299029c6c2abf",
        settings: &[],
    },
    Package {
        name: "milou",
        path: "pool/universe/m/milou/milou_6.7.5.orig.tar.xz",
        sha256: "b43c7cb765109a91ad9ef7d5856c4584b380349837baf63ccca4b45a67925ab5",
        settings: &[],
    },
    Package {
        name: "plasma-workspace",
        path: "pool/universe/p/plasma-workspace/plasma-workspace_6.7.5.orig.tar.xz",
        sha256: "94ab21e2243b7876f65c315f1e545081c6437f5bd0a041ca4fb6c2533ae874c9",
        settings: &[
            "WITH_X11_SESSION=OFF",
            "BUILD_CAMERAINDICATOR=OFF",
            "GLIBC_LOCALE=OFF",
            "MINUX_WITHOUT=\
             QCoro6;\
             KF6NetworkManagerQt;\
             KF6KDED;\
             KF6TextEditor;\
             KF6Wallet;\
             KF6Baloo;\
             KF6UserFeedback;\
             UDev;\
             PolkitQt6-1;\
             Qt6Location;\
             Qt6Positioning;\
             Qt6WaylandCompositor;\
             Qt6QuickTest;\
             Qt6Test;\
             Canberra",
            "MINUX_SKIP=\
             components/keyboardlayout;\
             appmenu;\
             oom_notifier;\
             login-sessions;\
             freespacenotifier;\
             krunner;\
             ksplash;\
             startkde;\
             kcms/autostart;\
             kcms/colors/editor;\
             kcms/cursortheme;\
             kcms/feedback;\
             kcms/kfontinst;\
             kcms/lookandfeel/kded;\
             kcms/lookandfeel/tool;\
             kcms/nightlight;\
             kcms/nighttime;\
             kcms/region_language;\
             kcms/soundtheme;\
             kcms/users;\
             runners/baloo;\
             runners/bookmarks;\
             runners/recentdocuments;\
             runners/shell;\
             runners/webshortcuts;\
             kioworkers;\
             ktimezoned;\
             geotimezoned;\
             donationmessage;\
             interactiveconsole;\
             solidautoeject;\
             xembed-sni-proxy;\
             gmenu-dbusmenu-proxy;\
             soliduiserver;\
             appiumtests;\
             devicenotifications;\
             ksecretprompter;\
             plasma-windowed;\
             applets/appmenu;\
             applets/manage-inputmethod",
        ],
    },
    Package {
        name: "qt6-5compat",
        path: "pool/universe/q/qt6-5compat/qt6-5compat_6.11.2.orig.tar.xz",
        sha256: "68c320fe3391096a9f2d870170edf1b67dac8af1d0e51c0c9e5343807f114287",
        settings: &[],
    },
    Package {
        name: "kirigami-addons",
        path: "pool/universe/k/kirigami-addons/kirigami-addons_1.16.2.orig.tar.xz",
        sha256: "71e5c4dcadfb73547450bae0f8bfe3688832045aa7a84e5b9027fe9d810a9673",
        settings: &[],
    },
    Package {
        name: "plasma-desktop",
        path: "pool/universe/p/plasma-desktop/plasma-desktop_6.7.5.orig.tar.xz",
        sha256: "079fcf6b87d7bf65e3f2a4670d605fac9469344c279a285a98ad549332d7b53e",
        settings: &[
            "BUILD_DOC=OFF",
            "BUILD_KCM_TABLET=OFF",
            "BUILD_KCM_TOUCHPAD_X11=OFF",
            "BUILD_KCM_MOUSE_X11=OFF",
            "MINUX_WITHOUT=\
             KRunnerAppDBusInterface;\
             KSMServerDBusInterface;\
             KSysGuard;\
             KF6KDED;\
             KF6Baloo;\
             KF6NotifyConfig;\
             Canberra",
            "MINUX_SKIP=\
             runners;\
             kcms/access;\
             kcms/activities;\
             kcms/baloo;\
             kcms/dateandtime;\
             kcms/desktoppaths;\
             kcms/gamecontroller;\
             kcms/kded;\
             kcms/ksmserver;\
             kcms/ksplash;\
             kcms/qtquicksettings;\
             kcms/recentFiles;\
             kcms/runners;\
             kcms/solid_actions;\
             kcms/spellchecking;\
             kcms/tablet;\
             kcms/touchpad;\
             kcms/touchscreen;\
             knetattach;\
             attica-kde;\
             solid-device-automounter;\
             emojier/app;\
             kaccess;\
             appiumtests;\
             applets/kimpanel;\
             applets/keyboardlayout",
        ],
    },
    Package {
        name: "kdeplasma-addons",
        path: "pool/universe/k/kdeplasma-addons/kdeplasma-addons_6.7.5.orig.tar.xz",
        sha256: "1bc1c861487733f4944695d509c81f19b90a4d80c5825cc6df633b0313e3e8cc",
        settings: &[
            "MINUX_WITHOUT=Corrosion",
            // Those that want the internet, programs that aren't here, the keyboard's lights or
            // the colors on the screen. Plasma has none of these.
            "MINUX_SKIP=\
             appiumtests;\
             dict;\
             kdeds;\
             kwin/windowswitchers;\
             profiles;\
             templates;\
             applets/colorpicker;\
             applets/comic;\
             applets/dict;\
             applets/diskquota;\
             applets/katesessions;\
             applets/konsoleprofiles;\
             applets/weather;\
             applets/webbrowser;\
             runners/dictionary;\
             runners/katesessions;\
             runners/konsoleprofiles;\
             runners/spellchecker;\
             wallpapers/potd",
        ],
    },
    // The volume in the panel. What it takes for PulseAudio is `without/pulse.cpp`.
    Package {
        name: "pulseaudio-qt",
        path: "pool/universe/p/pulseaudio-qt/pulseaudio-qt_1.9.0.orig.tar.xz",
        sha256: "c2aace3ac1a9c8c9b9c57ba0ffc99a3d310737cc004db0491802e03536e27c69",
        settings: &[],
    },
    Package {
        name: "plasma-pa",
        path: "pool/universe/p/plasma-pa/plasma-pa_6.7.5.orig.tar.xz",
        sha256: "4fe28579693858cdaf34d5b7e25b441d3e653058ff18579c8596eb8a57221a25",
        settings: &[
            "BUILD_DOC=OFF",
            "MINUX_WITHOUT=Canberra",
            "MINUX_SKIP=\
             appiumtests;\
             src/kcm;\
             src/kded",
        ],
    },
    // From the same sources as the rest, but after what it has inside.
    Package {
        name: "krunner",
        path: "pool/universe/p/plasma-workspace/plasma-workspace_6.7.5.orig.tar.xz",
        sha256: "94ab21e2243b7876f65c315f1e545081c6437f5bd0a041ca4fb6c2533ae874c9",
        settings: &[
            "MINUX_PROGRAMS=krunner",
            "MINUX_QML=ON",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/wayland-shell-integration/liblayer-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kirigami/*;\
             plugins/kf6/krunner/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/kf6/packagestructure/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             qml/QtCore/*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/org/kde/breeze/*;\
             qml/org/kde/config/*;\
             qml/org/kde/desktop/*;\
             qml/org/kde/kcmutils/*;\
             qml/org/kde/kirigami/*;\
             qml/org/kde/ksvg/*;\
             qml/org/kde/milou/*;\
             qml/org/kde/plasma/components/*;\
             qml/org/kde/plasma/core/*;\
             qml/org/kde/plasma/extras/*;\
             qml/org/kde/qqc2desktopstyle/*;\
             qml/org/kde/sonnet/*",
        ],
    },
    Package {
        name: "ksplash",
        path: "pool/universe/p/plasma-workspace/plasma-workspace_6.7.5.orig.tar.xz",
        sha256: "94ab21e2243b7876f65c315f1e545081c6437f5bd0a041ca4fb6c2533ae874c9",
        settings: &[
            "MINUX_PROGRAMS=ksplashqml",
            "MINUX_QML=ON",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/liblayer-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/kf6/kirigami/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/kf6/packagestructure/*;\
             plugins/platformthemes/libKDE*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/org/kde/kirigami/*",
        ],
    },
    Package {
        name: "plasma-emojier",
        path: "pool/universe/p/plasma-desktop/plasma-desktop_6.7.5.orig.tar.xz",
        sha256: "079fcf6b87d7bf65e3f2a4670d605fac9469344c279a285a98ad549332d7b53e",
        settings: &[
            "MINUX_PROGRAMS=plasma-emojier",
            "MINUX_QML=ON",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kirigami/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             qml/QtCore/*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/org/kde/breeze/*;\
             qml/org/kde/config/*;\
             qml/org/kde/desktop/*;\
             qml/org/kde/kirigami/*;\
             qml/org/kde/plasma/emoji/*;\
             qml/org/kde/qqc2desktopstyle/*;\
             qml/org/kde/sonnet/*",
        ],
    },
    Package {
        name: "kmenuedit",
        path: "pool/universe/k/kmenuedit/kmenuedit_6.7.5.orig.tar.xz",
        sha256: "2d9801b7f89988046472c2b32385d848a0a98095fb178d58d6e3b5090ced9b8b",
        settings: &[
            "BUILD_DOC=OFF",
            "MINUX_PROGRAMS=kmenuedit",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*",
        ],
    },
    // The window for what people download, such as wallpapers, as a program of its own. Its
    // library is above.
    Package {
        name: "knewstuff-dialog",
        path: "pool/universe/k/kf6-knewstuff/kf6-knewstuff_6.30.0.orig.tar.xz",
        sha256: "85408768b5c3f4b0b51ee6a14ae73fea263f451404e266e286c55e0c17e44037",
        settings: &[
            "MINUX_PROGRAMS=knewstuff-dialog6",
            "MINUX_QML=ON",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kirigami/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             plugins/tls/*;\
             qml/QtCore/*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/org/kde/breeze/*;\
             qml/org/kde/coreaddons/*;\
             qml/org/kde/desktop/*;\
             qml/org/kde/kcmutils/*;\
             qml/org/kde/kirigami/*;\
             qml/org/kde/newstuff/*;\
             qml/org/kde/qqc2desktopstyle/*;\
             qml/org/kde/sonnet/*",
        ],
    },
    // Only its windows for files and for questions.
    Package {
        name: "xdg-desktop-portal-kde",
        path: "pool/universe/x/xdg-desktop-portal-kde/xdg-desktop-portal-kde_6.7.5.orig.tar.xz",
        sha256: "5ebedc3dcf508e85f2f7bbddffa2cca6805650ffe1dce350c4a1dfc5d2f07c50",
        settings: &[
            "MINUX_PROGRAMS=xdg-desktop-portal-kde",
            "MINUX_QML=ON",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kirigami/platform/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/QtCore/*;\
             qml/org/kde/desktop/*;\
             qml/org/kde/kirigami/*;\
             qml/org/kde/qqc2desktopstyle/*;\
             qml/org/kde/sonnet/*",
        ],
    },
    Package {
        name: "sddm",
        path: "pool/universe/s/sddm/sddm_0.21.0+git20251101.dfa5315.orig.tar.xz",
        sha256: "1372c95d9c0a918afd26e0173554e5e879931d024aa15c20a44163114ece83d2",
        settings: &[
            "NO_SYSTEMD=ON",
            "UID_MIN=1000",
            "UID_MAX=65000",
            "MINUX_PROGRAMS=sddm-greeter",
            "MINUX_QML=ON",
            "MINUX_NOT_LINKED=org/kde/plasma/private/volume",
            // What its themes use, but nothing that starts programs or opens files.
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kirigami/*;\
             plugins/kf6/kwindowsystem/*;\
             plugins/kf6/packagestructure/*;\
             plugins/platformthemes/libKDE*;\
             qml/Qt5Compat/*;\
             qml/QtQml/*;\
             qml/QtQuick/*;\
             qml/QtCore/*;\
             qml/org/kde/breeze/*;\
             qml/org/kde/config/*;\
             qml/org/kde/coreaddons/*;\
             qml/org/kde/kirigami/*;\
             qml/org/kde/ksvg/*;\
             qml/org/kde/plasma/*",
        ],
    },
    Package {
        name: "kwin",
        path: "pool/universe/k/kwin/kwin_6.7.5.orig.tar.xz",
        sha256: "6baa910b732d93c48c90f9c1cc685cc93d0b8de0cdf138c24192c045bc3a48e2",
        settings: &[
            "KWIN_BUILD_X11=OFF",
            "KWIN_BUILD_SCREENLOCKER=OFF",
            "KWIN_BUILD_NOTIFICATIONS=OFF",
            "KWIN_BUILD_RUNNERS=OFF",
            "KWIN_BUILD_TABBOX=OFF",
            "KWIN_BUILD_ACTIVITIES=OFF",
            "MINUX_WITHOUT=\
             KWin;\
             Qt6UiTools;\
             EGL;\
             epoxy;\
             Vulkan;\
             Canberra;\
             Libinput;\
             UDev;\
             Libdrm;\
             gbm;\
             lcms2;\
             hwdata",
            // What it uses on Linux. Its way to the screen here is in the patch.
            "MINUX_SKIP=\
             src/backends/drm;\
             src/backends/libinput;\
             src/backends/virtual;\
             src/backends/wayland;\
             src/helpers;\
             src/kcms/effects;\
             src/kcms/scripts;\
             src/kcms/virtualkeyboard;\
             src/kcms/xwayland;\
             src/plugins/buttonrebinds;\
             src/plugins/systembell;\
             kconf_update",
            "MINUX_PROGRAMS=kwin_wayland",
            "MINUX_QML=ON",
            "MINUX_NOT_LINKED=org/kde/plasma/private/volume",
            "MINUX_PLUGINS=\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/packagestructure/*;\
             plugins/org.kde.kdecoration3/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             qml/*",
        ],
    },
    // Only the page for the screen. KWin itself does what the rest is for.
    Package {
        name: "kscreen",
        path: "pool/universe/k/kscreen/kscreen_6.7.5.orig.tar.xz",
        sha256: "a1742210a0cf4ea76959f708c55180b2573648e9cd35cb4e38f349fe5694c9df",
        settings: &["MINUX_SKIP=kded;osd;plasmoid;tests;console;hdrcalibrator"],
    },
    // Its pages come from Plasma, KWin and KScreen, so this is last.
    Package {
        name: "systemsettings",
        path: "pool/universe/s/systemsettings/systemsettings_6.7.5.orig.tar.xz",
        sha256: "317a21165709d61796fba19f5454397577ffd8aa96655b29dd286a1df252cddb",
        settings: &[
            "MINUX_SKIP=\
             runner;\
             appiumtests",
            "MINUX_PROGRAMS=systemsettings",
            "MINUX_QML=ON",
            // The first has a `KeySequenceHelper` that isn't the one behind the buttons for
            // shortcuts. The other is the page for swipes on a touchscreen.
            "MINUX_NOT_LINKED=\
             kirigamiaddons/statefulapp|\
             libkcm_kwintouchscreen|\
             org/kde/plasma/private/volume",
            "MINUX_PLUGINS=\
             plugins/platforms/libqwayland;\
             plugins/wayland-shell-integration/libxdg-shell;\
             plugins/platforminputcontexts/libcompose*;\
             plugins/imageformats/*;\
             plugins/iconengines/*;\
             plugins/kiconthemes6/*;\
             plugins/kf6/kio/libkio_file;\
             plugins/kf6/kio/libkio_trash;\
             plugins/kf6/kwindowsystem/*;\
             plugins/kf6/kirigami/platform/*;\
             plugins/kf6/packagestructure/*;\
             plugins/org.kde.kdecoration3/*;\
             plugins/plasma/kcms/*;\
             plugins/sqldrivers/*;\
             plugins/styles/*;\
             plugins/platformthemes/libKDE*;\
             qml/*",
        ],
    },
];

/// Libraries that only one of the packages uses, which builds them itself: KWin, see
/// `user/kde/glue/without/KWin.cmake`.
pub const SOURCES: &[Package] = &[
    Package {
        name: "lcms2",
        path: "pool/main/l/lcms2/lcms2_2.19.1.orig.tar.gz",
        sha256: "bfc54f7bab59fbc921012014a8032e4cba4abd46db47d46b76416a8c0b2815c8",
        settings: &[],
    },
    Package {
        name: "libepoxy",
        path: "pool/main/libe/libepoxy/libepoxy_1.5.10.orig.tar.gz",
        sha256: "a7ced37f4102b745ac86d6a70a9da399cc139ff168ba6b8002b4d8d43c900c15",
        settings: &[],
    },
    // Only headers, and those for C++ aren't in Mesa's sources.
    Package {
        name: "vulkan-headers",
        path: "https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v1.4.335.tar.gz",
        sha256: "8ee39bee575bdccc1ecacd0bdb26f181841de35d7409a3eca468c6b622daa2f1",
        settings: &[],
    },
];

/// For the second build of `plasma-workspace`, when everything that Plasma loads is there.
pub const SHELL: &[&str] = &[
    "MINUX_PROGRAMS=plasmashell;ksmserver-logout-greeter",
    "MINUX_QML=ON",
    // Its shortcuts would replace those that the panel's settings use.
    "MINUX_NOT_LINKED=kirigamiaddons/statefulapp",
    "MINUX_PLUGINS=\
     plugins/platforms/libqwayland;\
     plugins/wayland-shell-integration/libxdg-shell;\
     plugins/wayland-shell-integration/liblayer-shell;\
     plugins/platforminputcontexts/libcompose*;\
     plugins/imageformats/*;\
     plugins/iconengines/*;\
     plugins/kiconthemes6/*;\
     plugins/kf6/kio/libkio_file;\
     plugins/kf6/kio/libkio_trash;\
     plugins/kf6/krunner/*;\
     plugins/kf6/kwindowsystem/*;\
     plugins/kf6/kirigami/platform/*;\
     plugins/kf6/packagestructure/*;\
     plugins/plasma/*;\
     plugins/plasma5support/*;\
     plugins/plasmacalendarplugins/*;\
     plugins/sqldrivers/*;\
     plugins/styles/*;\
     plugins/platformthemes/libKDE*;\
     qml/*",
];
