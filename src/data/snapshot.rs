//! The prepared library as a cached snapshot: parsing and resolving the
//! downloaded files into a library is the expensive part of startup, so its
//! result is serialized once (MessagePack, which - unlike bincode or
//! postcard - handles the self-describing `serde_json::Value`s the model
//! keeps) and every later start just deserializes it.
//!
//! The library of the `data/` files is stored as its [`Common`] and its
//! entities split into the [`super::BUCKETS`] buckets of their ids, each
//! under a key naming its bucket, so that the buckets holding the entities a
//! page shows first can be decoded before the others. The library of each
//! homebrew file is stored whole, under the file's path.
//!
//! A snapshot is valid for one data key (the synced commit sha, and for a
//! homebrew file its version and the sources loaded from it) *and* one
//! fingerprint of the code that prepares the library (`build.rs`), so
//! changing either discards it and the library is prepared again from the
//! cached files.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{db, Common, Entities};

/// `STORE_META` key of the key the library of the `data/` files was saved for.
const META_KEY: &str = "snapshot_key";
/// The key of the stored [`Common`].
const COMMON: &str = "common";

pub fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    rmp_serde::to_vec_named(value).map_err(|e| format!("serializing the library: {e}"))
}

pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    rmp_serde::from_slice(bytes).map_err(|e| format!("reading the cached library: {e}"))
}

/// `data_key` qualified by the fingerprint of the code that prepares the
/// library.
pub fn snapshot_key(data_key: &str) -> String {
    format!("{}:{data_key}", env!("SOURCE_FINGERPRINT"))
}

/// The key of bucket `bucket`.
pub fn bucket_key(bucket: u16) -> String {
    format!("b{bucket:03}")
}

/// The bucket a key of [`bucket_key`] names.
fn bucket_of(key: &str) -> Option<u16> {
    key.strip_prefix('b')?.parse().ok()
}

/// The stored library of the `data/` files, still encoded.
pub struct Stored {
    pub common: Vec<u8>,
    pub buckets: BTreeMap<u16, Vec<u8>>,
}

/// The library of the `data/` files cached for `data_key`, if one was
/// saved for this build, read in one go.
pub async fn read(data_key: &str) -> Result<Option<Stored>, String> {
    if db::get(db::STORE_META, META_KEY).await?.as_deref() != Some(&snapshot_key(data_key)) {
        return Ok(None);
    }
    let mut common = None;
    let mut buckets = BTreeMap::new();
    for (key, bytes) in db::get_all_bytes(db::STORE_SNAPSHOT).await? {
        if key == COMMON {
            common = Some(bytes);
        } else if let Some(bucket) = bucket_of(&key) {
            buckets.insert(bucket, bytes);
        }
    }
    Ok(common.map(|common| Stored { common, buckets }))
}

/// Caches the library of the `data/` files for `data_key`: its [`Common`]
/// and its encoded buckets (see [`bucket_key`]).
pub async fn save(data_key: &str, common: &Common, parts: Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let mut stored = parts;
    stored.push((COMMON.to_string(), encode(common)?));
    // Invalidate first so a failure midway can't leave a key that vouches
    // for bytes that were never written.
    db::put(db::STORE_META, META_KEY, "").await?;
    db::replace_all_bytes(db::STORE_SNAPSHOT, stored).await?;
    db::put(db::STORE_META, META_KEY, &snapshot_key(data_key)).await
}

/// The library of one homebrew file, as stored.
#[derive(Serialize, Deserialize)]
pub struct HomebrewFile {
    /// The key it was saved for (see [`snapshot_key`]).
    pub key: String,
    pub common: Common,
    pub entities: Entities,
}

/// The library of the homebrew file at `path`, if one was saved for
/// `data_key` and this build.
pub async fn read_homebrew(path: &str, data_key: &str) -> Result<Option<HomebrewFile>, String> {
    let Some(bytes) = db::get_bytes(db::STORE_HOMEBREW_SNAPSHOT, path).await? else {
        return Ok(None);
    };
    // An unreadable snapshot is just a cache miss.
    Ok(decode::<HomebrewFile>(&bytes)
        .ok()
        .filter(|file| file.key == snapshot_key(data_key)))
}

/// Caches the library of the homebrew file at `path`.
pub async fn save_homebrew(path: &str, file: &HomebrewFile) -> Result<(), String> {
    db::put_bytes(db::STORE_HOMEBREW_SNAPSHOT, path, &encode(file)?).await
}

/// Forgets the libraries of the homebrew files at `paths`.
pub async fn remove_homebrew(paths: Vec<String>) -> Result<(), String> {
    db::delete_many(db::STORE_HOMEBREW_SNAPSHOT, paths).await
}

#[cfg(test)]
mod tests {
    use super::{bucket_key, bucket_of};

    #[test]
    fn bucket_keys_name_their_bucket() {
        assert_eq!(bucket_of(&bucket_key(7)), Some(7));
        assert_eq!(bucket_of("common"), None);
    }
}
