//! What is installed, and the repositories that are known. All of it is in the user's own
//! directory, or in the one for everyone. The system stays as it is.

use crate::files::{
    File, Result, exists, hash, is_recent, list, make_directory, move_to, new_name, read_text,
    remove, remove_all, replace,
};
use crate::web::MAX_LIST;
use alloc::{format, string::String, vec::Vec};
use hatpak_core::{
    About, BLOCK, CONTENTS, DEFAULTS, DIRECTORY, FOR_EVERYONE, HAD, Installed, LISTS, List, NEEDS,
    PROGRAMS, REMOTES, REMOVED, Remote, SHARE, SIGNATURE, Signed, UNFINISHED, VERSIONS, defaults,
    entry, header, is_name, to_hex, types,
};
use rt::start::Needs;
use signed::Statement;

const MAX_RECORD: u64 = 4096;
const MAX_ENTRY: u64 = 64 << 10;
const MAX_ICON: u64 = 1 << 20;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

pub struct Store {
    /// Without a slash at the end, like all paths here.
    root: String,
    /// See [`defaults`].
    defaults: String,
}

/// A `.hatpak` whose signature is good. Nothing else is known about it yet.
pub struct Package {
    file: File,
    pub name: String,
    title: String,
    pub number: u64,
    pub key: [u8; 32],
    /// Where the contents are in the file, and how long they are.
    start: u64,
    size: u64,
}

/// What a `.hatpak` says about itself, read without unpacking it.
pub struct Shown {
    about: String,
    /// Its entry for the menu, or nothing.
    pub entry: String,
    /// A PNG picture.
    pub icon: Option<Vec<u8>>,
    /// Whether it can open windows.
    pub has_window: bool,
}

/// One that is unpacked, but not where anything finds it.
pub struct Unpacked {
    directory: String,
    about: String,
    pub needs: String,
}

impl Package {
    pub fn open(path: &str) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.size()?;
        file.go_to(0)?;
        let bad = || format!("{path} isn't a .hatpak");
        let mut block = [0; BLOCK];
        let mut next = |name| {
            if size < 2 * BLOCK as u64 {
                return Err(bad());
            }
            file.read_exact(&mut block)?;
            header(&block, name).ok_or_else(bad)
        };
        let length = next(SIGNATURE)?;
        if length > MAX_RECORD {
            return Err(bad());
        }
        let mut text = alloc::vec![0; (length as usize).next_multiple_of(BLOCK)];
        file.read_exact(&mut text)?;
        text.truncate(length as usize);
        let contents = next(CONTENTS)?;
        let start = (2 * BLOCK) as u64 + length.next_multiple_of(BLOCK as u64);

        let text = String::from_utf8(text).map_err(|_| bad())?;
        let signed = Signed::parse(&text).filter(|signed| signed.rest.is_empty());
        let signed = signed.ok_or_else(bad)?;
        let about = signed::About::Program;
        let statement = Statement::signed_by(&signed.key, about, signed.statement);
        let statement = statement.map_err(|why| format!("{path}: {why}"))?;
        if contents > size - start.min(size) {
            return Err(format!("{path}: it's cut off"));
        }
        if file.hash(contents)? != statement.hash {
            return Err(format!("{path}: it's damaged, or someone changed it"));
        }
        let name = statement.title.split(' ').next().unwrap_or("");
        if !is_name(name) {
            return Err(bad());
        }
        Ok(Self {
            name: name.into(),
            title: statement.title.into(),
            number: statement.number,
            key: signed.key,
            start,
            size: contents,
            file,
        })
    }

    pub fn show(&self) -> Result<Shown> {
        let name = &self.name;
        self.file.go_to(self.start)?;
        let entry = format!("share/applications/{name}.desktop");
        let icon = format!("share/icons/{name}.png");
        let needs = format!("{NEEDS}/{name}.needs");
        let wanted = [
            ("about", MAX_RECORD),
            (&*entry, MAX_ENTRY),
            (&*icon, MAX_ICON),
            (&*needs, MAX_RECORD),
        ];
        let [about, entry, icon, needs] = crate::unpack::read_some(&self.file, self.size, wanted)?;
        let text = |bytes: Option<Vec<u8>>| bytes.and_then(|bytes| String::from_utf8(bytes).ok());
        let about = text(about).ok_or("there is no file `about` in it")?;
        self.check(&about)?;
        let needs = text(needs).unwrap_or_default();
        Ok(Shown {
            about,
            entry: text(entry).unwrap_or_default(),
            icon: icon.filter(|icon| icon.starts_with(PNG)),
            has_window: Needs::parse(&needs).is_ok_and(|needs| needs.window),
        })
    }

    /// Whether its file `about` makes sense, and is what someone signed.
    fn check(&self, about: &str) -> Result<()> {
        let about = About::parse(about).map_err(|why| format!("its file `about`: {why}"))?;
        match about.title() == self.title {
            true => Ok(()),
            false => Err("it isn't what its signature says".into()),
        }
    }
}

