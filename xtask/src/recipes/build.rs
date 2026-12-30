//! Builds one recipe, if something changed that matters for it.
//!
//! Everything of a recipe is in `target/recipes/NAME`: `work` is its source and what the
//! compiler makes, `system` what it can see of Minux and of the recipes that it depends on,
//! `root` what it installs, and `key` what all of that was made from.

use super::{
    key::{Key, Work, hash},
    recipe::{Recipe, With},
};
use crate::Result;
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

const TARGET: &str = "x86_64-unknown-minux";

pub struct Builder {
    /// Has a directory for each recipe.
    place: PathBuf,
    sysroot: PathBuf,
    toolchain: PathBuf,
    llvm: PathBuf,
    /// The code of Minux that ends up in programs, and how it's laid out: paths in the sysroot.
    libraries: Vec<String>,
    /// What all of those contain.
    library: String,
    /// Everything else that programs in C and C++ are made with.
    headers: String,
    /// The same for Rust.
    rust: String,
}

impl Builder {
    pub fn new(place: PathBuf, sysroot: &Path, toolchain: &Path, llvm: &Path) -> Result<Self> {
        fs::create_dir_all(&place)?;
        let full =
            |path: &Path| fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()));
        let (place, sysroot, llvm) = (full(&place)?, full(sysroot)?, full(llvm)?);
        let toolchain = full(toolchain)?;
        // Keys have to be the same on every computer, so no paths of this one.
        let version = output(Command::new(llvm.join("clang")).arg("--version"))?;
        let mut headers = String::new();
        for line in version.lines().filter(|l| !l.starts_with("InstalledDir")) {
            headers.push_str(&format!("{line}\n"));
        }
        let here = sysroot.to_str().ok_or("Minux is at a strange path")?;
        let (mut libraries, mut library) = (Vec::new(), String::new());
        for (path, file) in files(&sysroot)? {
            let contents = fs::read(file)?;
            if is_library(&path) {
                library.push_str(&format!("{path} {}\n", hash(contents)));
                libraries.push(path);
            } else {
                let contents = match String::from_utf8(contents) {
                    Ok(text) => text.replace(here, "SYSROOT").into_bytes(),
                    Err(other) => other.into_bytes(),
                };
                headers.push_str(&format!("{path} {}\n", hash(contents)));
            }
        }
        let mut rust = output(Command::new(toolchain.join("bin/rustc")).arg("-vV"))?;
        // What Minux tells Rust about itself. `made-from` won't do, because Rust's path is in it.
        let target = format!("lib/rustlib/{TARGET}/target.json");
        rust.push_str(&fs::read_to_string(toolchain.join(target))?);
        Ok(Self {
            libraries,
            library,
            headers,
            rust,
            place,
            sysroot,
            toolchain,
            llvm,
        })
    }

    fn directory(&self, recipe: &str) -> PathBuf {
        self.place.join(recipe)
    }

    fn key(&self, recipe: &Recipe, others: &BTreeMap<String, Key>) -> Result<Key> {
        let mut key = Key::new();
        key.add("its source", &recipe.source.sha256);
        key.add("its recipe", format!("{:?}", recipe.build));
        for patch in &recipe.patches {
            let name = patch.file_name().unwrap_or_default().to_string_lossy();
            key.add(&name, fs::read(patch)?);
        }
        for name in &recipe.build.depends {
            let other = others.get(name).ok_or("built in the wrong order")?;
            key.add(name, other.to_text());
        }
        key.add("Minux's compiler or headers", &self.headers);
        if recipe.build.with == With::Cargo {
            key.add("Minux's Rust", &self.rust);
        }
        // An archive has only its own code.
        if recipe.commands().next().is_some() {
            key.add_library(self.library.as_bytes());
        }
        Ok(key)
    }

    /// Builds what is missing, and returns what it's made from.
    pub fn build(&self, recipe: &Recipe, others: &BTreeMap<String, Key>) -> Result<Key> {
        let name = &recipe.name;
        let place = self.directory(name);
        let key = self.key(recipe, others)?;
        let file = place.join("key");
        let old = fs::read_to_string(&file).ok().map(|text| Key::parse(&text));
        let work = place.join("work");
        match key.work_after(old.as_ref()) {
            Work::Nothing => return Ok(key),
            Work::Link => {
                println!("{name}: linking it with the new C library");
                fs::remove_file(&file)?;
                forget_programs(&work)?;
                // Nothing else in there, or `make` would find new headers.
                for library in &self.libraries {
                    fs::copy(
                        self.sysroot.join(library),
                        place.join("system").join(library),
                    )?;
                }
            }
            Work::All(why) => {
                println!("{name}: building it, because {why}");
                if place.exists() {
                    fs::remove_dir_all(&place)?;
                }
                self.unpack(recipe, &work)?;
                self.make_system(recipe, &place.join("system"))?;
            }
        }
        let root = place.join("root");
        if root.exists() {
            fs::remove_dir_all(&root)?;
        }
        fs::create_dir_all(root.join("usr"))?;
        let log = place.join("log");
        let mut commands = self.commands(recipe, &place)?;
        // A configured one stays so.
        if work.join(CONFIGURED).exists() {
            commands.retain(|(only_once, _)| !only_once);
        }
        fs::write(&log, "")?;
        for (_, command) in &mut commands {
            quietly(command, &log).map_err(|e| format!("{name}: {e}"))?;
        }
        fs::write(work.join(CONFIGURED), "")?;
        for command in recipe.commands() {
            let program = root.join("usr/bin").join(command);
            if !program.exists() {
                return Err(format!("{name}: the build made no /usr/bin/{command}").into());
            }
            quietly(
                Command::new(self.llvm.join("llvm-strip")).arg(program),
                &log,
            )?;
        }
        fs::write(file, key.to_text())?;
        Ok(key)
    }

    /// What to run, and whether it's only for the first time.
    fn commands(&self, recipe: &Recipe, place: &Path) -> Result<Vec<(bool, Command)>> {
        let work = place.join("work");
        let system = place.join("system");
        let root = place.join("root");
        let config = format!("--config={}/etc/{TARGET}.cfg", system.display());
        let clang = |name: &str| format!("{}/{name} {config}", self.llvm.display());
        let jobs = thread::available_parallelism().map_or(1, usize::from);
        let command = |program: &Path| {
            let mut command = Command::new(program);
            let mut path = vec![self.llvm.clone()];
            path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
            command
                .current_dir(&work)
                // Nothing that this computer has set should matter.
                .env_clear()
                .env("PATH", env::join_paths(path).unwrap_or_default())
                .env("HOME", place)
                .env("LC_ALL", "C.UTF-8")
                .env("TZ", "UTC")
                .env("SOURCE_DATE_EPOCH", "1")
                // Some put the version of the repository that they're in into the program,
                // and that would be ours.
                .env("GIT_CEILING_DIRECTORIES", place)
                .env("CC", clang("clang"))
                .env("CXX", clang("clang++"))
                .env("AR", self.llvm.join("llvm-ar"))
                .env("RANLIB", self.llvm.join("llvm-ranlib"))
                .env("STRIP", self.llvm.join("llvm-strip"))
                // Those of this computer are for this computer.
                .env("PKG_CONFIG_LIBDIR", system.join("lib/pkgconfig"))
                .env("MAKEFLAGS", format!("-j{jobs}"))
                .env("ROOT", &root);
            command
        };
        let options = &recipe.build.options;
        Ok(match recipe.build.with {
            With::Configure => {
                let mut configure = command(&work.join("configure"));
                configure
                    // Scripts know this system, and take Minux's C library for it.
                    .args(["--host=x86_64-unknown-linux-musl", "--prefix=/usr"])
                    .args(["--sysconfdir=/etc"])
                    .args(options);
                let make = command(Path::new("make"));
                let mut install = command(Path::new("make"));
                install
                    .arg("install")
                    .arg(format!("DESTDIR={}", root.display()));
                vec![(true, configure), (false, make), (false, install)]
            }
            With::Script => {
                let script = recipe.build.script.as_deref().unwrap_or_default();
                let mut shell = command(Path::new("sh"));
                shell.args(["-eu", "-c", script]);
                vec![(false, shell)]
            }
            With::Cargo => {
                let cargo = |arguments: &[&str]| {
                    let mut cargo = command(&self.toolchain.join("bin/cargo"));
                    for name in ["HOME", "CARGO_HOME", "RUSTUP_HOME"] {
                        if let Some(value) = env::var_os(name) {
                            cargo.env(name, value);
                        }
                    }
                    let flags = format!("{config} -Wno-unused-command-line-argument");
                    cargo
                        .args(arguments)
                        .args(["--locked", "--target", TARGET])
                        .env("RUSTC", self.toolchain.join("bin/rustc"))
                        .env("CARGO_TARGET_DIR", work.join("target"))
                        // For build scripts that compile C. Their own programs are for
                        // this computer.
                        .env_remove("CC")
                        .env_remove("CXX")
                        .env_remove("AR")
                        .env("CC_x86_64_unknown_minux", self.llvm.join("clang"))
                        .env("CXX_x86_64_unknown_minux", self.llvm.join("clang++"))
                        .env("AR_x86_64_unknown_minux", self.llvm.join("llvm-ar"))
                        .env("CFLAGS_x86_64_unknown_minux", &flags)
                        .env("CXXFLAGS_x86_64_unknown_minux", &flags);
                    cargo
                };
                let mut fetch = cargo(&["fetch"]);
                // The only step that may use the internet, for what the lock file names.
                for name in [
                    "HTTPS_PROXY",
                    "https_proxy",
                    "SSL_CERT_FILE",
                    "CARGO_HTTP_CAINFO",
                ] {
                    if let Some(value) = env::var_os(name) {
                        fetch.env(name, value);
                    }
                }
                let mut commands = vec![(true, fetch)];
                // Cargo doesn't notice a new C library, but it does notice another flag.
                let library = format!("-Cmetadata={}", hash(&self.library));
                for name in recipe.commands() {
                    let mut build = cargo(&["rustc", "--offline", "--release", "--bin", name]);
                    build.args(options).args(["--", &library]);
                    commands.push((false, build));
                    let mut install = command(Path::new("install"));
                    install
                        .arg("-D")
                        .arg(work.join("target").join(TARGET).join("release").join(name))
                        .arg(root.join("usr/bin").join(name));
                    commands.push((false, install));
                }
                commands
            }
        })
    }

    /// Minux's headers and libraries, and those of the recipes that this one depends on. A
    /// library that isn't in its recipe isn't there.
    fn make_system(&self, recipe: &Recipe, system: &Path) -> Result<()> {
        copy(&self.sysroot, system)?;
        for name in &recipe.build.depends {
            let usr = self.directory(name).join("root/usr");
            for part in ["include", "lib", "share"] {
                if usr.join(part).exists() {
                    copy(&usr.join(part), &system.join(part))?;
                }
            }
        }
        Ok(())
    }

    /// Gets the source, checks it, and changes what our patches say.
    fn unpack(&self, recipe: &Recipe, to: &Path) -> Result<()> {
        let archive = self.download(recipe)?;
        fs::create_dir_all(to)?;
        check(
            Command::new("tar")
                .args(["--strip-components=1", "-xf"])
                .arg(archive)
                .arg("-C")
                .arg(to),
        )?;
        for patch in &recipe.patches {
            check(
                Command::new("git")
                    .current_dir(to)
                    .args(["apply", "--whitespace=nowarn"])
                    .arg(fs::canonicalize(patch)?)
                    // It would take the paths as those of our repository.
                    .env("GIT_CEILING_DIRECTORIES", to.parent().unwrap_or(to)),
            )?;
        }
        Ok(())
    }

    /// Downloads a release once, and returns where it is.
    fn download(&self, recipe: &Recipe) -> Result<PathBuf> {
        let name = &recipe.name;
        let wanted = &recipe.source.sha256;
        let directory = self.place.join(DOWNLOADS);
        fs::create_dir_all(&directory)?;
        let path = directory.join(wanted);
        if path.exists() {
            return Ok(path);
        }
        let new = directory.join("new");
        let mut problem = format!("{name}: its recipe has no `urls`");
        for url in &recipe.source.urls {
            println!("{name}: downloading {url}");
            let result = check(
                Command::new("curl")
                    .args(["-fsSL", "--retry", "3", "--connect-timeout", "20", "-o"])
                    .arg(&new)
                    .arg(url),
            );
            if let Err(error) = result {
                problem = format!("{name}: {url}: {error}");
                continue;
            }
            let found = hash(fs::read(&new)?);
            if found == *wanted {
                fs::rename(new, &path)?;
                return Ok(path);
            }
            problem = format!("{name}: {url} has SHA-256 {found}, not {wanted}");
        }
        Err(problem.into())
    }

    /// What a recipe adds to the system: paths in `/usr`, and where the files are.
    pub fn files(&self, recipe: &Recipe) -> Result<Vec<(String, PathBuf)>> {
        let name = &recipe.name;
        let place = self.directory(name);
        let usr = place.join("root/usr");
        let mut all = Vec::new();
        if recipe.install.is_empty() {
            return Err(format!("{name} installs nothing. Is it a library?").into());
        }
        for path in &recipe.install {
            let from = usr.join(path);
            if from.is_dir() {
                let inside = files(&from)?.into_iter();
                all.extend(inside.map(|(file, from)| (format!("{path}/{file}"), from)));
            } else if from.exists() {
                all.push((path.clone(), from));
            } else {
                return Err(format!("{name}: the build made no /usr/{path}").into());
            }
        }
        for command in recipe.commands() {
            let needs = recipe.needs(command);
            if !needs.exists() {
                let missing = needs.display();
                return Err(format!("{name}: {missing} has to say what it may use").into());
            }
            all.push((format!("share/needs/{command}.needs"), needs));
        }
        for file in &recipe.license_files {
            let from = place.join("work").join(file);
            if !from.is_file() {
                return Err(format!("{name}: its source has no {file}").into());
            }
            let file = file.replace('/', "-");
            all.push((format!("share/licenses/{name}/{file}"), from));
        }
        Ok(all)
    }
}

