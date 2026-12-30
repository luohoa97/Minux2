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
use commands::{Hatpak, HatpakAction, RemoteAction};
use core::ffi::{CStr, c_char, c_int, c_void};
use files::{Result, exists};
use hatpak_core::{
    About, Installed, Item, List, Remote, entry, is_name, name_for, repository_url, to_hex,
};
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

/// For a program from an address that nothing says the size of.
const MAX_SIZE: u64 = 1 << 30;
/// How many seconds something may take that nobody asked for.
const SHORT: u32 = 3;

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn read(file: c_int, to: *mut c_void, size: usize) -> isize;
}

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((mut results, mut problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    let words = start::page().arguments().skip(1).map(CStr::to_bytes);
    let action = match commands::read(words, &mut results, &mut problems) {
        Ok(Hatpak { action }) => action,
        Err(code) => return code,
    };
    let result = Store::new(&home()).and_then(|store| {
        let command = Command {
            store,
            results,
            problems,
            asks: !matches!(action, HatpakAction::Install { yes: true, .. }),
        };
        command.run(&action)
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
    fn run(&self, action: &HatpakAction) -> Result<bool> {
        match action {
            HatpakAction::Install {
                what,
                program: Some(program),
                ..
            } => self.install_from(what, program),
            HatpakAction::Install { what, .. } => self.install(what),
            HatpakAction::Show { icon: true, file } => self.show_icon(file),
            HatpakAction::Show { icon: false, file } => self.show(file),
            HatpakAction::Update { names } => self.update(names.as_slice()),
            HatpakAction::Remove { names } => self.remove(names.as_slice()),
            HatpakAction::List => self.list(),
            HatpakAction::Find { word, from, saved } => {
                self.find(word.unwrap_or_default(), *from, *saved)
            }
            HatpakAction::Remote {
                action: None | Some(RemoteAction::List),
            } => self.list_remotes(),
            HatpakAction::Remote {
                action: Some(RemoteAction::Add { name, address }),
            } => self.add_remote(name, address),
            HatpakAction::Remote {
                action: Some(RemoteAction::Remove { name }),
            } => self.remove_remote(name),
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
        let answer = match what {
            "redox" => "no\n",
            "systemd" => "we talked about this\n",
            _ => "",
        };
        if !answer.is_empty() {
            self.say(answer);
            return Ok(false);
        }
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
            [(fetched, item)] => self.install_item(fetched, &item),
            _ => {
                self.complain(&format!("more than one repository has {what}. Choose one:"));
                for (fetched, item) in found {
                    self.say(&format!("hatpak install {} {}\n", fetched.name, item.name));
                }
                Ok(false)
            }
        }
    }

    /// Installs a program from this repository, and doesn't ask the others.
    fn install_from(&self, repository: &str, program: &str) -> Result<bool> {
        self.store.clean_up()?;
        let text = self
            .find_remote(repository)?
            .ok_or_else(|| missing(repository))?;
        let remote = Remote::parse(&text).expect("the store checked it");
        let fetched = self.fetch(remote.url, Some(&remote), 0)?;
        let list = fetched.list();
        let item = list
            .find(program)
            .ok_or_else(|| format!("{repository} has no {program}"))?;
        self.install_item(&fetched, item)
    }

    fn install_item(&self, fetched: &Fetched, item: &Item) -> Result<bool> {
        // The file has to be what the list says, so there's no need to have it for this.
        if self.is_installed(item.name, &fetched.key, item.number)? {
            return Ok(true);
        }
        let from = item.url(&fetched.url);
        self.download_item(fetched, item, |package| self.install_new(package, &from))
    }

    /// The repository with this name or address. One that came with the system can always be
    /// called what it's called there, also if the user had it before under another name.
    fn find_remote(&self, word: &str) -> Result<Option<String>> {
        let all = self.store.remotes()?;
        let find = |word: &str| {
            let is_it = |text: &&String| Remote::parse(text).is_some_and(|r| r.is_called(word));
            all.iter().find(is_it).cloned()
        };
        Ok(find(word).or_else(|| {
            let mut defaults = self.store.defaults().into_iter();
            find(defaults.find(|remote| remote.name == word)?.url)
        }))
    }

    /// Installs a program that the user named. `from` is a file or an address.
    fn install_new(&self, package: &Package, from: &str) -> Result<bool> {
        let name = &package.name;
        if self.is_installed(name, &package.key, package.number)? {
            return Ok(true);
        }
        let old = self.replaced_by(name, &package.key, package.number)?;
        let old = old.as_deref().and_then(|text| Installed::parse(name, text));
        let unpacked = self.store.unpack(package)?;
        let result = (|| {
            let about = unpacked.about();
            let is_known = self.knows_origin(package, &about)?;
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
            if let (Some(url), false) = (about.repository, is_known) {
                let all = self.store.remotes()?;
                let is_taken = |name: &str| {
                    all.iter()
                        .any(|text| Remote::parse(text).unwrap().name == name)
                };
                let mut defaults = self.store.defaults().into_iter();
                let name = defaults.find(|remote| remote.url == url && !is_taken(remote.name));
                let name =
                    name.map_or_else(|| name_for(url, is_taken), |remote| remote.name.into());
                self.store.save_remote(&Remote {
                    name: &name,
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

    /// Whether exactly this version is installed, and then it says so. Fails if it can't be
    /// installed.
    fn is_installed(&self, name: &str, key: &[u8; 32], number: u64) -> Result<bool> {
        let old = self.replaced_by(name, key, number)?;
        let old = old.as_deref().and_then(|text| Installed::parse(name, text));
        let same = old.filter(|old| old.number == number);
        if let Some(old) = &same {
            self.say(&format!("{name} {} is installed already\n", old.version));
        }
        Ok(same.is_some())
    }

    /// What is known about the installed program that this would replace, if there is one. It can
    /// be the same version. Nothing goes back to an older version, because that could have a
    /// hole that everybody knows by now.
    fn replaced_by(&self, name: &str, key: &[u8; 32], number: u64) -> Result<Option<String>> {
        let text = self.store.read(name)?;
        let Some(old) = text
            .as_deref()
            .and_then(|text| Installed::parse(name, text))
        else {
            return match exists(&format!("/usr/bin/{name}")) {
                true => Err(format!("{name} is a part of the system already")),
                false => Ok(None),
            };
        };
        if old.key != *key {
            return Err(format!(
                "another program called {name} is installed, and someone else signed that one. \
                 To replace it: hatpak remove {name}"
            ));
        }
        if number < old.number {
            return Err(format!(
                "this {name} is older than version {}, which is installed",
                old.version
            ));
        }
        Ok(text)
    }

    /// Whether it's from a repository that the user has. If not, it can only say where it's from.
    /// Fails if it says that about someone else's.
    fn knows_origin(&self, package: &Package, about: &About) -> Result<bool> {
        let Some(url) = about.repository else {
            return Ok(false);
        };
        let remote = self.store.read_remote(url)?;
        let Some(known) = remote.as_deref().and_then(Remote::parse) else {
            return Ok(false);
        };
        if known.key != package.key {
            return Err(format!(
                "it says that it's from {url}, but someone else signed it"
            ));
        }
        Ok(!self.store.is_removed(url))
    }

    /// Says what someone wants to know before installing it. `install-hatpak` reads this too.
    /// Fails for the same reasons as installing it would.
    fn show(&self, path: &str) -> Result<bool> {
        let package = Package::open(path)?;
        let shown = package.show()?;
        let about = shown.about();
        let old = self.replaced_by(&package.name, &package.key, package.number)?;
        let old = old.as_deref();
        let old = old.and_then(|text| Installed::parse(&package.name, text));
        let is_known = self.knows_origin(&package, &about)?;
        let state = match old {
            None => "new".into(),
            Some(old) if old.number == package.number => "installed".into(),
            Some(old) => format!("update from {}", old.version),
        };
        let entry = entry(about.name, &shown.entry, None);
        let title = entry.lines().find_map(|line| line.strip_prefix("Name="));
        let origin = match is_known {
            true => "repository",
            // Nobody checked that.
            false => "claims",
        };
        for (what, value) in [
            ("name", about.name),
            ("title", title.unwrap_or(about.name)),
            ("version", about.version),
            ("summary", about.summary),
            ("key", &short(&package.key)),
            (origin, about.repository.unwrap_or_default()),
            ("state", &state),
            (
                "opens",
                if shown.has_window {
                    "windows"
                } else {
                    "in a terminal"
                },
            ),
        ] {
            if !value.is_empty() {
                self.say(&format!("{what}\t{value}\n"));
            }
        }
        Ok(true)
    }

    fn show_icon(&self, path: &str) -> Result<bool> {
        let shown = Package::open(path)?.show()?;
        let icon = shown.icon.ok_or_else(|| format!("{path} has no icon"))?;
        Ok(self.results.print(&icon).is_ok())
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
        let result = web::get(url, &path, most, 0)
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
        let url = item.url(&fetched.url);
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
            return Err(NO_REPOSITORIES.into());
        }
        let mut all = Vec::new();
        let mut is_complete = true;
        for text in &remotes {
            let remote = Remote::parse(text).expect("the store checked it");
            match self.fetch(remote.url, Some(&remote), 0) {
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
    /// The list gets saved for `find --saved`. This gives up after so many seconds, but never with
    /// 0.
    fn fetch(&self, url: &str, known: Option<&Remote>, seconds: u32) -> Result<Fetched> {
        let fetched = web::fetch(url, known, &self.store.unfinished()?, seconds)?;
        self.store.save_list(url, fetched.text())?;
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
        if names.is_empty() {
            // The others have no updates, but maybe new programs for `find --saved`.
            for text in self.store.remotes()? {
                let remote = Remote::parse(&text).expect("the store checked it");
                if fetched.iter().all(|(url, _)| url != remote.url) {
                    let _ = self.fetch(remote.url, Some(&remote), SHORT);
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
                name: url,
                url,
                key: old.key,
                number: 0,
                title: url,
            });
            let result = self.fetch(url, Some(&known), 0);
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

    /// Shows programs with this word, from one repository or from all.
    fn find(&self, word: &str, from: Option<&str>, saved: bool) -> Result<bool> {
        let mut remotes = self.store.remotes()?;
        if let Some(from) = from {
            let one = self.find_remote(from)?;
            remotes = one.map(|one| [one].into()).ok_or_else(|| missing(from))?;
        }
        if remotes.is_empty() && !saved {
            return Err(NO_REPOSITORIES.into());
        }
        let word = word.to_lowercase();
        let mut is_complete = true;
        for text in &remotes {
            let remote = Remote::parse(text).expect("the store checked it");
            let list = match self.store.read_list(remote.url).filter(|_| saved) {
                Some(list) => list,
                None => {
                    let seconds = if saved { SHORT } else { 0 };
                    match self.fetch(remote.url, Some(&remote), seconds) {
                        Ok(fetched) => fetched.text().into(),
                        Err(why) => {
                            self.complain(&why);
                            is_complete = false;
                            if saved {
                                // So that Tab waits only once for one that can't be reached.
                                self.store.save_list(remote.url, "")?;
                            }
                            continue;
                        }
                    }
                }
            };
            let items = List::parse(&list).map(|list| list.items);
            for item in items.unwrap_or_default() {
                let Item {
                    name,
                    version,
                    summary,
                    ..
                } = item;
                if name.contains(&word) || summary.to_lowercase().contains(&word) {
                    self.say(&format!("{name}\t{version}\t{summary}\t{}\n", remote.name));
                }
            }
        }
        Ok(is_complete)
    }

    fn list_remotes(&self) -> Result<bool> {
        for text in self.store.remotes()? {
            if let Some(Remote {
                name,
                url,
                key,
                title,
                ..
            }) = Remote::parse(&text)
            {
                self.say(&format!("{name}\t{url}\t{title}\t{}\n", short(&key)));
            }
        }
        Ok(true)
    }

    fn add_remote(&self, name: &str, url: &str) -> Result<bool> {
        if !is_name(name) {
            return Err(format!(
                "{name:?} can't be a repository's name. Use small letters, digits, - and ."
            ));
        }
        let url = repository_url(url)
            .ok_or_else(|| format!("{url}: a repository's address starts with https://"))?;
        let all = self.store.remotes()?;
        let mut all = all.iter().filter_map(|text| Remote::parse(text));
        if let Some(other) = all.find(|other| other.name == name && other.url != url) {
            return Err(format!("you call {} {name} already", other.url));
        }
        let known = self.store.read_remote(url)?;
        let mut fetched = self.fetch(url, known.as_deref().and_then(Remote::parse).as_ref(), 0)?;
        fetched.name = name.into();
        self.store.save_remote(&fetched.remote())?;
        let count = fetched.list().items.len();
        self.say(&format!(
            "Added {name}: {} from {url}, with {count} program{}\nSigned with the key {}\n",
            fetched.title,
            if count == 1 { "" } else { "s" },
            short(&fetched.key)
        ));
        Ok(true)
    }

    fn remove_remote(&self, word: &str) -> Result<bool> {
        let found = self.find_remote(word)?;
        // One that is damaged only has its address.
        let url = match found.as_deref().and_then(Remote::parse) {
            Some(remote) => remote.url,
            None => repository_url(word)
                .filter(|url| self.store.read_remote(url).is_err())
                .ok_or_else(|| format!("{word} isn't one of your repositories"))?,
        };
        for name in self.store.names()? {
            let text = self.store.read(&name)?.unwrap_or_default();
            if Installed::parse(&name, &text).is_some_and(|i| i.repository == Some(url)) {
                return Err(format!(
                    "{name} gets its updates from there. First: hatpak remove {name}"
                ));
            }
        }
        self.store.remove_remote(url)?;
        self.say(&format!("Removed {word}\n"));
        Ok(true)
    }
}

const NO_REPOSITORIES: &str = "you have no repositories. A program can bring its own, or add one \
    with: hatpak remote add NAME https://...";

fn missing(repository: &str) -> String {
    format!(
        "you have no repository called {repository}. To add one: \
         hatpak remote add {repository} https://..."
    )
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
        Want::Gpu => "the graphics card".into(),
    });
    words.collect::<Vec<_>>().join(", ")
}
