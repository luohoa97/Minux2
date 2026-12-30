//! Builds Qt for Minux, and programs that use it. That takes a while the first time, so it
//! only happens for what needs it.
//!
//! Qt runs programs of its own while it's being built. Those are for this computer, so they
//! need its own C++ compiler. Everything for Minux comes from the same Clang as the rest.

use crate::{Result, check, download, fish::output, libraries, root, sysroot};
use build_c::{
    clang::{LLVM_VERSION, tool},
    headers::only_adds,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const VERSION: &str = "6.11.2";
const SHA256: &str = "06cd7aa6b3ab19cb5a1664a2891ef0df960f78c97fa31b80b1d6d7ee70688414";

/// From Python's package index, which has builds that run on every Linux.
const CMAKE: &str = "https://files.pythonhosted.org/packages/fe/82/22f487c08968f1d3251f1afbe2dc2261f1bf3f92d99297f664868526a16c/cmake-4.5.2-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl";
const CMAKE_SHA256: &str = "5e0d6b0a0e2a1feef1d9e6d5b902cc50778adffd5f1b0117981a50da08cb01cb";
const NINJA: &str = "https://files.pythonhosted.org/packages/6e/53/ebfed7b689c338dd8ebeec9c0730c8d56821292f14e2536e5f3ef1a05744/ninja-1.13.2-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl";
const NINJA_SHA256: &str = "65a24341b5ac09fcadcc37082660be40a94174e51a937fabf6e2cae26225fa2c";

/// For both builds of Qt.
const SETTINGS: &[&str] = &[
    "-DCMAKE_BUILD_TYPE=Release",
    "-DBUILD_SHARED_LIBS=OFF",
    "-DQT_BUILD_EXAMPLES=OFF",
    "-DQT_BUILD_TESTS=OFF",
    "-DQT_GENERATE_SBOM=OFF",
    "-DFEATURE_dbus=ON",
    "-DFEATURE_glib=OFF",
    "-DFEATURE_icu=OFF",
];

/// Only for the programs that run on this computer.
const HOST_SETTINGS: &[&str] = &[
    "-DFEATURE_sql=OFF",
    "-DFEATURE_testlib=OFF",
    "-DINPUT_opengl=no",
    "-DFEATURE_network=OFF",
    "-DFEATURE_printsupport=OFF",
    // The program that compiles shaders for QML needs this. It opens no windows.
    "-DFEATURE_gui=ON",
    "-DFEATURE_widgets=OFF",
    "-DFEATURE_xcb=OFF",
    "-DFEATURE_vulkan=OFF",
    "-DFEATURE_eglfs=OFF",
    "-DFEATURE_linuxfb=OFF",
    "-DFEATURE_vnc=OFF",
    "-DFEATURE_evdev=OFF",
    "-DFEATURE_libinput=OFF",
    "-DFEATURE_fontconfig=OFF",
    "-DFEATURE_xkbcommon=OFF",
    "-DFEATURE_system_freetype=OFF",
    "-DFEATURE_system_harfbuzz=OFF",
    "-DFEATURE_system_png=OFF",
    "-DFEATURE_jpeg=OFF",
    "-DFEATURE_gif=OFF",
    "-DFEATURE_wayland=ON",
    "-DFEATURE_qtwaylandscanner=ON",
    // Only for a tool that writes code. It never talks to a bus.
    "-DINPUT_dbus=runtime",
    // What this computer has shouldn't matter.
    "-DFEATURE_system_pcre2=OFF",
    "-DFEATURE_system_zlib=OFF",
    "-DFEATURE_zstd=OFF",
];

/// Only for Minux.
const MINUX_SETTINGS: &[&str] = &[
    // Minux can't load a library later.
    "-DINPUT_dbus=linked",
    "-DQT_QMAKE_TARGET_MKSPEC=minux-clang",
    "-DQT_QPA_DEFAULT_PLATFORM=wayland",
    // Otherwise it only looks for the keyboard library on systems that it knows.
    "-DQT_FIND_ALL_PACKAGES_ALWAYS=ON",
    "-DFEATURE_pkg_config=ON",
    "-DFEATURE_wayland=ON",
    "-DFEATURE_waylandscanner=ON",
    "-DFEATURE_wayland_server=OFF",
    "-DFEATURE_xkbcommon=ON",
    "-DFEATURE_fontconfig=ON",
    // Only for programs that don't build without. No program that uses it may reach the
    // internet so far, and there are no printers.
    "-DFEATURE_network=ON",
    "-DFEATURE_printsupport=ON",
    "-DFEATURE_cups=OFF",
    "-DFEATURE_system_freetype=ON",
    "-DFEATURE_system_harfbuzz=ON",
    "-DFEATURE_system_jpeg=ON",
    "-DFEATURE_system_png=ON",
    "-DFEATURE_system_zlib=ON",
    // Some packages of KDE don't build without them, and Plasma keeps lists in SQLite.
    "-DFEATURE_testlib=ON",
    "-DFEATURE_sql=ON",
    "-DFEATURE_sql_sqlite=ON",
    // KDE and QML want OpenGL to be there. `nogl` is, but finds no graphics card, so
    // everything still gets drawn in memory.
    "-DINPUT_opengl=es2",
    "-DFEATURE_egl=ON",
    "-DFEATURE_wayland_egl=OFF",
    // Only the classes, for KDE's libraries. Nothing is behind them.
    "-DFEATURE_ssl=ON",
    "-DFEATURE_openssl=OFF",
    "-DFEATURE_libproxy=OFF",
    // Programs here share no memory or locks by name.
    "-DFEATURE_sharedmemory=OFF",
    "-DFEATURE_systemsemaphore=OFF",
    // Other ways to a screen and a keyboard.
    "-DFEATURE_eglfs=OFF",
    "-DFEATURE_evdev=OFF",
    "-DFEATURE_libinput=OFF",
    "-DFEATURE_linuxfb=OFF",
    "-DFEATURE_vnc=OFF",
    "-DFEATURE_vulkan=OFF",
    "-DFEATURE_xcb=OFF",
    // The same as for all of our C code.
    "-DFEATURE_glibc_fortify_source=OFF",
    "-DFEATURE_intelcet=OFF",
    "-DFEATURE_reduce_relocations=OFF",
    "-DFEATURE_relro_now_linker=OFF",
    "-DFEATURE_stack_protector=OFF",
    "-DFEATURE_trivial_auto_var_init_pattern=OFF",
];

/// Everything that programs with Qt are built with.
pub struct Tools {
    pub cmake: PathBuf,
    pub ninja: PathBuf,
    /// Some systems only have it as `pkgconf`.
    pub pkg_config: PathBuf,
    /// Has `wayland-scanner`.
    pub programs: PathBuf,
    /// A sysroot in which only what changed gets a new time, so that Ninja builds only
    /// what needs it.
    pub sysroot: PathBuf,
    /// Qt for Minux.
    pub qt: PathBuf,
    /// Qt's tools for this computer.
    pub host: PathBuf,
    /// A directory with more descriptions of packages for `pkg-config`.
    pub packages: Option<PathBuf>,
}

/// Builds the program of the test, and returns where it is.
pub fn test_program() -> Result<PathBuf> {
    let tools = tools()?;
    // Beside the Qt that it was built with.
    let build = tools.qt.with_file_name("test");
    let source = root().join("user/qt/test");
    tools.configure_program(&source, &build, &[])?;
    let program = build.join("qt-test");
    tools.forget_old(&program)?;
    tools.build(&build, &[])?;
    let stripped = build.join("qt-test-stripped");
    strip(&program, &stripped)?;
    Ok(stripped)
}

/// Copies a program without what only a debugger needs.
pub fn strip(program: &Path, stripped: &Path) -> Result<()> {
    check(
        Command::new(sysroot::rust_tool("rust-objcopy")?)
            .arg("--strip-all")
            .arg(program)
            .arg(stripped),
    )
}

/// Whether Qt was built here before, so that it doesn't take long.
pub fn is_built() -> bool {
    directory().join("built").exists()
}

fn directory() -> PathBuf {
    root().join("target/qt")
}

/// Looks for a program of this computer.
fn find_program(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let mut places = std::env::split_paths(&paths).map(|directory| directory.join(name));
    places.find(|path| path.is_file())
}

/// Where our own programs for builds are.
pub fn programs() -> PathBuf {
    directory().join("programs")
}

/// Gets what large programs are built with, without Qt itself.
pub fn prepare() -> Result<Tools> {
    let compilers = ["c++", "g++", "clang++"];
    if !compilers.iter().any(|name| find_program(name).is_some()) {
        return Err("this needs a C++ compiler on this computer, such as g++".into());
    }
    let pkg_config = find_program("pkg-config").or_else(|| find_program("pkgconf"));
    let pkg_config = pkg_config.ok_or("this needs pkgconf or pkg-config on this computer")?;
    let target = root().join("target");
    let cmake = download(&target.join("cmake-4.5.2"), CMAKE, CMAKE_SHA256)?;
    let ninja = ninja()?;
    let sysroot = sysroot()?;
    let tools = Tools {
        cmake: cmake.join("cmake/data/bin/cmake"),
        ninja,
        pkg_config,
        programs: programs(),
        sysroot,
        qt: PathBuf::new(),
        host: PathBuf::new(),
        packages: None,
    };
    build_scanner(&tools.programs)?;
    Ok(tools)
}

/// Where Ninja is, which gets downloaded once.
pub fn ninja() -> Result<PathBuf> {
    let place = root().join("target/ninja-1.13.2");
    let ninja = download(&place, NINJA, NINJA_SHA256)?;
    Ok(ninja.join("ninja-1.13.2.data/scripts/ninja"))
}

/// Everything of Minux that programs with Qt or GTK are built with. Only what changed gets
/// a new time.
pub fn sysroot() -> Result<PathBuf> {
    let sysroot = directory().join("sysroot");
    let new = sysroot::make()?;
    libraries::add(&new)?;
    update_sysroot(&new, &sysroot)?;
    Ok(sysroot)
}

/// Gets or builds what is missing.
pub fn tools() -> Result<Tools> {
    let mut tools = prepare()?;
    let source = source(&root().join("target"))?;
    // Settings of an older build could stay in CMake's cache, so another build gets
    // another directory.
    let mut hash = Sha256::new();
    for setting in [SETTINGS, HOST_SETTINGS, MINUX_SETTINGS].concat() {
        hash.update(setting);
    }
    hash.update(source.to_string_lossy().as_bytes());
    hash.update(LLVM_VERSION);
    hash.update(tool("clang").to_string_lossy().as_bytes());
    let hash = format!("{:x}", hash.finalize());
    let place = directory().join(&hash[..8]);
    tools.qt = place.join("minux");
    tools.host = place.join("host");

    // Our changes are in these too.
    let patch = fs::read(root().join("user/qt/minux.patch"))?;
    let built = tools.host.join("built");
    if !fs::read(&built).is_ok_and(|old| old == patch) {
        println!("Building Qt's own tools, which takes a few minutes the first time");
        if !built.exists() {
            let mut command = tools.cmake(&source, &tools.host);
            command.args(SETTINGS).args(HOST_SETTINGS);
            quietly(&mut command, &tools.host.join("configure.log"))?;
        }
        tools.build(&tools.host, &["host_tools", "src/gui/all", "src/xml/all"])?;
        fs::write(built, patch)?;
    }
    if !tools.qt.join("configured").exists() {
        println!("Building Qt for Minux, which takes some more");
        tools.configure(&source, &tools.qt, &[SETTINGS, MINUX_SETTINGS].concat())?;
        fs::write(tools.qt.join("configured"), "")?;
    }
    tools.build(&tools.qt, &[])?;
    fs::write(directory().join("built"), "")?;
    Ok(tools)
}

impl Tools {
    fn cmake(&self, source: &Path, build: &Path) -> Command {
        let mut command = Command::new(&self.cmake);
        command
            .args(["-G", "Ninja", "-Wno-dev", "-S"])
            .arg(source)
            .arg("-B")
            .arg(build)
            .arg(format!("-DCMAKE_MAKE_PROGRAM={}", self.ninja.display()));
        self.with_programs(&mut command);
        command
    }

    /// Prepares a build of a program for Minux, which finds Qt with this toolchain file.
    pub fn configure_program(
        &self,
        source: &Path,
        build: &Path,
        settings: &[String],
    ) -> Result<()> {
        let mut command = self.cmake(source, build);
        command
            .args(self.without_graphics_card())
            .args(settings)
            .arg("-DCMAKE_BUILD_TYPE=Release")
            .arg(format!(
                "-DCMAKE_TOOLCHAIN_FILE={}/lib/cmake/Qt6/qt.toolchain.cmake",
                self.qt.display()
            ));
        quietly(&mut command, &build.join("configure.log"))
    }

    /// Prepares a build of programs for this computer, with its Qt.
    pub fn configure_host(&self, source: &Path, build: &Path, settings: &[&str]) -> Result<()> {
        let mut command = self.cmake(source, build);
        command
            .arg(format!("-DCMAKE_PREFIX_PATH={}", self.host.display()))
            .args(settings.iter().map(|setting| format!("-D{setting}")))
            // The packages of the sysroot are for Minux.
            .env("PKG_CONFIG_LIBDIR", self.host.join("no-packages"));
        quietly(&mut command, &build.join("configure.log"))
    }

    /// Prepares the build of Qt for Minux.
    fn configure(&self, source: &Path, build: &Path, settings: &[&str]) -> Result<()> {
        let mut command = self.cmake(source, build);
        command
            .arg(format!(
                "-DCMAKE_TOOLCHAIN_FILE={}/share/cmake/minux.cmake",
                self.sysroot.display()
            ))
            .arg(format!("-DQT_HOST_PATH={}", self.host.display()))
            .arg(format!(
                "-DQT_HOST_PATH_CMAKE_DIR={}/lib/cmake",
                self.host.display()
            ))
            .args(self.without_graphics_card())
            .args(settings);
        quietly(&mut command, &build.join("configure.log"))
    }

    /// Where CMake finds `nogl` instead of Mesa.
    fn without_graphics_card(&self) -> impl Iterator<Item = String> {
        let library = self.sysroot.join("lib/libnogl.a");
        let names = [
            "GLESv2",
            "EGL",
            "OPENGL_egl",
            "OPENGL_gles2",
            "OPENGL_gles3",
        ];
        let set = move |name| format!("-D{name}_LIBRARY={}", library.display());
        names.into_iter().map(set)
    }

    /// Links a program again if one of Minux's own libraries changed since. Ninja doesn't
    /// know that they're in there.
    pub fn forget_old(&self, program: &Path) -> Result<()> {
        let changed = |path: &Path| fs::metadata(path)?.modified();
        if !program.exists() {
            return Ok(());
        }
        let linked = changed(program)?;
        for entry in fs::read_dir(self.sysroot.join("lib"))? {
            let entry = entry?;
            if entry.file_type()?.is_file() && linked < changed(&entry.path())? {
                fs::remove_file(program)?;
                break;
            }
        }
        Ok(())
    }

    pub fn build(&self, build: &Path, targets: &[&str]) -> Result<()> {
        let mut command = Command::new(&self.ninja);
        command.arg("-C").arg(build).args(targets);
        self.with_programs(&mut command);
        quietly(&mut command, &build.join("build.log"))
    }

    /// Builds a package, and puts what others need of it into `tree`.
    pub fn install(&self, build: &Path, tree: &Path) -> Result<()> {
        let mut command = Command::new(&self.ninja);
        command.arg("-C").arg(build).arg("install");
        self.with_programs(&mut command);
        command.env("DESTDIR", tree);
        quietly(&mut command, &build.join("build.log"))
    }

    /// Finds our programs first, and only libraries for Minux.
    fn with_programs(&self, command: &mut Command) {
        // The toolchain file only says `clang`, which has to be the same one as always.
        let clang = tool("clang");
        let mut path = vec![self.programs.clone()];
        path.extend(clang.parent().map(Path::to_path_buf));
        path.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        let mut packages = self.sysroot.join("lib/pkgconfig").into_os_string();
        if let Some(more) = &self.packages {
            packages.push(":");
            packages.push(more);
        }
        // Only a path with a `:` in it can't be in there, and then CMake finds no Clang.
        let path = std::env::join_paths(path).unwrap_or_default();
        command
            .env("PATH", path)
            // Qt's tools complain about others.
            .env("LC_ALL", "C.UTF-8")
            // Some put the version of the repository that they're in into the program, and
            // that would be ours.
            .env("GIT_CEILING_DIRECTORIES", root())
            .env("PKG_CONFIG", &self.pkg_config)
            .env("PKG_CONFIG_LIBDIR", packages)
            .env_remove("PKG_CONFIG_PATH")
            // The flags of whoever builds this are for something else.
            .env_remove("CFLAGS")
            .env_remove("CXXFLAGS")
            .env_remove("LDFLAGS");
    }
}

/// Runs something that says a lot. That goes to a file, unless something is wrong. While
/// Ninja runs, a terminal shows how far it is.
pub fn quietly(command: &mut Command, log: &Path) -> Result<()> {
    if let Some(directory) = log.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(log, "")?;
    // Both write at the end, so neither overwrites the other.
    let mut file = fs::OpenOptions::new().append(true).open(log)?;
    let program = command.get_program().to_string_lossy().into_owned();
    let mut running = command
        .stdout(Stdio::piped())
        .stderr(file.try_clone()?)
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let mut screen = std::io::stdout();
    let is_terminal = screen.is_terminal();
    let mut has_progress = false;
    if let Some(output) = running.stdout.take() {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while output.read_until(b'\n', &mut line)? > 0 {
            file.write_all(&line)?;
            if is_terminal && let Some((step, all)) = progress(&line) {
                write!(screen, "\r\x1b[K  {step} of {all}")?;
                screen.flush()?;
                has_progress = true;
            }
            line.clear();
        }
    }
    let status = running.wait()?;
    if has_progress {
        write!(screen, "\r\x1b[K")?;
        screen.flush()?;
    }
    if status.success() {
        return Ok(());
    }
    let text = fs::read(log)?;
    eprintln!("{}", what_failed(&String::from_utf8_lossy(&text)));
    Err(format!("the build failed, see {}", log.display()).into())
}

/// Reads the `[12/345]` that Ninja starts a line with.
fn progress(line: &[u8]) -> Option<(u32, u32)> {
    let line = std::str::from_utf8(line).ok()?;
    let (step, all) = line.strip_prefix('[')?.split_once(']')?.0.split_once('/')?;
    Some((step.parse().ok()?, all.parse().ok()?))
}

/// Leaves out what Ninja did before the first step that failed. Without such a step, all of
/// it may matter.
fn what_failed(text: &str) -> &str {
    let start = match text.starts_with("FAILED: ") {
        true => Some(0),
        false => text.find("\nFAILED: ").map(|before| before + 1),
    };
    start.and_then(|start| text.get(start..)).unwrap_or(text)
}

/// Builds `wayland-scanner` for this computer. It turns descriptions of protocols into C.
fn build_scanner(programs: &Path) -> Result<()> {
    let program = programs.join("wayland-scanner");
    if program.exists() {
        return Ok(());
    }
    fs::create_dir_all(programs)?;
    let wayland = root().join("user/libwayland");
    let expat = root().join("user/expat");
    let mut command = Command::new("cc");
    command
        .args(["-O2", "-D_GNU_SOURCE", "-Wno-deprecated-declarations", "-o"])
        .arg(&program);
    for include in ["source/src", "config/generated"] {
        command.arg("-I").arg(wayland.join(include));
    }
    for include in ["config", "source"] {
        command.arg("-I").arg(expat.join(include));
    }
    for file in ["scanner.c", "wayland-util.c"] {
        command.arg(wayland.join("source/src").join(file));
    }
    for file in ["random_getentropy", "xcs", "xmlparse", "xmlrole", "xmltok"] {
        command.arg(expat.join("source").join(file).with_extension("c"));
    }
    quietly(&mut command, &programs.join("wayland-scanner.log"))?;
    output(Command::new(&program).arg("--version")).map(|_| ())
}

/// Downloads the pinned release once, and changes what `minux.patch` says.
pub fn source(target: &Path) -> Result<PathBuf> {
    let patch = root().join("user/qt/minux.patch");
    let dir = target.join(format!("qtbase-{VERSION}"));
    let source = dir.join(format!("qtbase-{VERSION}"));
    if update_patch(&dir.join("applied.patch"), &patch, &source)? {
        return Ok(source);
    }
    println!("Downloading Qt {VERSION}, about 65 MB");
    download(
        &dir,
        &format!("https://github.com/qt/qtbase/archive/refs/tags/v{VERSION}.tar.gz"),
        SHA256,
    )?;
    apply(&patch, &source)?;
    fs::copy(patch, dir.join("applied.patch"))?;
    Ok(source)
}

/// Changes files that were changed by an older version of a patch, of which `applied` is a
/// copy, to what the one of today says. `patch` may be missing if there is none. Only what
/// is another file afterwards gets a new time, so that Ninja compiles only what needs it.
///
/// Returns false if the sources have to be unpacked again, and then removes them.
pub fn update_patch(applied: &Path, patch: &Path, directory: &Path) -> Result<bool> {
    let read = |path: &Path| match path.exists() {
        true => fs::read(path),
        false => Ok(Vec::new()),
    };
    if !applied.exists() || !directory.exists() {
        for old in [directory, applied.with_file_name("verified").as_path()] {
            if old.is_dir() {
                fs::remove_dir_all(old)?;
            } else if old.exists() {
                fs::remove_file(old)?;
            }
        }
        return Ok(false);
    }
    let (old, new) = (read(applied)?, read(patch)?);
    if old == new {
        return Ok(true);
    }
    let mut before = Vec::new();
    for name in changed_by(&old).union(&changed_by(&new)) {
        let path = directory.join(name);
        if path.exists() {
            let time = fs::metadata(&path)?.modified()?;
            before.push((fs::read(&path)?, time, path));
        }
    }
    // Without this one, the next time starts from the beginning if this stops halfway.
    let undo = applied.with_extension("undo");
    fs::rename(applied, &undo)?;
    if !old.is_empty() {
        run_patch(&undo, directory, &["--reverse"])?;
    }
    if !new.is_empty() {
        run_patch(patch, directory, &[])?;
    }
    for (contents, time, path) in before {
        if path.exists() && fs::read(&path)? == contents {
            let file = fs::File::options().write(true).open(path)?;
            file.set_modified(time)?;
        }
    }
    fs::remove_file(undo)?;
    fs::write(applied, new)?;
    Ok(true)
}

/// The files that a patch changes, makes or removes.
fn changed_by(patch: &[u8]) -> BTreeSet<String> {
    let text = String::from_utf8_lossy(patch);
    let name = |line: &str| {
        let name = line
            .strip_prefix("--- a/")
            .or_else(|| line.strip_prefix("+++ b/"))?;
        // Behind a tab, there can be a time.
        name.split('\t').next().map(str::to_owned)
    };
    text.lines().filter_map(name).collect()
}

/// Changes the files in a directory as the patch says.
pub fn apply(patch: &Path, directory: &Path) -> Result<()> {
    run_patch(patch, directory, &[])
}

fn run_patch(patch: &Path, directory: &Path, options: &[&str]) -> Result<()> {
    let mut command = Command::new("git");
    command
        .current_dir(directory)
        .args(["apply", "--whitespace=nowarn"])
        .args(options)
        .arg(patch);
    if let Some(above) = directory.parent() {
        // It would take the paths as those of our repository.
        command.env("GIT_CEILING_DIRECTORIES", above);
    }
    check(&mut command)
}

/// Makes a directory the same as another one, without touching files that already are.
pub fn update(from: &Path, to: &Path) -> Result<()> {
    update_files(from, to, false)
}

/// The same for a sysroot. A header in C that only got more in it keeps its old time, so
/// what was compiled with it stays.
pub fn update_sysroot(from: &Path, to: &Path) -> Result<()> {
    update_files(from, to, true)
}

fn update_files(from: &Path, to: &Path, headers_may_grow: bool) -> Result<()> {
    fs::create_dir_all(to)?;
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        names.insert(entry.file_name());
        if entry.file_type()?.is_dir() {
            update_files(&entry.path(), &target, headers_may_grow)?;
            continue;
        }
        let new = fs::read(entry.path())?;
        let old = fs::read(&target).ok();
        if old.as_ref() == Some(&new) {
            continue;
        }
        let only_grew = headers_may_grow && target.extension().is_some_and(|end| end == "h")
            // In C++, one more function can change which one gets called.
            && !target.iter().any(|part| part == "c++")
            && old.is_some_and(|old| {
                let [old, new] = [&old, &new].map(|text| String::from_utf8_lossy(text));
                only_adds(&old, &new)
            });
        let time = match only_grew {
            true => Some(fs::metadata(&target)?.modified()?),
            false => None,
        };
        fs::write(&target, new)?;
        if let Some(time) = time {
            fs::File::options()
                .write(true)
                .open(target)?
                .set_modified(time)?;
        }
    }
    for entry in fs::read_dir(to)? {
        let entry = entry?;
        if names.contains(&entry.file_name()) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_progress_of_ninja() {
        assert_eq!(progress(b"[12/345] Building CXX a.o\n"), Some((12, 345)));
        assert_eq!(progress(b"[ 12%] Built\n"), None);
        assert_eq!(progress(b"a.cpp:1: warning: [1/2]\n"), None);
    }

    #[test]
    fn shows_only_what_failed() {
        let text = "[1/3] a\na.cpp: warning: x\nFAILED: [code=1] b.o\nb.cpp: error: y\n";
        assert_eq!(what_failed(text), "FAILED: [code=1] b.o\nb.cpp: error: y\n");
        assert_eq!(what_failed("CMake Error"), "CMake Error");
    }

    #[test]
    fn headers_that_grew_keep_their_time() -> Result<()> {
        let place = std::env::temp_dir().join(format!("update-{}", std::process::id()));
        let (from, to) = (place.join("from"), place.join("to"));
        fs::create_dir_all(from.join("c++"))?;
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for (name, text, keeps) in [
            ("grew.h", "int a(void);\nint b(void);\n", true),
            ("other.h", "int a(int);\n", false),
            ("c++/grew.h", "int a(void);\nint b(void);\n", false),
        ] {
            fs::write(from.join(name), "int a(void);\n")?;
            update_sysroot(&from, &to)?;
            let file = fs::File::options().write(true).open(to.join(name))?;
            file.set_modified(old)?;
            fs::write(from.join(name), text)?;
            update_sysroot(&from, &to)?;
            assert_eq!(fs::read_to_string(to.join(name))?, text);
            let time = fs::metadata(to.join(name))?.modified()?;
            assert_eq!(time == old, keeps, "{name}");
        }
        fs::remove_dir_all(place)?;
        Ok(())
    }

    #[test]
    fn another_patch_changes_only_what_differs() -> Result<()> {
        let place = std::env::temp_dir().join(format!("patch-{}", std::process::id()));
        let source = place.join("source");
        fs::create_dir_all(&source)?;
        let change = |name: &str, to: &str| {
            format!(
                "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n\
                 @@ -1 +1 @@\n-old\n+{to}\n"
            )
        };
        let new_file = "diff --git a/d b/d\nnew file mode 100644\n--- /dev/null\n+++ b/d\n\
             @@ -0,0 +1 @@\n+d\n";
        for name in ["a", "b", "c"] {
            fs::write(source.join(name), "old\n")?;
        }
        let (patch, applied) = (place.join("patch"), place.join("applied.patch"));
        fs::write(&patch, change("a", "1") + &change("b", "1") + new_file)?;
        apply(&patch, &source)?;
        fs::copy(&patch, &applied)?;
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for name in ["a", "b", "c"] {
            let file = fs::File::options().write(true).open(source.join(name))?;
            file.set_modified(old)?;
        }
        fs::write(&patch, change("a", "1") + &change("b", "2"))?;
        assert!(update_patch(&applied, &patch, &source)?);
        let is_old = |name: &str| {
            Ok::<_, std::io::Error>(fs::metadata(source.join(name))?.modified()? == old)
        };
        assert!(is_old("a")? && !is_old("b")? && is_old("c")?);
        assert_eq!(fs::read_to_string(source.join("b"))?, "2\n");
        assert!(!source.join("d").exists());
        // No patch any more.
        fs::remove_file(&patch)?;
        assert!(update_patch(&applied, &patch, &source)?);
        assert_eq!(fs::read_to_string(source.join("a"))?, "old\n");
        // It stopped halfway.
        fs::remove_file(&applied)?;
        assert!(!update_patch(&applied, &patch, &source)?);
        assert!(!source.exists());
        fs::remove_dir_all(place)?;
        Ok(())
    }

    #[test]
    fn keeps_both_outputs_in_the_log() -> Result<()> {
        let log = std::env::temp_dir().join(format!("quietly-{}.log", std::process::id()));
        let run = |script: &str| quietly(Command::new("sh").args(["-c", script]), &log);
        run("echo '[1/1] one'; echo two >&2")?;
        let text = fs::read_to_string(&log)?;
        assert!(text.contains("[1/1] one\n") && text.contains("two\n"));
        assert!(run("echo wrong; exit 1").is_err());
        assert_eq!(fs::read_to_string(&log)?, "wrong\n");
        fs::remove_file(log)?;
        Ok(())
    }
}