impl Shown {
    pub fn about(&self) -> About<'_> {
        About::parse(&self.about).expect("it was parsed before")
    }
}

impl Unpacked {
    pub fn about(&self) -> About<'_> {
        About::parse(&self.about).expect("it was parsed before")
    }
}

impl Store {
    /// The user's own.
    pub fn own(home: &str) -> Result<Self> {
        Self::make(format!("{home}/{DIRECTORY}"))
    }

    /// The same, only to read. It can be missing.
    pub fn look_at_own(home: &str) -> Self {
        Self::at(format!("{home}/{DIRECTORY}"))
    }

    /// The one for everyone, for the service that may write there.
    pub fn for_everyone() -> Result<Self> {
        Self::make(FOR_EVERYONE.into())
    }

    /// The same, only to read. It can be missing, and then there are no programs in it.
    pub fn look_at_everyones() -> Self {
        Self::at(FOR_EVERYONE.into())
    }

    fn at(root: String) -> Self {
        Self {
            root,
            // A system doesn't need to have any.
            defaults: read_text(DEFAULTS, MAX_ENTRY)
                .ok()
                .flatten()
                .unwrap_or_default(),
        }
    }

    fn make(root: String) -> Result<Self> {
        let store = Self::at(root);
        for name in [
            PROGRAMS, VERSIONS, REMOTES, REMOVED, LISTS, UNFINISHED, SHARE,
        ] {
            make_directory(&format!("{}/{name}", store.root))?;
        }
        for name in ["applications", "icons"] {
            make_directory(&format!("{}/{SHARE}/{name}", store.root))?;
        }
        Ok(store)
    }

    /// A path for something that isn't complete yet.
    pub fn unfinished(&self) -> Result<String> {
        Ok(format!("{}/{UNFINISHED}/{}", self.root, new_name()?))
    }

    /// Removes what a command left behind that was stopped. Another one can be at work right now,
    /// as two windows can install something at the same time.
    pub fn clean_up(&self) -> Result<()> {
        let place = format!("{}/{UNFINISHED}", self.root);
        for (name, is_directory) in list(&place)? {
            let path = format!("{place}/{name}");
            if is_recent(&path) {
                continue;
            }
            match is_directory {
                true => remove_all(&path)?,
                false => remove(&path)?,
            }
        }
        Ok(())
    }

    /// Only for the service when it starts, because nobody else writes there.
    pub fn start(&self) -> Result<()> {
        make_directory(&format!("{}/{HAD}", self.root))?;
        remove_all(&format!("{}/{UNFINISHED}", self.root))?;
        make_directory(&format!("{}/{UNFINISHED}", self.root))?;
        self.tidy()
    }

    /// Removes versions that nobody needs any more, except for the one before the newest. Only for
    /// the start of a session, because a program can run for days, and go on reading its files.
    pub fn tidy(&self) -> Result<()> {
        let versions = list(&format!("{}/{VERSIONS}", self.root))?;
        for (files, _) in &versions {
            let Some((name, number)) = number_of(files) else {
                continue;
            };
            let newer = versions.iter().filter_map(|(files, _)| number_of(files));
            let newer = newer.filter(|(other, newer)| *other == name && *newer > number);
            let path = format!("{}/{VERSIONS}/{files}", self.root);
            // Another command may be about to install a recent one.
            if (newer.count() > 1 || !exists(&self.program(name))) && !is_recent(&path) {
                remove_all(&path)?;
            }
        }
        Ok(())
    }

    /// Whether this one came by itself once, see [`hatpak_core::first`].
    pub fn had(&self, name: &str) -> bool {
        exists(&format!("{}/{HAD}/{name}", self.root))
    }

    pub fn remember(&self, name: &str) -> Result<()> {
        let path = format!("{}/{HAD}/{name}", self.root);
        replace(&path, b"", &self.unfinished()?)
    }

    fn program(&self, name: &str) -> String {
        format!("{}/{PROGRAMS}/{name}", self.root)
    }

    /// The text for an [`Installed`], if there is a program with this name.
    pub fn read(&self, name: &str) -> Result<Option<String>> {
        let text = read_text(&self.program(name), MAX_RECORD)?;
        match &text {
            Some(text) if Installed::parse(name, text).is_none() => Err(format!(
                "what is known about {name} is damaged. Remove and install it again"
            )),
            _ => Ok(text),
        }
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let all = list(&format!("{}/{PROGRAMS}", self.root))?.into_iter();
        Ok(all
            .map(|(name, _)| name)
            .filter(|name| is_name(name))
            .collect())
    }

