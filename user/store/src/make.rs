//! Makes stores.

use crate::{
    File,
    fill::{Filling, Measure, find},
};
use ext2::{BLOCK, Disk, Ext2, Problem};
use std::vec::Vec;

/// How much to write at once.
const CHUNK: usize = 16 * BLOCK;

/// Computes the hash of a file, and what goes to `trees/`.
pub fn measure(contents: &[u8]) -> (File, Vec<u8>) {
    let mut measure = Measure::new(contents.len() as u64);
    let mut tree = Vec::new();
    for block in contents.chunks(BLOCK) {
        let added = measure.add(block, |i, hashes| {
            let at = i as usize * BLOCK;
            tree.resize(tree.len().max(at + BLOCK), 0);
            tree[at..][..BLOCK].copy_from_slice(hashes);
            Ok::<_, core::convert::Infallible>(())
        });
        let Ok(()) = added;
    }
    (measure.finish(), tree)
}

/// Adds a file's contents, unless they are there already.
pub fn add<D: Disk>(disk: &mut Ext2<D>, contents: &[u8]) -> Result<File, Problem> {
    let (file, _) = measure(contents);
    if find(disk, &file.hash)?.is_none() {
        let mut filling = Filling::new(disk, file.size)?;
        for chunk in contents.chunks(CHUNK) {
            filling.write(disk, chunk)?;
        }
        filling.finish(disk)?;
    }
    Ok(file)
}
