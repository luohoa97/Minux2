//! Installs programs for the user, from `.hatpak` files and from repositories with those.
//! `hatpak-core` explains both.
//!
//! This only puts files into the user's own directory. An installed program is still a
//! download: it starts with a window or the terminal and a directory of its own, and has to
//! ask for more, see `rt::permissions`. So installing one asks for no permissions, and this
//! command couldn't give any.
//!
//! There is no repository that everybody has. Each program can name its own, which gets added
//! together with it. The key that signed the first version has to sign all later ones, so a
//! repository can only update its own programs.

#![no_std]
#![no_main]

extern crate alloc;

mod files;
mod store;
mod unpack;
mod web;

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::ffi::{CStr, c_char, c_int, c_void};
use files::{Result, exists};
use hatpak_core::{Installed, Item, Remote, is_name, repository_url, to_hex};
use minux_libc::{
    internet::use_network,
    text::{self, Text},
};
use rt::{
    Endpoint,
    shell::NETWORK,
    start::{self, Needs, Network, Want, capability},
};
use store::{Package, Store};
use web::Fetched;

rt::entry!(main);

const HELP: &str = "usage:
hatpak install FILE.hatpak    installs a program from a file
hatpak install https://...    the same from the web
hatpak install NAME           the same from a repository that you added
hatpak update [NAME...]       gets new versions, of all programs or of these
hatpak remove NAME...         removes programs
hatpak list                   shows what is installed
hatpak find [WORD]            shows what your repositories have
hatpak remote                 shows your repositories
hatpak remote add https://... adds one
hatpak remote remove https://...
With -y, install doesn't ask.
";

/// For a program from an address that nothing says the size of.
const MAX_SIZE: u64 = 1 << 30;

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn read(file: c_int, to: *mut c_void, size: usize) -> isize;
}

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((results, problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    let words = start::page().arguments().skip(1);
    let mut words: Vec<_> = words.map(|word| word.to_str().unwrap_or("")).collect();
    let before = words.len();
    words.retain(|word| *word != "-y");
    let asks = words.len() == before;
    let result = Store::new(&home()).and_then(|store| {
        let command = Command {
            store,
            results,
            problems,
            asks,
        };
        command.run(&words)
    });
    match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(why) => {
            let _ = problems.print(format!("hatpak: {why}\n").as_bytes());
            1
        }
    }
}

fn home() -> String {
    // SAFETY: it's a C string, and so is the value, if there is one.
    unsafe {
        let home = getenv(c"HOME".as_ptr());
        if home.is_null() {
            return String::new();
        }
        CStr::from_ptr(home).to_string_lossy().into_owned()
    }
}

struct Command {
    store: Store,
    results: Text,
    problems: Text,
    asks: bool,
}

impl Command {
    /// Whether all of it worked.
    fn run(&self, words: &[&str]) -> Result<bool> {
        match words {
            ["install", what] => self.install(what),
            ["update", names @ ..] => self.update(names),
            ["remove", names @ ..] if !names.is_empty() => self.remove(names),
            ["list"] => self.list(),
            ["find"] => self.find(""),
            ["find", word] => self.find(word),
            ["remote" | "remotes"] | ["remote", "list"] => self.list_remotes(),
            ["remote", "add", url] => self.add_remote(url),
            ["remote", "remove", url] => self.remove_remote(url),
            [] | ["help" | "--help" | "-h"] => {
                self.say(HELP);
                Ok(true)
            }
            _ => {
                let _ = self.problems.print(HELP.as_bytes());
                Ok(false)
            }
        }
    }

    fn say(&self, text: &str) {
        // It has nothing to do if nobody reads that.
        let _ = self.results.print(text.as_bytes());
    }

    fn complain(&self, text: &str) {
        let _ = self.problems.print(format!("hatpak: {text}\n").as_bytes());
    }

