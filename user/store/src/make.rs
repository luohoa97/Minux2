//! Makes stores.

use crate::{FILES, File, HASHES, Hash, TREES, digits};
use ext2::{BLOCK, Disk, Ext2, Problem, ROOT};
use sha2::{Digest, Sha256};
use std::vec::Vec;

/// How much to write at once.
const CHUNK: usize = 16 * BLOCK;

/// Computes the hash of a file, and what goes to `trees/`.
pub fn measure(contents: &[u8]) -> (File, Vec<u8>) {
    let mut file = File {
        hash: [0; 32],
        size: contents.len() as u64,
    };
    let hash = |block: &[u8]| -> Hash {
        let zeros = [0; BLOCK];
        let hash = Sha256::new().chain_update(block);
        hash.chain_update(&zeros[block.len()..]).finalize().into()
    };
    let mut hashes: Vec<Hash> = contents.chunks(BLOCK).map(hash).collect();
    let mut tree = Vec::new();
    while hashes.len() > 1 {
        let start = tree.len();
        for block in hashes.chunks(HASHES as usize) {
            tree.extend(block.as_flattened());
            tree.resize(tree.len().next_multiple_of(BLOCK), 0);
        }
        hashes = tree[start..].chunks(BLOCK).map(hash).collect();
    }
    // An empty file has no blocks. The format then has zeros.
    let top = hashes.first().copied().unwrap_or_default();
    file.hash = file.hash_with(&top);
    (file, tree)
}

/// Adds a file's contents, unless they are there already.
pub fn add<D: Disk>(disk: &mut Ext2<D>, contents: &[u8]) -> Result<File, Problem> {
    let (file, tree) = measure(contents);
    // The contents come last, because they say that both are there.
    if !tree.is_empty() {
        put(disk, TREES, &file.hash, &tree)?;
    }
    put(disk, FILES, &file.hash, contents)?;
    Ok(file)
}

fn put<D: Disk>(
    disk: &mut Ext2<D>,
    kind: &[u8],
    hash: &Hash,
    contents: &[u8],
) -> Result<(), Problem> {
    let digits = digits(hash);
    let (directory, name) = digits.split_at(2);
    let mut inside = ROOT;
    for name in [kind, directory] {
        inside = match disk.find(inside, name)? {
            Some(found) => found,
            None => disk.create(inside, name, true, 0)?,
        };
    }
    if disk.find(inside, name)?.is_some() {
        return Ok(());
    }
    // It only gets its name once it's complete.
    let new = disk.create(inside, b"new", false, 0)?;
    for (i, chunk) in contents.chunks(CHUNK).enumerate() {
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&chunk[at..][..to.len()]);
        if disk.write(new, (i * CHUNK) as u64, chunk.len(), 0, copy)? < chunk.len() {
            return Err(Problem::Full);
        }
    }
    disk.rename((inside, b"new"), (inside, name), 0)?;
    Ok(())
}
