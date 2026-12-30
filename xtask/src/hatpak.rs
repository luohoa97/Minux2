//! Makes `.hatpak` files, and repositories with them. `user/hatpak/core` says what is in both.

use crate::{Entry, Result, doom, entries, kde, keys, lxqt, now_number, programs, root};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use hatpak_core::{
    About, BLOCK, CONTENTS, Item, LIST, List, NEEDS, SIGNATURE, Signed, header, to_hex,
};
use sha2::{Digest, Sha256};
use signed::Statement;
use start_page::Needs;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

/// Packs a directory that looks as `hatpak-core` describes. Returns the path of the file,
/// which is beside the directory.
pub fn pack(directory: &Path, key: &Path) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    let files = entries(directory)?;
    let file = make(&files, &private, now_number()?)?;
    let about = about_in(&files)?;
    let about = About::parse(&about)?;
    let name = format!("{}-{}.hatpak", about.name, about.version);
    let path = fs::canonicalize(directory)?.with_file_name(name);
    fs::write(&path, file)?;
    Ok(path)
}

fn about_in(files: &[Entry]) -> Result<String> {
    let about = files.iter().find(|entry| entry.path == "about");
    let about = about.and_then(|entry| entry.contents.clone());
    Ok(String::from_utf8(about.ok_or("there is no file `about`")?)?)
}

/// `number` has to be higher than that of the version before.
pub fn make(files: &[Entry], private: &[u8; 32], number: u64) -> Result<Vec<u8>> {
    let about = about_in(files)?;
    let about = About::parse(&about).map_err(|why| format!("about: {why}"))?;
    let name = about.name;
    let find = |path: String| files.iter().find(|entry| entry.path == path);
    if find(format!("bin/{name}")).is_none_or(|entry| entry.contents.is_none()) {
        return Err(format!("there is no program bin/{name}").into());
    }
    if let Some(needs) = find(format!("{NEEDS}/{name}.needs")) {
        let needs = str::from_utf8(needs.contents.as_deref().unwrap_or_default())?;
        let needs = Needs::parse(needs);
        let needs = needs.map_err(|line| format!("{name}.needs: line {line} makes no sense"))?;
        for place in needs.only() {
            if needs.for_download().only().all(|other| other != place) {
                println!(
                    "Nobody can allow a program from a file to use {}, so it won't",
                    place.path
                );
            }
        }
    }
    let contents = GzEncoder::new(Vec::new(), Compression::best());
    let contents = archive(files, contents)?.finish()?;
    let statement = Statement {
        title: &about.title(),
        number,
        hash: Sha256::digest(&contents).into(),
    };
    let statement = statement.sign_as(signed::About::Program, private);
    let signature = Signed {
        key: signed::public_key(private),
        statement: &statement.ok_or("the version has more than one line")?,
        rest: "",
    };
    let mut outer = tar::Builder::new(Vec::new());
    for (name, contents) in [
        (SIGNATURE, signature.text().as_bytes()),
        (CONTENTS, &contents),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(contents.len() as u64);
        outer.append_data(&mut header, name, contents)?;
    }
    Ok(outer.into_inner()?)
}

/// Writes a tar archive with these files.
fn archive<W: Write>(files: &[Entry], to: W) -> Result<W> {
    let mut archive = tar::Builder::new(to);
    for Entry { path, contents } in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(if contents.is_some() { 0o644 } else { 0o755 });
        let contents = match contents {
            Some(contents) => &contents[..],
            None => {
                header.set_entry_type(tar::EntryType::Directory);
                &[]
            }
        };
        header.set_size(contents.len() as u64);
        archive.append_data(&mut header, path, contents)?;
    }
    Ok(archive.into_inner()?)
}

/// What someone has to know about a `.hatpak` for the list.
struct Package {
    about: String,
    number: u64,
}

