//! What someone can type after `cargo xtask`. The help, the errors and the completions for
//! fish all come from the types here. To add an option, add a field with a comment for the
//! help, and use it in `main`.

use crate::{MAX_CORES, Result, TESTS};
use clap::{
    Arg, Command, CommandFactory, Parser, Subcommand, ValueEnum, ValueHint,
    builder::{PossibleValue, RangedU64ValueParser, TypedValueParser},
    error::{ContextKind, ContextValue, ErrorKind},
};
use clap_complete::Shell;
use std::{ffi::OsStr, io::Write, path::PathBuf};

/// Builds Minux, boots it in QEMU and tests it
#[derive(Debug, Parser)]
#[command(name = "xtask", bin_name = "cargo xtask")]
pub struct Cli {
    #[command(subcommand)]
    pub task: Task,
    /// How many CPUs Minux gets, up to 16. For `test`, this replaces what each test has
    #[arg(long, global = true, value_name = "N")]
    #[arg(value_parser = RangedU64ValueParser::<usize>::new().range(1..=MAX_CORES as u64))]
    pub cores: Option<usize>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum Task {
    /// Make the disk for `run weston`, and print where it is
    Build,
    /// Boot Minux in QEMU
    Run {
        /// What to start, or the image of a distro as a .tar file
        #[arg(default_value = "weston", value_parser = Names(modes, What::parse))]
        #[arg(value_hint = ValueHint::FilePath)]
        what: What,
        /// Let programs draw on this computer's GPU, for the desktops of Weston, labwc and KDE
        #[arg(long)]
        gpu: bool,
        /// Don't compile KDE, LXQt or GTK: take the last finished build from GitHub, and
        /// everything else from here
        #[arg(long)]
        no_build: bool,
        /// Build nothing at all: start what is on the disk from the last time, or what
        /// `system update` put there
        #[arg(long, conflicts_with = "no_build")]
        installed: bool,
        /// Add a finished program, from a directory that looks like the inside of a .hatpak.
        /// Only for KDE, LXQt and GTK
        #[arg(long, value_name = "DIRECTORY", value_hint = ValueHint::DirPath, conflicts_with = "installed")]
        with: Vec<PathBuf>,
        /// How much memory Minux gets, in GB. With 2, only about three of KDE's programs fit
        #[arg(long, value_name = "GB", default_value_t = 4,
            value_parser = clap::value_parser!(u32).range(1..=64))]
        memory: u32,
    },
    /// Make the container images that distros start from
    Base,
    /// Make a container image of a whole desktop, for `system update`. GitHub does this
    Pack {
        #[arg(value_enum)]
        desktop: Desktop,
        /// Where it goes
        #[arg(value_name = "FILE.tar", value_hint = ValueHint::FilePath)]
        file: PathBuf,
    },
    /// Boot an image from `pack` once: it has to draw its desktop, and nothing may crash
    Check {
        #[arg(value_name = "FILE.tar", value_hint = ValueHint::FilePath)]
        file: PathBuf,
    },
    /// Make the disk of a distro, and print where it is
    Image {
        /// The file that `podman save` wrote
        #[arg(value_name = "FILE.tar", value_hint = ValueHint::FilePath)]
        file: PathBuf,
    },
    /// Make a private key to sign versions of a distro, or programs
    Key {
        /// Where it goes. The public one goes beside it
        #[arg(value_hint = ValueHint::FilePath)]
        file: PathBuf,
    },
    /// Sign a version of a distro
    Sign {
        /// The file that `podman save` wrote
        #[arg(value_name = "FILE.tar", value_hint = ValueHint::FilePath)]
        file: PathBuf,
        /// The private key
        #[arg(value_hint = ValueHint::FilePath)]
        key: PathBuf,
        /// Write an image for a registry, with the signature and the public key inside
        #[arg(long, value_name = "FILE.tar", value_hint = ValueHint::FilePath)]
        to: Option<PathBuf>,
    },
    /// Build GTK 4 and the programs that use it, and print where they are
    Gtk,
    /// Pack a directory with a program into a .hatpak file
    Hatpak {
        /// What goes into the file. The README says what has to be in there
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// The private key
        #[arg(value_hint = ValueHint::FilePath)]
        key: PathBuf,
    },
    /// Sign a list of all .hatpak files in a directory, for any web server
    Repository {
        /// Where they are. The list goes there too
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// The private key that signed them
        #[arg(value_hint = ValueHint::FilePath)]
        key: PathBuf,
        /// What people see as its name
        title: String,
        /// More hatpaks that don't fit there, and the address where you upload them, such as a
        /// release on GitHub
        #[arg(long, num_args = 2, value_names = ["DIRECTORY", "URL"])]
        elsewhere: Vec<String>,
    },
    /// Build our own programs that aren't in the image as .hatpak files, and sign a list of them
    Publish {
        /// Where to put them. Any web server can have that directory
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// The private key
        #[arg(value_hint = ValueHint::FilePath)]
        key: PathBuf,
        /// More hatpaks that don't fit there, and the address where you upload them, such as a
        /// release on GitHub
        #[arg(long, num_args = 2, value_names = ["DIRECTORY", "URL"])]
        elsewhere: Vec<String>,
        /// Build nothing, and only add what `prepare` put into this directory
        #[arg(long, value_name = "DIRECTORY", value_hint = ValueHint::DirPath)]
        prepared: Option<PathBuf>,
    },
    /// Build what `publish` would add, without a key. GitHub does this, and signs it later
    Prepare {
        /// Where the hatpaks are that people have already
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
        /// Where the new ones go
        #[arg(value_hint = ValueHint::DirPath)]
        prepared: PathBuf,
    },
    /// Make the finished builds of KDE, LXQt and GTK that others download. GitHub does this
    Prebuilt {
        #[command(subcommand)]
        what: Prebuilt,
    },
    /// Build programs from their recipes, and only what changed
    Recipes {
        /// The directories in recipes/ to build
        #[arg(required_unless_present = "list")]
        names: Vec<String>,
        /// A file with more names, one in each line
        #[arg(long, value_name = "FILE", value_hint = ValueHint::FilePath)]
        list: Option<PathBuf>,
        /// More recipes. They replace those here with the same name
        #[arg(long, value_name = "DIRECTORY", value_hint = ValueHint::DirPath)]
        recipes: Option<PathBuf>,
        /// Put what they install into this new directory, for the /usr of an image
        #[arg(long, value_name = "DIRECTORY", value_hint = ValueHint::DirPath)]
        to: Option<PathBuf>,
    },
    /// Make what compilers need to build C programs for Minux
    Sysroot {
        /// Also our libraries, such as Wayland's, and OpenGL for programs that have their own
        #[arg(long)]
        libraries: bool,
    },
    /// Make what Rust needs to build programs for Minux
    Toolchain,
    /// Boot Minux once per test, and check what it does
    Test {
        /// Only the tests with this in their name
        #[arg(
            default_value = "",
            hide_default_value = true,
            hide_possible_values = true
        )]
        #[arg(value_parser = Names(tests, |name| Some(name.to_owned())))]
        name: String,
    },
    /// Measure how fast Minux reads and writes files on this computer
    Speed,
    /// Run the Kani proofs, which takes several minutes
    Verify,
    /// Print completions for fish
    Completions,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum Prebuilt {
    /// Print the name of the build that fits the sources here
    Name {
        /// `kde`, `hatpaks`, `lxqt` or `gtk`
        group: String,
    },
    /// Build all programs of a group, and pack them for others
    Pack {
        /// `kde`, `hatpaks`, `lxqt` or `gtk`
        group: String,
        /// Where the archive goes
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
    },
    /// Write down which headers a group is built with. With that, a build can be used for
    /// newer ones too
    Describe {
        /// `kde`, `hatpaks`, `lxqt` or `gtk`
        group: String,
        /// Where the file goes
        #[arg(value_hint = ValueHint::DirPath)]
        directory: PathBuf,
    },
    /// Sign a file from `pack` or `describe`
    Sign {
        #[arg(value_name = "FILE", value_hint = ValueHint::FilePath)]
        file: PathBuf,
        /// The private key
        #[arg(value_hint = ValueHint::FilePath)]
        key: PathBuf,
    },
}

