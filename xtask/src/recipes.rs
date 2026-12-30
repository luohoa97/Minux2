//! Builds programs from their recipes, each on its own. `recipes/README.md` says what those
//! are. Every distro can use the ones there, and bring more.

mod build;
mod key;
mod recipe;

use crate::{Result, clang, root, sysroot, toolchain};
use build::Builder;
use recipe::Recipe;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Builds the recipes with these names, and those in the file `list`. Recipes in the directory
/// `more` count first. With `to`, what they install goes into that empty or new directory, as
/// it is in `/usr`.
pub fn run(
    names: &[String],
    list: Option<&Path>,
    more: Option<&Path>,
    to: Option<&Path>,
) -> Result<()> {
    let mut wanted = names.to_vec();
    if let Some(list) = list {
        let text = fs::read_to_string(list);
        let text = text.map_err(|e| format!("{}: {e}", list.display()))?;
        wanted.extend(recipe::programs(&text));
    }
    // Files from an earlier time would end up in the image too.
    if let Some(to) = to.filter(|to| to.exists())
        && fs::read_dir(to)?.next().is_some()
    {
        return Err(format!("{} isn't empty. Delete it first", to.display()).into());
    }
    let ours = root().join("recipes");
    let order = recipe::order(&wanted, |name| {
        let theirs = more.filter(|more| more.join(name).is_dir());
        Recipe::read(theirs.unwrap_or(&ours), name)
    })?;
    clang::get()?;
    let builder = Builder::new(
        root().join("target/recipes"),
        &sysroot::make()?,
        &toolchain::make()?,
        &build_c::clang::tool(""),
    )?;
    let mut keys = BTreeMap::new();
    for recipe in &order {
        let key = builder.build(recipe, &keys)?;
        keys.insert(recipe.name.clone(), key);
    }
    if let Some(to) = to {
        let programs = order.iter().filter(|recipe| wanted.contains(&recipe.name));
        collect(&builder, programs, to)?;
    }
    Ok(())
}

/// Builds the recipes of these libraries, and returns the directory of each that has what
/// others need of it, as in `/usr`.
pub fn libraries(names: &[&str]) -> Result<Vec<PathBuf>> {
    let names: Vec<_> = names.iter().map(|&name| name.to_owned()).collect();
    run(&names, None, None, None)?;
    let all = root().join("target/recipes");
    Ok(names
        .iter()
        .map(|name| all.join(name).join("root/usr"))
        .collect())
}

/// Puts what the recipes install into one directory, which an image gets as its `/usr`.
fn collect<'a>(
    builder: &Builder,
    recipes: impl Iterator<Item = &'a Recipe>,
    to: &Path,
) -> Result<()> {
    let mut all: BTreeMap<String, PathBuf> = BTreeMap::new();
    for recipe in recipes {
        for (path, from) in builder.files(recipe)? {
            if all.insert(path.clone(), from).is_some() {
                let name = &recipe.name;
                return Err(format!("{name}: another program has /usr/{path} too").into());
            }
        }
    }
    for (path, from) in all {
        let to = to.join(path);
        fs::create_dir_all(to.parent().unwrap_or(&to))?;
        fs::copy(from, to)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Without building them, so this finds typing mistakes at once.
    #[test]
    fn all_recipes_are_complete() {
        let ours = root().join("recipes");
        let mut names = Vec::new();
        for entry in fs::read_dir(&ours).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                names.push(entry.file_name().into_string().unwrap());
            }
        }
        let order = recipe::order(&names, |name| Recipe::read(&ours, name)).unwrap();
        assert_eq!(
            order.iter().map(|r| &r.name).collect::<BTreeSet<_>>(),
            names.iter().collect()
        );
        for recipe in &order {
            for command in recipe.commands() {
                let needs = recipe.needs(command);
                assert!(needs.exists(), "{} is missing", needs.display());
            }
        }
    }
}