fn read(file: &[u8], key: &signed::Key) -> Result<Package> {
    let bad = "it isn't a .hatpak";
    let part = |start: usize, name| -> Option<&[u8]> {
        let size = header(file.get(start..)?.first_chunk::<BLOCK>()?, name)? as usize;
        file.get(start + BLOCK..)?.get(..size)
    };
    let signature = part(0, SIGNATURE).ok_or(bad)?;
    let start = BLOCK + signature.len().next_multiple_of(BLOCK);
    let contents = part(start, CONTENTS).ok_or(bad)?;
    let signature = Signed::parse(str::from_utf8(signature)?).ok_or(bad)?;
    if signature.key != *key {
        return Err("it's signed with another key than this repository".into());
    }
    let statement = Statement::signed_by(key, signed::About::Program, signature.statement)?;
    if <[u8; 32]>::from(Sha256::digest(contents)) != statement.hash {
        return Err("it's damaged".into());
    }
    for entry in tar::Archive::new(GzDecoder::new(contents)).entries()? {
        let mut entry = entry?;
        if entry.path()? == Path::new("about") {
            let mut about = String::new();
            entry.read_to_string(&mut about)?;
            return Ok(Package {
                about,
                number: statement.number,
            });
        }
    }
    Err("there is no file `about` in it".into())
}

/// Makes the list from files with their names or addresses, and from items that another list
/// had. Of several versions, it has the newest one.
pub fn list(
    files: &[(String, Vec<u8>)],
    private: &[u8; 32],
    title: &str,
    number: u64,
    kept: &[Item],
) -> Result<String> {
    let key = signed::public_key(private);
    let mut packages = Vec::new();
    for (name, file) in files {
        let package = read(file, &key).map_err(|why| format!("{name}: {why}"))?;
        packages.push((name, file, package));
    }
    packages.sort_by_key(|(_, _, package)| std::cmp::Reverse(package.number));
    let mut items: Vec<Item> = Vec::new();
    for (file, contents, package) in &packages {
        let about = About::parse(&package.about)?;
        if items.iter().all(|item| item.name != about.name) {
            items.push(Item {
                name: about.name,
                number: package.number,
                size: contents.len() as u64,
                hash: Sha256::digest(contents).into(),
                file,
                version: about.version,
                summary: about.summary,
            });
        }
    }
    for item in kept {
        match items.iter_mut().find(|other| other.name == item.name) {
            Some(other) if other.number < item.number => *other = *item,
            Some(_) => {}
            None => items.push(*item),
        }
    }
    items.sort_by_key(|item| item.name);
    let text = List { items }.text();
    if List::parse(&text).is_none() {
        return Err("a file's name has something else than letters, digits and -._+~".into());
    }
    let statement = Statement {
        title,
        number,
        hash: Sha256::digest(&text).into(),
    };
    let statement = statement.sign_as(signed::About::Repository, private);
    let statement = statement.ok_or("the title has more than one line")?;
    let signed = Signed {
        key,
        statement: &statement,
        rest: &text,
    };
    Ok(signed.text())
}

/// Hatpaks that people get from another place than the list.
pub struct Elsewhere {
    /// Where they are on this computer.
    directory: PathBuf,
    /// The address of that directory.
    url: String,
}

/// From the two values of the option.
pub fn elsewhere(values: &[String]) -> Option<Elsewhere> {
    let [directory, url] = values else {
        return None;
    };
    Some(Elsewhere {
        directory: directory.into(),
        url: url.clone(),
    })
}

/// All `.hatpak` files in a directory.
fn files(directory: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ending| ending == "hatpak") {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            files.push((name.into_owned(), fs::read(&path)?));
        }
    }
    Ok(files)
}

/// The list in a repository that is signed with this key, without the signature.
fn old_list(path: &Path, key: &signed::Key) -> Result<String> {
    if !path.exists() {
        return Ok(String::new());
    }
    let problem = |why: &str| format!("{}: {why}. Remove it to start over", path.display());
    let text = fs::read_to_string(path)?;
    let signed = Signed::parse(&text).ok_or_else(|| problem("this isn't a list"))?;
    if signed.key != *key {
        return Err(problem("another key signed this list").into());
    }
    let statement = Statement::signed_by(key, signed::About::Repository, signed.statement)?;
    if <[u8; 32]>::from(Sha256::digest(signed.rest)) != statement.hash {
        return Err(problem("the list is damaged").into());
    }
    Ok(signed.rest.to_owned())
}

/// Writes the list for all `.hatpak` files in a directory. Any web server can have that. What
/// the list already had from elsewhere stays in it.
pub fn repository(
    directory: &Path,
    key: &Path,
    title: &str,
    elsewhere: Option<&Elsewhere>,
) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    let mut files = files(directory)?;
    if let Some(elsewhere) = elsewhere {
        let url = elsewhere.url.trim_end_matches('/');
        let more = self::files(&elsewhere.directory)?;
        files.extend(
            more.into_iter()
                .map(|(name, file)| (format!("{url}/{name}"), file)),
        );
    }
    let path = directory.join(LIST);
    let old = old_list(&path, &signed::public_key(&private))?;
    let mut kept = List::parse(&old)
        .ok_or("the old list makes no sense")?
        .items;
    kept.retain(Item::is_elsewhere);
    let list = list(&files, &private, title, now_number()?, &kept)?;
    let new = path.with_extension("new");
    fs::File::create(&new)?.write_all(list.as_bytes())?;
    fs::rename(new, &path)?;
    Ok(path)
}