/// What `cargo xtask run` can start.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Mode(Mode),
    /// A distro, in the file that `podman save` wrote.
    Image(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Mode {
    /// The desktop, which is also what starts without a name
    Weston,
    /// LXQt instead of Weston
    Lxqt,
    /// KDE instead of Weston
    Kde,
    /// LXQt with programs from GNOME, which use GTK 4
    Gtk,
    /// Only the compositor of LXQt
    Labwc,
    /// Our own small compositor instead of Weston
    Easton,
    /// Without windows: the shell has the whole screen
    Console,
    /// Without a screen: the shell is in your terminal
    Headless,
    /// With the Blood service (x86-64 Linux only)
    Blood,
    /// With a window from Qt to try
    Qt,
}

/// Those that can be whole images.
#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
pub enum Desktop {
    Kde,
}

impl What {
    fn parse(text: &str) -> Option<Self> {
        match Mode::from_str(text, false) {
            Ok(mode) => Some(Self::Mode(mode)),
            Err(_) => text.ends_with(".tar").then(|| Self::Image(text.into())),
        }
    }
}

fn modes() -> Vec<PossibleValue> {
    let modes = Mode::value_variants().iter();
    modes.filter_map(ValueEnum::to_possible_value).collect()
}

fn tests() -> Vec<PossibleValue> {
    TESTS.iter().map(|test| test.name.into()).collect()
}

/// Names for the help and the completions, and what makes sense of an argument. That can take
/// more than those names.
#[derive(Clone)]
struct Names<T>(fn() -> Vec<PossibleValue>, fn(&str) -> Option<T>);

impl<T: Clone + Send + Sync + 'static> TypedValueParser for Names<T> {
    type Value = T;

    fn parse_ref(
        &self,
        command: &Command,
        argument: Option<&Arg>,
        value: &OsStr,
    ) -> std::result::Result<T, clap::Error> {
        value.to_str().and_then(self.1).ok_or_else(|| {
            let mut error = clap::Error::new(ErrorKind::InvalidValue).with_cmd(command);
            let names = (self.0)().iter().map(|v| v.get_name().to_owned()).collect();
            let value = value.to_string_lossy().into_owned();
            for (kind, text) in [
                (
                    ContextKind::InvalidArg,
                    ContextValue::String(argument.map(Arg::to_string).unwrap_or_default()),
                ),
                (ContextKind::InvalidValue, ContextValue::String(value)),
                (ContextKind::ValidValue, ContextValue::Strings(names)),
            ] {
                error.insert(kind, text);
            }
            error
        })
    }

    fn possible_values(&self) -> Option<Box<dyn Iterator<Item = PossibleValue> + '_>> {
        Some(Box::new((self.0)().into_iter()))
    }
}

