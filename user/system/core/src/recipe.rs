//! What the command `system` tells the service to make a new version from. All its files are
//! in the store by then.
//!
//! ```text
//! minux recipe 1
//! options argument=21
//! image ghcr.io/someone/example:latest
//! digest sha256:9f86…
//! file 3d24… 1234 kernel
//! file 77ab… 5678 init
//! signature
//! minux version
//! …
//! ```
//!
//! Before the signature there can be a line `trust` with a key, if the user just agreed to
//! trust that one. The service doesn't believe any of this. It computes the hash of the
//! version from the files, and the signature has to be for that.

use core::fmt::{self, Write};
use store::File;

const START: &str = "minux recipe 1\n";
const END: &str = "signature\n";

/// More than the kernel takes from the bootloader.
pub const MAX_FILES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe<'a> {
    pub options: &'a str,
    pub image: &'a str,
    pub digest: &'a str,
    pub trust: Option<signed::Key>,
    pub signature: &'a str,
    files: &'a str,
}

impl<'a> Recipe<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let rest = text.strip_prefix(START)?;
        let (options, rest) = line(rest, "options")?;
        let (image, rest) = line(rest, "image")?;
        let (digest, mut rest) = line(rest, "digest")?;
        let mut trust = None;
        if let Some((key, more)) = line(rest, "trust") {
            trust = Some(signed::from_hex(key)?);
            rest = more;
        }
        let files = rest;
        let mut count = 0;
        while let Some((file, more)) = line(rest, "file") {
            parse_file(file)?;
            count += 1;
            rest = more;
        }
        let fits = (1..=MAX_FILES).contains(&count) && is_image(image) && is_digest(digest);
        let signature = rest.strip_prefix(END)?;
        fits.then_some(Self {
            options,
            image,
            digest,
            trust,
            signature,
            files: &files[..files.len() - rest.len()],
        })
    }

    /// The files with their names, in the order that counts for the hash.
    pub fn files(&self) -> impl Iterator<Item = (&'a str, File)> + Clone + use<'a> {
        let lines = self.files.lines();
        lines.filter_map(|line| parse_file(line.strip_prefix("file ")?))
    }
}

fn line<'a>(text: &'a str, word: &str) -> Option<(&'a str, &'a str)> {
    let (line, rest) = text.split_once('\n')?;
    match line.strip_prefix(word)? {
        "" => Some(("", rest)),
        value => Some((value.strip_prefix(' ')?, rest)),
    }
}

fn parse_file(text: &str) -> Option<(&str, File)> {
    let mut parts = text.splitn(3, ' ');
    let hash = signed::from_hex(parts.next()?)?;
    let size = parts.next()?.parse().ok()?;
    // The bootloader's file system can't have larger ones.
    let fits = |size: &u64| *size < 1 << 32;
    let size = Some(size).filter(fits)?;
    Some((parts.next()?, File { hash, size }))
}

pub fn write<'a>(
    to: &mut impl Write,
    options: &str,
    (image, digest): (&str, &str),
    trust: Option<signed::Key>,
    files: impl Iterator<Item = (&'a str, File)>,
    signature: &str,
) -> fmt::Result {
    write!(
        to,
        "{START}options {options}\nimage {image}\ndigest {digest}\n"
    )?;
    if let Some(key) = trust {
        writeln!(to, "trust {}", crate::Hex(&key))?;
    }
    for (name, File { hash, size }) in files {
        writeln!(to, "file {} {size} {name}", crate::Hex(&hash))?;
    }
    write!(to, "{END}{signature}")
}

/// Whether this can name an image: a registry, a path there, and maybe a tag or digest.
pub fn is_image(text: &str) -> bool {
    let fits = |c: u8| c.is_ascii_alphanumeric() || b"._-/:@".contains(&c);
    text.len() <= 256 && text.contains('/') && text.bytes().all(fits)
}

pub fn is_digest(text: &str) -> bool {
    let digits = text.strip_prefix("sha256:");
    digits.is_some_and(|digits| signed::from_hex::<32>(digits).is_some())
}

/// Reads [`ORIGIN`](crate::ORIGIN): the image and its digest.
pub fn parse_origin(text: &str) -> Option<(&str, &str)> {
    let (image, rest) = line(text, "image")?;
    let (digest, _) = line(rest, "digest")?;
    (is_image(image) && is_digest(digest)).then_some((image, digest))
}