const FOR_TESTS: &str = "https://example.com/programs";
/// The repository that the system of the tests has from the start, and one with a wrong key.
const START: &str = "https://example.com/start";

/// The file with those.
pub fn first_remotes_for_tests() -> String {
    let key = |private| to_hex(&signed::public_key(private));
    format!(
        "start {START} {}\nfalse https://example.com/false {}\n",
        key(&PRIVATE),
        key(&PRIVATE)
    )
}

/// Only for tests, so everyone can know it.
const PRIVATE: [u8; 32] = [7; 32];

/// What the tests find on the fake internet. `hop` is fish with another name, because that
/// can say what it finds. `jump` is Snake, which has a window.
pub fn for_tests(fish: &[u8], snake: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    const URL: &str = FOR_TESTS;
    const OTHER: [u8; 32] = [8; 32];
    let file = |path: &str, contents: &[u8]| Entry {
        path: path.to_owned(),
        contents: Some(contents.to_vec()),
    };
    let hop = |version: &str| {
        let about =
            format!("name hop\nversion {version}\nrepository {URL}/\nsummary Hops around\n");
        [
            file("about", about.as_bytes()),
            file("bin/hop", fish),
            file("share/needs/hop.needs", b"console\nmemory\ndirectory ~/D\n"),
            file("share/hop/text", format!("this is {version}\n").as_bytes()),
        ]
    };
    let jump = [
        file(
            "about",
            format!("name jump\nversion 1\nrepository {URL}\nsummary Jumps\n").as_bytes(),
        ),
        file("bin/jump", snake),
        file(
            "share/needs/jump.needs",
            b"window\nmemory\nnetwork internet\n",
        ),
        file(
            "share/applications/jump.desktop",
            b"[Desktop Entry]\nName=Jump\nCategories=Game;\nExec=netsurf\n",
        ),
        file(
            "share/icons/jump.png",
            &fs::read(crate::root().join("image/usr/share/netsurf/netsurf.png"))?,
        ),
    ];
    let new = make(&hop("2"), &PRIVATE, 2)?;
    let jump = make(&jump, &PRIVATE, 1)?;
    let good = vec![
        (
            "https://example.com/releases/hop-2.hatpak".to_owned(),
            new.clone(),
        ),
        ("jump-1.hatpak".to_owned(), jump),
    ];
    // Someone else made these, who says that they belong to the good repository.
    let theirs = make(&hop("3"), &OTHER, 3)?;
    let bad = vec![("hop-3.hatpak".to_owned(), theirs)];
    let skip = make(
        &[
            file(
                "about",
                format!("name skip\nversion 1\nrepository {START}\nsummary Skips it\n").as_bytes(),
            ),
            file("bin/skip", fish),
        ],
        &PRIVATE,
        1,
    )?;
    let start = vec![("skip-1.hatpak".to_owned(), skip)];
    let mut damaged = new;
    let middle = damaged.len() / 2;
    damaged[middle] ^= 1;

    let mut all = vec![
        ("/hop-1.hatpak".to_owned(), make(&hop("1"), &PRIVATE, 1)?),
        ("/damaged.hatpak".to_owned(), damaged),
    ];
    for (place, files, private, title) in [
        ("programs", good, &PRIVATE, "Good programs"),
        ("bad", bad, &OTHER, "Bad programs"),
        ("start", start, &PRIVATE, "First programs"),
        ("false", vec![], &OTHER, "Not the first programs"),
    ] {
        let text = list(&files, private, title, 1, &[])?;
        all.push((format!("/{place}/{LIST}"), text.into_bytes()));
        for (name, contents) in files {
            // The address of that one leads to another server.
            let path = match name.strip_prefix("https://example.com/releases") {
                Some(name) => format!("/storage{name}"),
                None => format!("/{place}/{name}"),
            };
            all.push((path, contents));
        }
    }
    Ok(all)
}

