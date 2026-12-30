//! Packs files into a tar archive for the file service. Nothing about the computer that does
//! it gets in, such as who did it or when, because everyone has to get the same bytes.

use crate::distro::Entry;
use alloc::{format, string::String, vec::Vec};

const BLOCK: usize = 512;

/// Fails if a path is too long for the format.
pub fn pack<'a, C: 'a>(
    entries: impl IntoIterator<Item = &'a Entry<C>>,
    bytes: impl Fn(&C) -> Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let mut archive = Vec::new();
    for Entry { path, contents } in entries {
        let missing = || format!("/{path} is a link to a file in /usr, which can't be");
        let data = match contents {
            None => None,
            Some(contents) => Some(bytes(contents).ok_or_else(missing)?),
        };
        let too_long = || format!("the path /{path} is too long");
        let header = header(path, data.map(<[u8]>::len)).ok_or_else(too_long)?;
        archive.extend(header);
        archive.extend(data.unwrap_or_default());
        archive.resize(archive.len().next_multiple_of(BLOCK), 0);
    }
    // The end.
    archive.resize(archive.len() + 2 * BLOCK, 0);
    Ok(archive)
}

/// `size` is for files. Directories have none.
fn header(path: &str, size: Option<usize>) -> Option<[u8; BLOCK]> {
    let mut header = [0; BLOCK];
    let mut put = |at: usize, text: &[u8]| header[at..][..text.len()].copy_from_slice(text);
    let name = match path.len() {
        ..=100 => path,
        // The longest start that fits.
        _ => {
            let mut places = path.rmatch_indices('/').map(|(at, _)| at);
            let at = places.find(|at| *at <= 155)?;
            put(345, &path.as_bytes()[..at]);
            &path[at + 1..]
        }
    };
    if name.len() > 100 || name.is_empty() {
        return None;
    }
    put(0, name.as_bytes());
    let mode = if size.is_some() { 0o644 } else { 0o755 };
    put(100, format!("{mode:07o}").as_bytes());
    put(124, format!("{:011o}", size.unwrap_or(0)).as_bytes());
    put(136, b"00000000000");
    put(156, if size.is_some() { b"0" } else { b"5" });
    put(257, b"ustar\x0000");
    // Counted with spaces in its own place.
    put(148, b"        ");
    let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    header[148..][..8].copy_from_slice(format!("{sum:07o}\0").as_bytes());
    Some(header)
}