    fn install(&self, what: &str) -> Result<bool> {
        self.store.clean_up()?;
        if what.starts_with("https://") {
            return self.download(what, MAX_SIZE, |package| self.install_new(package, what));
        }
        if what.contains("://") {
            return Err(format!("{what}: only addresses with https:// are safe"));
        }
        if what.contains('/') || what.ends_with(".hatpak") {
            return self.install_new(&Package::open(what)?, what);
        }
        if !is_name(what) {
            return Err(format!("{what:?} can't be the name of a program"));
        }
        let (all, _) = self.fetch_all()?;
        let found: Vec<_> = all
            .iter()
            .filter_map(|fetched| Some((fetched, *fetched.list().find(what)?)))
            .collect();
        match found[..] {
            [] => Err(format!("none of your repositories has {what}")),
            [(fetched, item)] => {
                let from = format!("{}/{}", fetched.url, item.file);
                self.download_item(fetched, &item, |package| self.install_new(package, &from))
            }
            _ => {
                self.complain(&format!("more than one repository has {what}. Choose one:"));
                for (fetched, item) in found {
                    self.say(&format!("hatpak install {}/{}\n", fetched.url, item.file));
                }
                Ok(false)
            }
        }
    }

    /// Installs a program that the user named. `from` is a file or an address.
    fn install_new(&self, package: &Package, from: &str) -> Result<bool> {
        let name = &package.name;
        let old = self.store.read(name)?;
        let old = old.as_deref().and_then(|text| Installed::parse(name, text));
        match old {
            Some(old) if !self.is_newer(&old, package)? => return Ok(true),
            None if exists(&format!("/usr/bin/{name}")) => {
                return Err(format!("{name} is a part of the system already"));
            }
            _ => {}
        }
        let unpacked = self.store.unpack(package)?;
        let result = (|| {
            let about = unpacked.about();
            let remote = match about.repository {
                Some(url) => self.store.read_remote(url)?,
                None => None,
            };
            let known = remote.as_deref().and_then(Remote::parse);
            if known.is_some_and(|known| known.key != package.key) {
                return Err(format!(
                    "it says that it's from {}, but someone else signed it",
                    about.repository.unwrap_or_default()
                ));
            }
            // Whoever installed it once already said yes to these people.
            if old.is_none() {
                let summary = match about.summary {
                    "" => String::new(),
                    summary => format!(": {summary}"),
                };
                self.say(&format!("{}{summary}\nFrom {from}\n", about.title()));
                self.say(&format!("Signed with the key {}\n", short(&package.key)));
                self.say(&match about.repository {
                    Some(url) => format!("Updates come from {url}\n"),
                    None => "It names no repository, so there won't be updates\n".into(),
                });
                let later = wants(&unpacked.needs);
                if !later.is_empty() {
                    self.say(&format!("It may ask you for {later}\n"));
                }
                if self.asks && !self.agrees() {
                    self.say("Installed nothing\n");
                    return Ok(false);
                }
            }
            if let (Some(url), None) = (about.repository, known) {
                self.store.save_remote(&Remote {
                    url,
                    key: package.key,
                    number: 0,
                    title: url,
                })?;
            }
            self.store.install(package, &unpacked)?;
            Ok(true)
        })();
        if !matches!(result, Ok(true)) {
            // It's gone already if the last step moved it.
            let _ = self.store.forget(&unpacked);
            return result;
        }
        let title = unpacked.about().title();
        self.say(&match old {
            Some(old) => format!("Updated {name} from {} to {title}\n", old.version),
            None => format!("Installed {title}. Type {name} to start it\n"),
        });
        Ok(true)
    }

    /// Whether this can replace what is installed. Nothing goes back to an older version,
    /// because that could have a hole that everybody knows by now.
    fn is_newer(&self, old: &Installed, package: &Package) -> Result<bool> {
        let name = old.name;
        if old.key != package.key {
            return Err(format!(
                "another program called {name} is installed, and someone else signed that one. \
                 To replace it: hatpak remove {name}"
            ));
        }
        if package.number < old.number {
            return Err(format!(
                "this {name} is older than version {}, which is installed",
                old.version
            ));
        }
        if package.number == old.number {
            self.say(&format!("{name} {} is installed already\n", old.version));
        }
        Ok(package.number > old.number)
    }

    fn agrees(&self) -> bool {
        self.say("Install it? [y/N] ");
        let mut line = [0; 64];
        // SAFETY: that's the size of the buffer.
        let count = unsafe { read(0, line.as_mut_ptr().cast(), line.len()) };
        let line = line.get(..count.max(0) as usize).unwrap_or(&[]);
        matches!(line.trim_ascii(), b"y" | b"Y" | b"yes")
    }