/// Beside the recipes. No recipe can have a name with a dot.
const DOWNLOADS: &str = ".downloads";

/// In `work`, once the first build is through.
const CONFIGURED: &str = ".minux-configured";

/// Removes linked programs for Minux, so that `make` links them again. Those for this
/// computer can be anywhere in memory, which makes them another type.
fn forget_programs(directory: &Path) -> Result<()> {
    for (_, path) in files(directory)? {
        let mut start = [0; 18];
        let is_long = fs::File::open(&path)?.read_exact(&mut start).is_ok();
        if is_long && start.starts_with(b"\x7fELF") && start[16..] == [2, 0] {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Whether a file of the sysroot only matters when a program gets linked.
fn is_library(path: &str) -> bool {
    path == "lib/minux.ld" || (path.starts_with("lib/") && path.ends_with(".a"))
}

/// All files in a directory, sorted, with their paths in it.
fn files(directory: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut all = Vec::new();
    let mut open = vec![(String::new(), directory.to_owned())];
    while let Some((start, directory)) = open.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or("a file has a strange name")?;
            let path = format!("{start}{name}");
            // Not through links, which can lead anywhere.
            match entry.file_type()? {
                kind if kind.is_dir() => open.push((format!("{path}/"), entry.path())),
                kind if kind.is_file() => all.push((path, entry.path())),
                _ => {}
            }
        }
    }
    all.sort();
    Ok(all)
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    check(
        Command::new("cp")
            .args(["-a", "--reflink=auto", "--"])
            .arg(from.join("."))
            .arg(to),
    )
}

fn check(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command.status().map_err(|e| format!("{program}: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{program} failed: {status}").into()),
    }
}

fn output(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().map_err(|e| format!("{program}: {e}"))?;
    match output.status.success() {
        true => Ok(String::from_utf8(output.stdout)?),
        false => Err(format!("{program} failed: {}", output.status).into()),
    }
}

/// Runs something that says a lot. That goes to the log, and people see the end of it if
/// something is wrong.
fn quietly(command: &mut Command, log: &Path) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let file = fs::OpenOptions::new().append(true).open(log)?;
    let status = command.stdout(file.try_clone()?).stderr(file).status();
    if status.map_err(|e| format!("{program}: {e}"))?.success() {
        return Ok(());
    }
    let text = fs::read(log)?;
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<_> = text.lines().collect();
    eprintln!("{}", lines[lines.len().saturating_sub(40)..].join("\n"));
    Err(format!("the build failed, see {}", log.display()).into())
}