    /// Unpacks it where nothing finds it, and checks that it makes sense.
    pub fn unpack(&self, package: &Package) -> Result<Unpacked> {
        let directory = self.unfinished()?;
        make_directory(&directory)?;
        let result = self.unpack_into(package, &directory);
        if result.is_err() {
            let _ = remove_all(&directory);
        }
        result
    }

    fn unpack_into(&self, package: &Package, directory: &str) -> Result<Unpacked> {
        let name = &package.name;
        package.file.go_to(package.start)?;
        crate::unpack::unpack(&package.file, package.size, directory)?;
        let text = read_text(&format!("{directory}/about"), MAX_RECORD)?;
        let text = text.ok_or("there is no file `about` in it")?;
        package.check(&text)?;
        if !exists(&format!("{directory}/bin/{name}")) {
            return Err(format!("there is no program bin/{name} in it"));
        }
        let needs = read_text(&format!("{directory}/{NEEDS}/{name}.needs"), MAX_RECORD)?;
        let needs = needs.unwrap_or_default();
        Needs::parse(&needs)
            .map_err(|line| format!("line {line} of {name}.needs makes no sense"))?;
        Ok(Unpacked {
            directory: directory.into(),
            about: text,
            needs,
        })
    }

    pub fn forget(&self, unpacked: &Unpacked) -> Result<()> {
        remove_all(&unpacked.directory)
    }

    /// Puts it in its place. From one moment to the next, the new version is there, or the old
    /// one still is. Old versions stay for programs that run, until [`tidy`](Self::tidy).
    pub fn install(&self, package: &Package, unpacked: &Unpacked) -> Result<()> {
        let about = unpacked.about();
        let name = about.name;
        let new = Installed {
            name,
            number: package.number,
            version: about.version,
            key: package.key,
            repository: about.repository,
        };
        let files = format!("{}/{VERSIONS}/{}", self.root, new.files());
        if exists(&files) {
            let now = self.read(name)?;
            let now = now.as_deref().and_then(|text| Installed::parse(name, text));
            if now.is_some_and(|now| now.key == new.key && now.number >= new.number) {
                // Another command did the same in the meantime.
                return self.forget(unpacked);
            }
            // From one that was stopped right before its last step.
            remove_all(&files)?;
        }
        move_to(&unpacked.directory, &files)?;
        replace(
            &self.program(name),
            new.text().as_bytes(),
            &self.unfinished()?,
        )?;
        self.show_in_menu(name, &files, &unpacked.needs)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        remove(&self.program(name))?;
        remove(&self.menu_entry(name))?;
        remove(&self.icon(name))?;
        self.list_types()?;
        self.remove_versions(name)
    }

    fn remove_versions(&self, name: &str) -> Result<()> {
        let place = format!("{}/{VERSIONS}", self.root);
        for (files, _) in list(&place)? {
            // A name can have dashes too, but the number has none.
            let is_own = files.rsplit_once('-').is_some_and(|(own, _)| own == name);
            if is_own {
                remove_all(&format!("{place}/{files}"))?;
            }
        }
        Ok(())
    }

    // No other program's entry has such a name, so this can't take the place of one.
    fn menu_entry(&self, name: &str) -> String {
        format!("{}/{SHARE}/applications/hatpak-{name}.desktop", self.root)
    }

    fn icon(&self, name: &str) -> String {
        format!("{}/{SHARE}/icons/{name}.png", self.root)
    }

    /// Menus can only start programs with a window.
    fn show_in_menu(&self, name: &str, files: &str, needs: &str) -> Result<()> {
        if !Needs::parse(needs).is_ok_and(|needs| needs.window) {
            remove(&self.icon(name))?;
            remove(&self.menu_entry(name))?;
            return self.list_types();
        }
        let own = format!("{files}/share/applications/{name}.desktop");
        let own = read_text(&own, MAX_ENTRY)?.unwrap_or_default();
        let icon = self.icon(name);
        let has_icon = self.copy_icon(&format!("{files}/share/icons/{name}.png"), &icon)?;
        if !has_icon {
            remove(&icon)?;
        }
        let text = entry(name, &own, has_icon.then_some(&icon));
        replace(&self.menu_entry(name), text.as_bytes(), &self.unfinished()?)?;
        self.list_types()
    }

