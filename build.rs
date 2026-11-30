//! Fingerprints the sources that shape the cached parsed library (see
//! `src/data/snapshot.rs`): the model, the loader and the few helpers they
//! call, so the cache is discarded whenever the code that produced it
//! changes, but not when only the user interface does.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::{fs, io};

/// The files and directories the library's contents depend on.
const LIBRARY_SOURCES: &[&str] = &[
    "src/model",
    "src/data",
    "src/tags.rs",
    "src/routes.rs",
    "src/statblock/format.rs",
    "Cargo.lock",
];

fn hash_path(path: &Path, hasher: &mut DefaultHasher) -> io::Result<()> {
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.path());
        for entry in entries {
            hash_path(&entry.path(), hasher)?;
        }
    } else {
        path.file_name().hash(hasher);
        fs::read(path)?.hash(hasher);
    }
    Ok(())
}

fn main() {
    let mut hasher = DefaultHasher::new();
    for path in LIBRARY_SOURCES {
        println!("cargo:rerun-if-changed={path}");
        hash_path(Path::new(path), &mut hasher).expect("hashing the library's sources");
    }
    println!("cargo:rustc-env=SOURCE_FINGERPRINT={:x}", hasher.finish());
}