/// Where everyone can get the source of [our own programs](publish).
const SOURCE: &str = "https://github.com/luohoa97/Minux2";
/// What people see as the name of our own repository.
const TITLE: &str = "Programs for Minux";

/// Those of our own programs that a directory doesn't have yet, with their versions. A new
/// one needs a new version.
fn missing(directory: &Path) -> Result<Vec<(&'static str, String)>> {
    let all = programs::hatpaks().chain(kde::programs::hatpaks());
    let all = all.chain([doom::about()]);
    let mut all = all.collect::<Result<Vec<_>>>()?;
    all.retain(|(name, version)| !directory.join(format!("{name}-{version}.hatpak")).exists());
    Ok(all)
}

/// Builds what [`publish`] would add to a directory, but only puts it into `prepared`. That
/// needs no key. If one can't be built, the others are still there after the error.
pub fn prepare(directory: &Path, prepared: &Path) -> Result<()> {
    fs::create_dir_all(prepared)?;
    let mut result = Ok(());
    for (name, version) in missing(directory)? {
        let files = match built(name) {
            Ok(files) => files,
            Err(why) => {
                result = Err(format!("{name} {version}: {why}").into());
                continue;
            }
        };
        let path = prepared.join(format!("{name}.tar"));
        fs::write(&path, archive(&files, Vec::new())?)?;
        println!("{}", path.display());
    }
    result
}

/// Reads what [`prepare`] wrote for a program. Nobody vouches for that file, and this may run
/// where the key is, so it takes nothing from outside of the file.
fn read_prepared(file: &[u8], name: &str, version: &str) -> Result<Vec<Entry>> {
    let mut files = Vec::new();
    for entry in tar::Archive::new(file).entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        let path = path.to_str().ok_or("a file's name isn't UTF-8")?;
        let path = path.trim_end_matches('/').to_owned();
        let contents = match entry.header().entry_type() {
            tar::EntryType::Directory => None,
            tar::EntryType::Regular => {
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents)?;
                Some(contents)
            }
            _ => return Err(format!("{name}: {path} is neither a file nor a directory").into()),
        };
        files.push(Entry { path, contents });
    }
    let about = about_in(&files)?;
    let about = About::parse(&about)?;
    if (about.name, about.version) != (name, version) {
        return Err(format!("{name} {version}: this is {}", about.title()).into());
    }
    Ok(files)
}

/// Fills a directory with our own programs, and signs the list. Those that are there already
/// stay as they are. With `prepared`, it builds nothing, and only adds what [`prepare`] put
/// there.
pub fn publish(
    directory: &Path,
    key: &Path,
    elsewhere: Option<&Elsewhere>,
    prepared: Option<&Path>,
) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    for (name, version) in missing(directory)? {
        let prepared = prepared.map(|prepared| prepared.join(format!("{name}.tar")));
        if prepared.as_ref().is_some_and(|file| !file.exists()) {
            continue;
        }
        // Their licenses want that whoever gets a program can get its source too: that of
        // exactly this build, with our changes and what builds it.
        let source = format!(
            "{name} {version} is built from {SOURCE}/tree/{}\n",
            commit()?
        );
        let files = match prepared {
            Some(file) => read_prepared(&fs::read(file)?, name, &version)?,
            None => built(name)?,
        };
        fs::write(
            directory.join(format!("{name}-{version}-source.txt")),
            source,
        )?;
        let path = directory.join(format!("{name}-{version}.hatpak"));
        fs::write(&path, make(&files, &private, now_number()?)?)?;
        println!("{}", path.display());
    }
    repository(directory, key, TITLE, elsewhere)
}

/// What goes into the `.hatpak` of one of our own programs.
fn built(name: &str) -> Result<Vec<Entry>> {
    if name == "doom" {
        return doom::hatpak();
    }
    match kde::programs::hatpak(name)? {
        Some(files) => Ok(files),
        None => lxqt::hatpak(name),
    }
}

/// The last commit, if it's what gets built and everyone can get it.
fn commit() -> Result<String> {
    let git = |arguments: &[&str]| {
        Command::new("git")
            .current_dir(root())
            .args(arguments)
            .output()
    };
    let changes = git(&["status", "--porcelain"])?;
    if !changes.status.success() || !changes.stdout.is_empty() {
        return Err("commit your changes first, because people need the source".into());
    }
    let published = git(&["merge-base", "--is-ancestor", "HEAD", "origin/main"])?;
    if !published.status.success() {
        return Err("push to main first, because people need the source".into());
    }
    let commit = git(&["rev-parse", "HEAD"])?;
    Ok(String::from_utf8(commit.stdout)?.trim().to_owned())
}