    /// Says which of the programs in the menu open which files.
    fn list_types(&self) -> Result<()> {
        let place = format!("{}/{SHARE}/applications", self.root);
        let mut entries = Vec::new();
        for (name, _) in list(&place)? {
            if name.ends_with(".desktop") {
                let text = read_text(&format!("{place}/{name}"), MAX_ENTRY)?;
                entries.extend(text.map(|text| (name, text)));
            }
        }
        let text = types(entries.iter().map(|(name, text)| (&**name, &**text)));
        let path = format!("{place}/mimeinfo.cache");
        replace(&path, text.as_bytes(), &self.unfinished()?)
    }

    /// Whether there is one that can be used.
    fn copy_icon(&self, from: &str, to: &str) -> Result<bool> {
        if !exists(from) {
            return Ok(false);
        }
        let file = File::open(from)?;
        let size = file.size()?;
        if size > MAX_ICON {
            return Ok(false);
        }
        file.go_to(0)?;
        let mut picture = alloc::vec![0; size as usize];
        file.read_exact(&mut picture)?;
        if !picture.starts_with(PNG) {
            return Ok(false);
        }
        replace(to, &picture, &self.unfinished()?)?;
        Ok(true)
    }

    /// The path for a repository in one of these directories.
    fn about_remote(&self, place: &str, url: &str) -> String {
        let name = to_hex(&hash(url.as_bytes()));
        format!("{}/{place}/{name}", self.root)
    }

    fn remote(&self, url: &str) -> String {
        self.about_remote(REMOTES, url)
    }

    /// The repositories that came with the system, also those that the user removed.
    pub fn defaults(&self) -> Vec<Remote<'_>> {
        defaults(&self.defaults)
    }

    fn default(&self, url: &str) -> Option<Remote<'_>> {
        self.defaults().into_iter().find(|remote| remote.url == url)
    }

    /// Whether the user removed it, although it came with the system.
    pub fn is_removed(&self, url: &str) -> bool {
        exists(&self.about_remote(REMOVED, url))
    }

    /// The text for a [`Remote`], if this address is known. That's also so for one that was
    /// removed, because its key is still the right one.
    pub fn read_remote(&self, url: &str) -> Result<Option<String>> {
        let text = read_text(&self.remote(url), MAX_RECORD)?;
        match &text {
            // Going on would trust a new key.
            Some(text) if Remote::parse(text).is_none_or(|remote| remote.url != url) => {
                Err(format!("what is known about {url} is damaged"))
            }
            Some(_) => Ok(text),
            None => Ok(self.default(url).map(|remote| remote.text())),
        }
    }

    pub fn remotes(&self) -> Result<Vec<String>> {
        let place = format!("{}/{REMOTES}", self.root);
        let mut all = Vec::new();
        for (name, _) in list(&place)? {
            let text = read_text(&format!("{place}/{name}"), MAX_RECORD)?;
            all.extend(text.filter(|text| Remote::parse(text).is_some()));
        }
        // What the user has about the same one counts more, and so does another with its name.
        for mut remote in self.defaults() {
            let own =
                |is: &dyn Fn(Remote) -> bool| all.iter().filter_map(|t| Remote::parse(t)).any(is);
            if own(&|own| own.url == remote.url) || self.is_removed(remote.url) {
                continue;
            }
            if own(&|own| own.name == remote.name) {
                remote.name = remote.url;
            }
            all.push(remote.text());
        }
        all.sort();
        Ok(all)
    }

    pub fn save_remote(&self, remote: &Remote) -> Result<()> {
        let text = remote.text();
        replace(
            &self.remote(remote.url),
            text.as_bytes(),
            &self.unfinished()?,
        )?;
        remove(&self.about_remote(REMOVED, remote.url))
    }

    pub fn remove_remote(&self, url: &str) -> Result<()> {
        if self.default(url).is_some() {
            replace(&self.about_remote(REMOVED, url), b"", &self.unfinished()?)?;
        }
        remove(&self.about_remote(LISTS, url))?;
        remove(&self.remote(url))
    }

    /// The text for a [`List`] from the last time. It's empty if that list couldn't be had.
    pub fn read_list(&self, url: &str) -> Option<String> {
        let text = read_text(&self.about_remote(LISTS, url), MAX_LIST).ok()?;
        text.filter(|text| List::parse(text).is_some())
    }

    pub fn save_list(&self, url: &str, text: &str) -> Result<()> {
        let path = self.about_remote(LISTS, url);
        replace(&path, text.as_bytes(), &self.unfinished()?)
    }
}

/// The name of a program and the number of its version, from the name of the directory with its
/// files.
fn number_of(files: &str) -> Option<(&str, u64)> {
    let (name, number) = files.rsplit_once('-')?;
    Some((name, number.parse().ok()?))
}
