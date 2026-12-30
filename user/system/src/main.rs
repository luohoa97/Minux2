//! Changes the version of the system that starts next: to a newer one, to that of another
//! distro, or back to the one from before.
//!
//! Versions are ordinary container images, so any registry can have them. This gets one,
//! unpacks it, and hands the files to the service `updates`. It's the service that checks the
//! signature, and that writes to the disk. This program could do nothing worse than waste
//! space there, whatever a registry sends.
//!
//! The running version stays as it is, and in the boot menu, so there is always a way back.

#![no_std]
#![no_main]

extern crate alloc;

mod service;
mod unpack;
mod web;

use alloc::{format, string::String};
use commands::{System, SystemAction};
use core::ffi::{CStr, c_int, c_void};
use minux_libc::{
    internet::use_network,
    text::{self, Text},
};
use rt::{
    Endpoint,
    shell::NETWORK,
    start::{self, capability},
};
use service::{Service, Status, Version};
use system_core::{Hex, recipe};
use system_image::{
    archive,
    distro::{Contents, Distro, mode_options, usr_list, version_files},
    layers::Stack,
    registry::{Manifest, Reference},
};
use unpack::{Item, unpack};
use web::{Result, Web};

rt::entry!(main);

unsafe extern "C" {
    fn read(file: c_int, to: *mut c_void, size: usize) -> isize;
    fn isatty(file: c_int) -> c_int;
}

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((mut results, mut problems)) = (unsafe { text::start() }) else {
        return 2;
    };
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    let output = results;
    let words = || start::page().arguments().skip(1).map(CStr::to_bytes);
    // Without a command, it says which ones there are.
    let help = words().next().is_none().then_some(&b"--help"[..]);
    let words = words().chain(help);
    commands::run(words, &mut results, &mut problems, |system: System| {
        let mut command = Command {
            service: Service::new()?,
            results: output,
        };
        match system.action {
            SystemAction::Status => command.status(),
            SystemAction::Update => command.update(),
            SystemAction::Rollback => command.roll_back(),
            SystemAction::Switch { image, yes } => command.switch(image, yes),
        }
    })
}

struct Command {
    service: Service,
    results: Text,
}

impl Command {
    fn say(&self, text: &str) {
        // It has nothing to do if nobody reads that.
        let _ = self.results.print(text.as_bytes());
    }

    fn status(&self) -> Result<()> {
        let status = self.service.status()?;
        for (i, version) in status.versions.iter().enumerate() {
            let note = match (version.id == status.running, i) {
                (true, 0) => "runs now",
                (true, _) => "runs now, but not after a restart",
                (false, 0) => "starts next",
                _ => "installed",
            };
            self.say(&format!("{}: {note}\n", version.title));
            if let Some(image) = &version.image {
                self.say(&format!("    {image}\n"));
            }
        }
        if let Some(key) = &status.trusts {
            self.say(&format!(
                "Updates have to be signed with the key {}\n",
                short(key)
            ));
        }
        Ok(())
    }

    fn roll_back(&self) -> Result<()> {
        let id = self.service.choose(None)?;
        let status = self.service.status()?;
        let version = status.versions.iter().find(|version| version.id == id);
        let title = version.map_or("The version from before", |version| &version.title);
        self.say(&format!("{title} starts next. For that: reboot\n"));
        Ok(())
    }

    fn update(&mut self) -> Result<()> {
        let status = self.service.status()?;
        let image = status.versions.first().and_then(|next| next.image.as_ref());
        let image = image.ok_or(
            "this version doesn't say where newer ones are. Name an image once: \
             system switch ghcr.io/someone/example",
        )?;
        // Someone chose exactly that one, and there will never be another with its digest.
        let image = Reference::parse(image)?;
        if image.digest().is_some() {
            return Err(format!("{image} is only ever this one version"));
        }
        self.install(&image, &status, false)
    }

    fn switch(&mut self, image: &str, yes: bool) -> Result<()> {
        let status = self.service.status()?;
        self.install(&Reference::parse(image)?, &status, yes)
    }