    /// Downloads a `.hatpak`, and calls `f` with it.
    fn download<R>(
        &self,
        url: &str,
        most: u64,
        f: impl FnOnce(&Package) -> Result<R>,
    ) -> Result<R> {
        self.say(&format!("Downloading {url}\n"));
        let path = self.store.unfinished()?;
        let result = web::get(url, &path, most)
            .and_then(|()| Package::open(&path).map_err(|why| why.replace(&path, url)))
            .and_then(|package| f(&package));
        let _ = files::remove(&path);
        result
    }

    /// The same for one from a repository, which has to be exactly what its list says.
    fn download_item<R>(
        &self,
        fetched: &Fetched,
        item: &Item,
        f: impl FnOnce(&Package) -> Result<R>,
    ) -> Result<R> {
        let url = format!("{}/{}", fetched.url, item.file);
        self.download(&url, item.size, |package| {
            let is_same = package.key == fetched.key
                && package.name == item.name
                && package.number == item.number;
            match is_same {
                true => f(package),
                false => Err(format!("{url}: it isn't what the repository's list says")),
            }
        })
    }

    /// The lists of all repositories, and whether all could be reached.
    fn fetch_all(&self) -> Result<(Vec<Fetched>, bool)> {
        let remotes = self.store.remotes()?;
        if remotes.is_empty() {
            return Err(
                "you have no repositories yet. A program can bring its own, or add one \
                        with: hatpak remote add https://..."
                    .into(),
            );
        }
        let mut all = Vec::new();
        let mut is_complete = true;
        for text in &remotes {
            let remote = Remote::parse(text).expect("the store checked it");
            match self.fetch(remote.url, Some(&remote)) {
                Ok(fetched) => all.push(fetched),
                Err(why) => {
                    self.complain(&why);
                    is_complete = false;
                }
            }
        }
        Ok((all, is_complete))
    }

    /// Gets a repository's list, and remembers how new it is.
    fn fetch(&self, url: &str, known: Option<&Remote>) -> Result<Fetched> {
        let fetched = web::fetch(url, known, &self.store.unfinished()?)?;
        if known.is_some_and(|known| *known != fetched.remote()) {
            self.store.save_remote(&fetched.remote())?;
        }
        Ok(fetched)
    }

    fn update(&self, names: &[&str]) -> Result<bool> {
        self.store.clean_up()?;
        let installed = self.store.names()?;
        if let Some(unknown) = names
            .iter()
            .find(|name| installed.iter().all(|other| other != *name))
        {
            return Err(format!("{unknown} isn't installed"));
        }
        let is_meant = |name: &&String| names.is_empty() || names.contains(&name.as_str());
        let mut fetched: Vec<(String, Option<Fetched>)> = Vec::new();
        let (mut is_complete, mut updates) = (true, 0);
        for name in installed.iter().filter(is_meant) {
            // A problem with one is none for the others.
            match self.update_one(name, &mut fetched) {
                Ok(true) => updates += 1,
                Ok(false) => {}
                Err(why) => {
                    is_complete = false;
                    if !why.is_empty() {
                        self.complain(&why);
                    }
                }
            }
        }
        if is_complete && updates == 0 {
            self.say("There is nothing new\n");
        }
        Ok(is_complete)
    }

    /// Whether there was a new version. An empty problem was reported before.
    fn update_one(&self, name: &str, all: &mut Vec<(String, Option<Fetched>)>) -> Result<bool> {
        let text = self.store.read(name)?.unwrap_or_default();
        let Some(old) = Installed::parse(name, &text) else {
            return Ok(false);
        };
        let Some(url) = old.repository else {
            return Ok(false);
        };
        if all.iter().all(|(other, _)| other != url) {
            let remote = self.store.read_remote(url)?;
            let remote = remote.as_deref().and_then(Remote::parse);
            // Even without that, only the same people can update their program.
            let known = remote.unwrap_or(Remote {
                url,
                key: old.key,
                number: 0,
                title: url,
            });
            let result = self.fetch(url, Some(&known));
            let result = result.map_err(|why| self.complain(&why)).ok();
            all.push((url.into(), result));
        }
        let found = all.iter().find(|(other, _)| other == url);
        let Some((_, Some(fetched))) = found else {
            return Err(String::new());
        };
        let list = fetched.list();
        let Some(item) = list.find(name).filter(|item| item.number > old.number) else {
            return Ok(false);
        };
        self.download_item(fetched, item, |package| {
            self.install_new(package, &fetched.url)
        })
    }