/// Writes completions for fish. They go beside those for the rest of Cargo.
pub fn completions(output: &mut impl Write) -> Result<()> {
    let xtask = Cli::command().name("xtask");
    let mut cargo = Command::new("cargo")
        .disable_help_flag(true)
        .disable_help_subcommand(true)
        .subcommand(xtask);
    clap_complete::generate(Shell::Fish, &mut cargo, "cargo", output);
    // That leaves out everything that isn't an option.
    let xtask = cargo.find_subcommand("xtask").ok_or("no xtask")?;
    for task in xtask.get_subcommands().filter(|t| t.get_name() != "help") {
        for argument in task.get_positionals() {
            let here = format!(
                "__fish_cargo_using_subcommand xtask; and __fish_seen_subcommand_from {}",
                task.get_name()
            );
            // Otherwise fish offers files.
            let hint = argument.get_value_hint();
            let takes_files = [ValueHint::FilePath, ValueHint::DirPath].contains(&hint);
            let values = argument.get_value_parser().possible_values();
            if !takes_files || values.is_some() {
                writeln!(output, "complete -c cargo -n '{here}' -f")?;
            }
            let Some(values) = values else {
                continue;
            };
            if takes_files {
                let images = "(__fish_complete_suffix .tar)";
                writeln!(output, "complete -c cargo -n '{here}' -a '{images}'")?;
            }
            let values: Vec<_> = values.collect();
            let names: Vec<_> = values.iter().map(PossibleValue::get_name).collect();
            let names = names.join(" ");
            for value in &values {
                let help = value.get_help().map(ToString::to_string);
                let help = help.unwrap_or_default().replace('\'', "\\'");
                writeln!(
                    output,
                    "complete -c cargo -n '{here}; and not __fish_seen_subcommand_from {names}' \
                     -a {} -d '{help}'",
                    value.get_name()
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> std::result::Result<Cli, ErrorKind> {
        let words = ["xtask"].into_iter().chain(line.split_whitespace());
        Cli::try_parse_from(words).map_err(|error| error.kind())
    }

    #[test]
    fn makes_sense() {
        Cli::command().debug_assert();
    }

    #[test]
    fn understands_what_people_type() {
        let run = |mode| Task::Run {
            what: What::Mode(mode),
            gpu: false,
            no_build: false,
            installed: false,
            with: Vec::new(),
            memory: 4,
        };
        let test = |name: &str| Task::Test { name: name.into() };
        for (line, task, cores) in [
            ("build", Task::Build, None),
            ("run", run(Mode::Weston), None),
            ("run lxqt", run(Mode::Lxqt), None),
            ("run gtk", run(Mode::Gtk), None),
            ("run --cores 2", run(Mode::Weston), Some(2)),
            ("run headless --cores 2", run(Mode::Headless), Some(2)),
            ("--cores 16 run --", run(Mode::Weston), Some(16)),
            ("test", test(""), None),
            ("test fish --cores 1", test("fish"), Some(1)),
            ("test no-such-test", test("no-such-test"), None),
        ] {
            let read = read(line).expect(line);
            assert_eq!((read.task, read.cores), (task, cores), "{line}");
        }
        let image = What::Image("a/b.tar".into());
        let task = Task::Run {
            what: image,
            gpu: true,
            no_build: false,
            installed: false,
            with: Vec::new(),
            memory: 4,
        };
        assert_eq!(read("run a/b.tar --gpu").unwrap().task, task);
        let task = Task::Run {
            what: What::Mode(Mode::Kde),
            gpu: false,
            no_build: true,
            installed: false,
            with: vec!["a/b".into()],
            memory: 8,
        };
        assert_eq!(
            read("run kde --no-build --with a/b --memory 8")
                .unwrap()
                .task,
            task
        );
    }

    #[test]
    fn refuses_mistakes() {
        for (line, kind) in [
            ("run gnome", ErrorKind::InvalidValue),
            ("run --core 2", ErrorKind::UnknownArgument),
            ("run --cores 0", ErrorKind::ValueValidation),
            ("test --cores 17", ErrorKind::ValueValidation),
            ("recipes", ErrorKind::MissingRequiredArgument),
            ("image", ErrorKind::MissingRequiredArgument),
            ("sign a.tar", ErrorKind::MissingRequiredArgument),
            ("repository a b", ErrorKind::MissingRequiredArgument),
            ("buidl", ErrorKind::InvalidSubcommand),
        ] {
            assert_eq!(read(line).err(), Some(kind), "{line}");
        }
    }

    #[test]
    fn completes_names() {
        let mut text = Vec::new();
        completions(&mut text).unwrap();
        let text = String::from_utf8(text).unwrap();
        for part in [
            "-a headless -d ",
            "-a boot -d ",
            "-l cores",
            "-a \"verify\"",
        ] {
            assert!(text.contains(part), "{part}");
        }
    }
}