    fn install(&mut self, image: &Reference, status: &Status, yes: bool) -> Result<()> {
        self.say(&format!("Looking at {image}\n"));
        let mut web = Web::default();
        let (digest, manifest) = web.manifest(image)?;
        let name = format!("{image}");
        let is_that = |version: &Version| {
            version.digest.as_ref() == Some(&digest) && version.image.as_ref() == Some(&name)
        };
        match status.versions.iter().position(is_that) {
            Some(0) => {
                self.say("There is nothing new\n");
                return Ok(());
            }
            Some(i) => {
                let version = &status.versions[i];
                self.service.choose(Some(&version.id))?;
                self.say(&format!(
                    "{} was installed already, and starts next. For that: reboot\n",
                    version.title
                ));
                return Ok(());
            }
            None => {}
        }
        let Manifest::Layers(layers) = manifest else {
            return Err("the image's manifest makes no sense".into());
        };

        self.service.begin()?;
        let total: u64 = layers.iter().map(|layer| layer.size).sum();
        let mut progress = Progress::new(self.results, total);
        let mut stack = Stack::<Item>::default();
        for layer in &layers {
            stack.next_layer();
            let result = web.layer(image, layer).and_then(|mut download| {
                let progress = &mut |size| progress.add(size);
                unpack(&mut download, &self.service, &mut stack, progress)
            });
            if result.is_err() {
                progress.finish();
            }
            result?;
        }
        progress.finish();

        let distro = Distro::from_tree(&stack.finish())?;
        let signature = distro.signature.as_deref().ok_or(
            "nobody signed this image, so it can't get in. \
             The README of Minux says how to sign one",
        )?;
        let mut trust = None;
        if status.trusts.is_none() {
            let key = distro.key.ok_or("the image doesn't say who signs it")?;
            if !yes && !self.agrees(&key) {
                self.say("Installed nothing\n");
                return Ok(());
            }
            trust = Some(key);
        }
        let name = distro.name();
        let options = mode_options(&distro.mode)?;
        let archive = archive::pack(&distro.rest, Item::bytes)?;
        let archive = Item::new(&self.service, &archive)?;
        let list = usr_list(&distro.usr, |item: &Item| item.file)?;
        let list = Item::new(&self.service, list.as_bytes())?;
        let own = |contents: Option<&[u8]>| {
            let item = contents.map(|contents| Item::new(&self.service, contents));
            item.transpose()
        };
        let key = own(distro.key.as_ref().map(<[u8; 32]>::as_slice))?;
        let source = own(distro.image.as_deref().map(str::as_bytes))?;
        let files = version_files(distro.boot, archive, list, key, source);
        let files = files.iter().map(|(name, item)| (&**name, item.file));
        let mut text = String::new();
        let origin = (&*format!("{image}"), &*digest);
        recipe::write(&mut text, options, origin, trust, files, signature)
            .map_err(|_| "out of memory")?;
        self.service.commit(&text)?;
        self.say(&format!("{name} is installed. To start it: reboot\n"));
        Ok(())
    }

    /// The first time, there is nothing to compare the key with.
    fn agrees(&self, key: &[u8]) -> bool {
        self.say(&format!(
            "This image is signed with the key {}\n\
             From now on, only versions with the same key can be installed.\n\
             Trust it? [y/N] ",
            short(&format!("{}", Hex(key)))
        ));
        let mut line = [0; 64];
        // SAFETY: that's the size of the buffer.
        let count = unsafe { read(0, line.as_mut_ptr().cast(), line.len()) };
        let line = line.get(..count.max(0) as usize).unwrap_or(&[]);
        matches!(line.trim_ascii(), b"y" | b"Y" | b"yes")
    }
}

/// Enough of a key to compare two by eye.
fn short(digits: &str) -> String {
    let parts = digits.as_bytes().chunks(4).take(4);
    let parts = parts.map(|part| str::from_utf8(part).unwrap_or_default());
    parts.collect::<alloc::vec::Vec<_>>().join(" ")
}

/// Shows how much came already, if someone watches.
struct Progress {
    results: Text,
    is_shown: bool,
    total: u64,
    done: u64,
    shown: u64,
}

const MEGABYTE: u64 = 1_000_000;

impl Progress {
    fn new(results: Text, total: u64) -> Self {
        // SAFETY: this only looks at a number.
        let is_shown = unsafe { isatty(1) } == 1;
        let new = Self {
            results,
            is_shown,
            total,
            done: 0,
            shown: 0,
        };
        new.show();
        new
    }

    fn show(&self) {
        if self.is_shown {
            let [done, total] = [self.done, self.total].map(|size| size.div_ceil(MEGABYTE));
            let text = format!("\rDownloading {done} of {total} MB");
            let _ = self.results.print(text.as_bytes());
        }
    }

    fn add(&mut self, size: usize) {
        self.done += size as u64;
        if self.done >= self.shown + MEGABYTE {
            self.shown = self.done;
            self.show();
        }
    }

    fn finish(&self) {
        self.show();
        if self.is_shown {
            let _ = self.results.print(b"\n");
        }
    }
}
