//! What is in a recipe.

use crate::Result;
use serde::Deserialize;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct File {
    version: String,
    /// Only for people. The license itself is in `license-files`.
    #[allow(dead_code)]
    license: String,
    license_files: Vec<String>,
    source: Source,
    build: Build,
    #[serde(default)]
    install: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// Where the release is. All of them have the same file. `{version}` stands for the
    /// version.
    pub urls: Vec<String>,
    pub sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub with: With,
    /// Other recipes whose headers and libraries it uses.
    #[serde(default)]
    pub depends: Vec<String>,
    /// For `configure` or Cargo.
    #[serde(default)]
    pub options: Vec<String>,
    /// The commands, if it's built with a script.
    pub script: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum With {
    /// `./configure`, `make` and `make install`.
    Configure,
    Cargo,
    /// Its own commands.
    Script,
}

#[derive(Debug)]
pub struct Recipe {
    pub name: String,
    pub directory: PathBuf,
    pub license_files: Vec<String>,
    pub source: Source,
    pub build: Build,
    /// What the system gets, as paths in `/usr`. Libraries have nothing.
    pub install: Vec<String>,
    pub patches: Vec<PathBuf>,
}

impl Recipe {
    pub fn read(recipes: &Path, name: &str) -> Result<Self> {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_+".contains(c);
        if name.is_empty() || !name.chars().all(is_plain) {
            return Err(format!("`{name}` can't be the name of a recipe").into());
        }
        let directory = recipes.join(name);
        let path = directory.join("recipe.toml");
        let text = fs::read_to_string(&path);
        let text = text.map_err(|e| format!("there is no recipe for {name}: {e}"))?;
        Self::parse(name, directory, &text).map_err(|e| format!("{}: {e}", path.display()).into())
    }

    fn parse(name: &str, directory: PathBuf, text: &str) -> Result<Self> {
        let File {
            version,
            license: _,
            license_files,
            mut source,
            build,
            install,
        } = toml::from_str(text)?;
        for url in &mut source.urls {
            *url = url.replace("{version}", &version);
        }
        if (build.with == With::Script) != build.script.is_some() {
            return Err("`script` belongs to `with = \"script\"`, and only there".into());
        }
        let mut patches = Vec::new();
        for entry in fs::read_dir(&directory).into_iter().flatten() {
            let path = entry?.path();
            if path.extension().is_some_and(|end| end == "patch") {
                patches.push(path);
            }
        }
        patches.sort();
        let recipe = Self {
            name: name.to_owned(),
            directory,
            license_files,
            source,
            build,
            install,
            patches,
        };
        let paths = recipe.install.iter().chain(&recipe.license_files);
        if let Some(path) = paths.into_iter().find(|path| !stays_inside(path)) {
            return Err(format!("`{path}` has to be a path without `..`").into());
        }
        Ok(recipe)
    }

    /// The names of its commands.
    pub fn commands(&self) -> impl Iterator<Item = &str> {
        self.install
            .iter()
            .filter_map(|path| path.strip_prefix("bin/"))
    }

    /// What a command may use.
    pub fn needs(&self, command: &str) -> PathBuf {
        self.directory.join(format!("{command}.needs"))
    }
}

fn stays_inside(path: &str) -> bool {
    !path.is_empty() && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// The names in a distro's list of programs: one in each line, and comments after a `#`.
pub fn programs(text: &str) -> Vec<String> {
    let lines = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or(line).trim());
    lines
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The recipes and everything that they depend on, each after what it depends on.
pub fn order(wanted: &[String], read: impl Fn(&str) -> Result<Recipe>) -> Result<Vec<Recipe>> {
    fn add(
        name: &str,
        read: &impl Fn(&str) -> Result<Recipe>,
        open: &mut Vec<String>,
        done: &mut BTreeSet<String>,
        order: &mut Vec<Recipe>,
    ) -> Result<()> {
        if done.contains(name) {
            return Ok(());
        }
        if open.iter().any(|other| other == name) {
            return Err(format!("{name} depends on itself: {}", open.join(" → ")).into());
        }
        open.push(name.to_owned());
        let recipe = read(name)?;
        for other in &recipe.build.depends {
            add(other, read, open, done, order)?;
        }
        open.pop();
        done.insert(name.to_owned());
        order.push(recipe);
        Ok(())
    }
    let (mut done, mut order) = (BTreeSet::new(), Vec::new());
    for name in wanted {
        add(name, &read, &mut Vec::new(), &mut done, &mut order)?;
    }
    Ok(order)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn recipe(name: &str, depends: &[&str], install: &[&str]) -> Recipe {
        let text = format!(
            "version = '1.2'\nlicense = 'MIT'\nlicense-files = ['LICENSE']\n\
             install = {install:?}\n[source]\nurls = ['https://x/{{version}}.tar']\n\
             sha256 = 'ab'\n[build]\nwith = 'configure'\ndepends = {depends:?}\n"
        );
        Recipe::parse(name, PathBuf::from("/nowhere"), &text).unwrap()
    }

    #[test]
    fn reads_a_recipe() {
        let recipe = recipe("a", &["b"], &["bin/a", "share/a"]);
        assert_eq!(recipe.source.urls, ["https://x/1.2.tar"]);
        assert_eq!(recipe.commands().collect::<Vec<_>>(), ["a"]);
        assert!(!stays_inside("../a") && !stays_inside("/a") && stays_inside("a/b"));
    }

    #[test]
    fn builds_what_others_need_first() {
        let read = |name: &str| -> Result<Recipe> {
            let depends: &[&str] = match name {
                "a" => &["b", "c"],
                "b" => &["c"],
                "c" => &[],
                "x" => &["y"],
                "y" => &["x"],
                _ => return Err("missing".into()),
            };
            Ok(recipe(name, depends, &[]))
        };
        let names = |wanted: &[&str]| -> Result<Vec<String>> {
            let wanted: Vec<_> = wanted.iter().map(|name| (*name).to_owned()).collect();
            Ok(order(&wanted, read)?
                .into_iter()
                .map(|recipe| recipe.name)
                .collect())
        };
        assert_eq!(names(&["a", "b"]).unwrap(), ["c", "b", "a"]);
        assert!(names(&["x"]).unwrap_err().to_string().contains("itself"));
        assert!(names(&["z"]).is_err());
    }

    #[test]
    fn reads_the_list() {
        assert_eq!(programs("# all\nnano\n\n tree # nice\n"), ["nano", "tree"]);
    }
}
