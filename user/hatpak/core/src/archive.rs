//! The outer archive of a `.hatpak`. It isn't compressed, so the signature gets checked before
//! anything complicated reads what someone sent.

/// Tar archives consist of these.
pub const BLOCK: usize = 512;

/// The names in there, in this order.
pub const SIGNATURE: &str = "signature";
pub const CONTENTS: &str = "contents.tar.gz";

/// How long the file is that follows this header, if it has this name and is an ordinary one.
pub fn header(block: &[u8; BLOCK], name: &str) -> Option<u64> {
    let text = |range: core::ops::Range<usize>| {
        let field = &block[range];
        let end = field.iter().position(|byte| *byte == 0);
        str::from_utf8(&field[..end.unwrap_or(field.len())]).ok()
    };
    let number = |range| u64::from_str_radix(text(range)?.trim(), 8).ok();
    // The sum counts itself as spaces.
    let sum: u64 = block.iter().map(|byte| u64::from(*byte)).sum();
    let own: u64 = block[148..156].iter().map(|byte| u64::from(*byte)).sum();
    let is_fine = number(148..156)? == sum - own + 8 * u64::from(b' ')
        && text(0..100)? == name
        && matches!(block[156], b'0' | 0)
        && &block[257..262] == b"ustar"
        && text(345..500)?.is_empty();
    is_fine.then(|| number(124..136)).flatten()
}

/// A path from an archive, without `./` at the start and a slash at the end. Nothing if it
/// leads out of the directory where the archive goes, or can't be shown.
pub fn clean_path(path: &str) -> Option<&str> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    if path == "." {
        return Some("");
    }
    let is_name = |name: &str| !matches!(name, "" | "." | "..");
    let fits = path.is_empty() || path.split('/').all(is_name);
    (fits && path.len() <= 1024 && crate::is_text(path)).then_some(path)
}