/// One of [our own programs](publish), as if it was from the good repository of [`for_tests`].
pub fn own_for_tests(name: &str) -> Result<(String, Vec<u8>)> {
    let mut files = built(name)?;
    let about = about_in(&files)?;
    let about = About::parse(&about)?;
    let text = format!(
        "name {name}\nversion {}\nrepository {FOR_TESTS}\nsummary {}\n",
        about.version, about.summary
    );
    files.retain(|entry| entry.path != "about");
    files.push(Entry {
        path: "about".to_owned(),
        contents: Some(text.into()),
    });
    Ok((format!("/{name}.hatpak"), make(&files, &PRIVATE, 1)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_was_prepared() {
        let file = |path: &str, contents: &str| Entry {
            path: path.to_owned(),
            contents: Some(contents.into()),
        };
        let about = "name hop\nversion 2\nrepository https://example.com\nsummary Hops\n";
        let long = format!("share/hop/{}", "long/".repeat(30));
        let files = [
            file("about", about),
            file("bin/hop", "program"),
            file(&format!("{long}name"), ""),
            Entry {
                path: "share/hop/empty".to_owned(),
                contents: None,
            },
        ];
        let packed = archive(&files, Vec::new()).unwrap();
        let read = read_prepared(&packed, "hop", "2").unwrap();
        assert_eq!(read.len(), files.len());
        for (read, file) in read.iter().zip(&files) {
            assert_eq!((&read.path, &read.contents), (&file.path, &file.contents));
        }
        assert!(read_prepared(&packed, "hop", "3").is_err());
        assert!(read_prepared(&packed, "jump", "2").is_err());

        // A link could lead to the key.
        let mut links = tar::Builder::new(packed[..packed.len() - 1024].to_vec());
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        let link = links.append_link(&mut header, "share/hop/key", "/tmp/key");
        link.unwrap();
        assert!(read_prepared(&links.into_inner().unwrap(), "hop", "2").is_err());
    }

    #[test]
    fn makes_a_repository() {
        let all = for_tests(b"fish", b"snake").unwrap();
        let text = &all.iter().find(|(path, _)| path == "/programs/programs");
        let text = str::from_utf8(&text.unwrap().1).unwrap();
        let signed = Signed::parse(text).unwrap();
        let about = signed::About::Repository;
        let statement = Statement::signed_by(&signed.key, about, signed.statement).unwrap();
        assert_eq!(statement.title, "Good programs");
        assert_eq!(statement.hash, *Sha256::digest(signed.rest));
        let list = List::parse(signed.rest).unwrap();
        let names: Vec<_> = list.items.iter().map(|item| item.name).collect();
        assert_eq!(names, ["hop", "jump"]);
        let item = list.find("hop").unwrap();
        assert_eq!((item.version, item.number), ("2", 2));

        // It keeps the newest version, and takes nothing from someone else.
        let file = |path: &str| {
            let found = all.iter().find(|(other, _)| other == path);
            (
                path.trim_start_matches('/').to_owned(),
                found.unwrap().1.clone(),
            )
        };
        let old = file("/hop-1.hatpak");
        let new = ("hop-2.hatpak".to_owned(), file("/storage/hop-2.hatpak").1);
        let text = super::list(&[old.clone(), new.clone()], &[7; 32], "A", 1, &[]).unwrap();
        let rest = Signed::parse(&text).unwrap().rest;
        let list = List::parse(rest).unwrap();
        assert_eq!((list.items.len(), list.items[0].number), (1, 2));
        // What isn't there now stays, unless there is a newer version.
        let kept = [Item {
            file: "https://example.com/hop.hatpak",
            ..list.items[0]
        }];
        for (files, expected) in [
            (vec![], kept[0].file),
            (vec![old], kept[0].file),
            (vec![new], "hop-2.hatpak"),
        ] {
            let text = super::list(&files, &[7; 32], "A", 1, &kept).unwrap();
            let list = List::parse(Signed::parse(&text).unwrap().rest).unwrap();
            assert_eq!((list.items.len(), list.items[0].file), (1, expected));
        }
        for bad in ["/damaged.hatpak", "/bad/hop-3.hatpak"] {
            assert!(super::list(&[file(bad)], &[7; 32], "A", 1, &[]).is_err());
        }
    }
}
