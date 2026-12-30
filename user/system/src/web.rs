//! Gets images from a registry.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    ffi::{CStr, c_char, c_long},
    ptr::{NonNull, null},
};
use curl as _;
use rt::start;
use sha2::{Digest, Sha256};
use system_core::Hex;
use system_image::registry::{
    ACCEPT, Layer, MAX_MANIFEST, Manifest, Reference, parse_token, token_address,
};

pub type Result<T> = core::result::Result<T, String>;

/// What a system trusts besides the usual ones.
const CERTIFICATES: &CStr = c"/etc/certificates";
const MAX_TOKEN: usize = 64 << 10;

#[repr(C)]
struct Raw {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn system_open(
        url: *const c_char,
        accept: *const c_char,
        token: *const c_char,
        certificates: *const c_char,
    ) -> *mut Raw;
    fn system_next(download: *mut Raw, data: *mut *const u8) -> c_long;
    fn system_status(download: *const Raw) -> c_long;
    fn system_challenge(download: *const Raw) -> *const c_char;
    fn system_why(download: *const Raw) -> *const c_char;
    fn system_close(download: *mut Raw);
}

/// Something that is on its way.
struct Download {
    raw: NonNull<Raw>,
    url: String,
}

impl Download {
    /// Nothing happens before someone wants the first part.
    fn new(url: &str, accept: Option<&str>, token: Option<&str>) -> Result<Self> {
        let c = |text: &str| format!("{text}\0");
        let address = c(url);
        let accept = accept.map(c);
        let token = token.map(|token| format!("Authorization: Bearer {token}\0"));
        let pointer = |text: &Option<String>| text.as_ref().map_or(null(), |text| text.as_ptr());
        // It knows the others by itself.
        let has_more = start::page()
            .capabilities()
            .any(|(name, _)| CERTIFICATES.to_str() == Ok(name));
        let certificates = match has_more {
            true => CERTIFICATES.as_ptr(),
            false => null(),
        };
        // SAFETY: these are C strings or null, and curl copies them.
        let raw = unsafe {
            system_open(
                address.as_ptr().cast(),
                pointer(&accept).cast(),
                pointer(&token).cast(),
                certificates,
            )
        };
        Ok(Self {
            raw: NonNull::new(raw).ok_or("out of memory")?,
            url: url.to_string(),
        })
    }

    /// The next part, or an empty one at the end.
    fn next(&mut self) -> Result<&[u8]> {
        let mut data = null();
        // SAFETY: it's open. The data stays until the next call, which needs `self` too.
        unsafe {
            match usize::try_from(system_next(self.raw.as_ptr(), &mut data)) {
                Ok(count) => Ok(core::slice::from_raw_parts(data, count)),
                Err(_) => {
                    let why = CStr::from_ptr(system_why(self.raw.as_ptr()));
                    Err(format!("{}: {}", self.url, why.to_string_lossy()))
                }
            }
        }
    }

    /// After the first part.
    fn status(&self) -> c_long {
        // SAFETY: it's open.
        unsafe { system_status(self.raw.as_ptr()) }
    }

    fn challenge(&self) -> String {
        // SAFETY: it's open, and has a C string there.
        let text = unsafe { CStr::from_ptr(system_challenge(self.raw.as_ptr())) };
        text.to_string_lossy().into_owned()
    }

    /// All of it, if that isn't more than so many bytes.
    fn read(&mut self, first: Vec<u8>, most: usize) -> Result<Vec<u8>> {
        let mut all = first;
        loop {
            if all.len() > most {
                return Err(format!("{}: it's larger than it should be", self.url));
            }
            match self.next()? {
                [] => return Ok(all),
                part => all.extend_from_slice(part),
            }
        }
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        // SAFETY: this is the only one that closes it.
        unsafe { system_close(self.raw.as_ptr()) }
    }
}

/// A registry that wants to know who asks. It gives everyone a token for what is public.
#[derive(Default)]
pub struct Web {
    token: Option<String>,
}

impl Web {
    /// Starts a download, and returns the first part.
    fn open(&mut self, url: &str, accept: Option<&str>) -> Result<(Download, Vec<u8>)> {
        // A token only works for a few minutes, so a large image can need more than one.
        let mut tries = 0;
        loop {
            let mut download = Download::new(url, accept, self.token.as_deref())?;
            let first = download.next()?.to_vec();
            tries += 1;
            match download.status() {
                200 => return Ok((download, first)),
                401 if tries == 1 => {
                    let address = token_address(&download.challenge());
                    let address = address.ok_or("the registry only answers people it knows")?;
                    drop(download);
                    let mut answer = Download::new(&address, None, None)?;
                    let first = answer.next()?.to_vec();
                    let text = answer.read(first, MAX_TOKEN)?;
                    self.token = parse_token(&text);
                }
                401 | 403 | 404 => {
                    return Err(format!("{url}: there is no such image, or it isn't public"));
                }
                status => return Err(format!("{url}: the server said {status}")),
            }
        }
    }

    /// Finds out what an image consists of. Returns its digest too.
    pub fn manifest(&mut self, image: &Reference) -> Result<(String, Manifest)> {
        let mut address = image.manifest();
        let mut wanted = image.digest().map(ToString::to_string);
        let mut digest = None;
        for _ in 0..3 {
            let (mut download, first) = self.open(&address, Some(ACCEPT))?;
            let text = download.read(first, MAX_MANIFEST)?;
            let found = digest_of(Sha256::digest(&text));
            if wanted.is_some_and(|wanted| wanted != found) {
                return Err(changed(&address));
            }
            // The first one is what the image is known as.
            let digest = digest.get_or_insert(found);
            match Manifest::parse(&text)? {
                Manifest::Elsewhere(other) => {
                    address = image.manifest_of(&other);
                    wanted = Some(other);
                }
                manifest => return Ok((digest.clone(), manifest)),
            }
        }
        Err("the image's manifest makes no sense".into())
    }

    pub fn layer(&mut self, image: &Reference, layer: &Layer) -> Result<LayerDownload> {
        let (download, first) = self.open(&image.blob(&layer.digest), None)?;
        Ok(LayerDownload {
            download,
            first: Some(first),
            hash: Sha256::new(),
            left: layer.size,
            digest: layer.digest.clone(),
        })
    }
}

/// A layer that is on its way.
pub struct LayerDownload {
    download: Download,
    first: Option<Vec<u8>>,
    hash: Sha256,
    left: u64,
    digest: String,
}

impl LayerDownload {
    /// The next part, or an empty one at the end. Nobody may trust any of it before that, when
    /// it's sure that it was the right one.
    pub fn next(&mut self, to: &mut Vec<u8>) -> Result<()> {
        *to = match self.first.take() {
            Some(first) => first,
            None => {
                to.clear();
                to.extend_from_slice(self.download.next()?);
                core::mem::take(to)
            }
        };
        let left = self.left.checked_sub(to.len() as u64);
        self.left = left.ok_or_else(|| changed(&self.download.url))?;
        self.hash.update(&*to);
        if to.is_empty()
            && (self.left > 0 || digest_of(self.hash.clone().finalize()) != self.digest)
        {
            return Err(changed(&self.download.url));
        }
        Ok(())
    }
}

fn digest_of(hash: impl AsRef<[u8]>) -> String {
    format!("sha256:{}", Hex(hash.as_ref()))
}

fn changed(url: &str) -> String {
    format!("{url}: it's damaged, or someone changed it")
}