    fn remove(&self, names: &[&str]) -> Result<bool> {
        let installed = self.store.names()?;
        let mut worked = true;
        for name in names {
            if installed.iter().all(|other| other != name) {
                self.complain(&format!("{name} isn't installed"));
                worked = false;
                continue;
            }
            self.store.remove(name)?;
            self.say(&format!(
                "Removed {name}. What it saved stays in ~/Programs\n"
            ));
        }
        Ok(worked)
    }

    fn list(&self) -> Result<bool> {
        for name in self.store.names()? {
            match self.store.read(&name) {
                Ok(text) => {
                    let text = text.unwrap_or_default();
                    if let Some(installed) = Installed::parse(&name, &text) {
                        let from = installed.repository.unwrap_or("a file");
                        self.say(&format!("{name}\t{}\t{from}\n", installed.version));
                    }
                }
                Err(why) => self.complain(&why),
            }
        }
        Ok(true)
    }

    fn find(&self, word: &str) -> Result<bool> {
        let (all, is_complete) = self.fetch_all()?;
        let word = word.to_lowercase();
        for fetched in &all {
            for item in fetched.list().items {
                let is_meant =
                    item.name.contains(&word) || item.summary.to_lowercase().contains(&word);
                if is_meant {
                    let Item {
                        name,
                        version,
                        summary,
                        ..
                    } = item;
                    self.say(&format!("{name}\t{version}\t{summary}\t{}\n", fetched.url));
                }
            }
        }
        Ok(is_complete)
    }

    fn list_remotes(&self) -> Result<bool> {
        for text in self.store.remotes()? {
            if let Some(Remote {
                url, key, title, ..
            }) = Remote::parse(&text)
            {
                self.say(&format!("{url}\t{title}\t{}\n", short(&key)));
            }
        }
        Ok(true)
    }

    fn add_remote(&self, url: &str) -> Result<bool> {
        let url = repository_url(url)
            .ok_or_else(|| format!("{url}: a repository's address starts with https://"))?;
        let known = self.store.read_remote(url)?;
        let fetched = self.fetch(url, known.as_deref().and_then(Remote::parse).as_ref())?;
        self.store.save_remote(&fetched.remote())?;
        let count = fetched.list().items.len();
        self.say(&format!(
            "Added {} from {url}, with {count} program{}\nSigned with the key {}\n",
            fetched.title,
            if count == 1 { "" } else { "s" },
            short(&fetched.key)
        ));
        Ok(true)
    }

    fn remove_remote(&self, url: &str) -> Result<bool> {
        let url = repository_url(url).unwrap_or(url);
        if self.store.read_remote(url).is_ok_and(|text| text.is_none()) {
            return Err(format!("{url} isn't one of your repositories"));
        }
        for name in self.store.names()? {
            let text = self.store.read(&name)?.unwrap_or_default();
            if Installed::parse(&name, &text).is_some_and(|i| i.repository == Some(url)) {
                return Err(format!(
                    "{name} gets its updates from there. First: hatpak remove {name}"
                ));
            }
        }
        self.store.remove_remote(url)?;
        self.say(&format!("Removed {url}\n"));
        Ok(true)
    }
}

/// Enough of a key to compare two by eye.
fn short(key: &[u8; 32]) -> String {
    let digits = to_hex(&key[..8]);
    let parts: Vec<_> = digits
        .as_bytes()
        .chunks(4)
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect();
    parts.join(" ")
}

/// What a program can ask the user for later, in a few words.
fn wants(needs: &str) -> String {
    let Ok(needs) = Needs::parse(needs) else {
        return String::new();
    };
    let needs = needs.for_download();
    let words = needs.wants().map(|want| match want {
        Want::Network(Network::Internet) => "the internet".into(),
        Want::Network(_) => "the hosts in its arguments".into(),
        Want::Directory(path) => format!("~/{path}"),
    });
    words.collect::<Vec<_>>().join(", ")
}
