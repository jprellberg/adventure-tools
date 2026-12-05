//! The sources of the TheGiddyLimit/homebrew repository: the index of every
//! source it has, and the files of the enabled ones, cached next to the
//! `data/` files under [`PREFIX`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::load::Progress;
use futures::stream::{self, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::db;

const RAW: &str = "https://raw.githubusercontent.com/TheGiddyLimit/homebrew/master";
/// What a cached homebrew file's key starts with, before its repository path.
pub const PREFIX: &str = "homebrew/";
/// `STORE_META` key of the [`HomebrewSource`] list.
const KEY_INDEX: &str = "homebrew_index";
/// `STORE_META` key of the JSON map from each cached homebrew file's path to
/// its modification time when it was downloaded.
const KEY_FILES: &str = "homebrew_files";
const CONCURRENCY: usize = 8;

/// One source of the homebrew repository.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HomebrewSource {
    /// The source code its entities carry.
    pub code: String,
    /// What its source tag says.
    pub abbreviation: String,
    pub title: String,
    /// The repository path of the file holding it (with others, possibly).
    pub path: String,
    /// When the file last changed, in seconds since the epoch.
    pub modified: u64,
}

/// `_generated/index-meta.json`: per file name, the titles and the
/// abbreviations of its sources in the order `index-sources.json` lists
/// their codes.
#[derive(Deserialize)]
struct FileMeta {
    n: Vec<String>,
    a: Vec<String>,
}

/// `_generated/index-timestamps.json`: per file path, when it last changed.
#[derive(Deserialize)]
struct FileTimes {
    m: u64,
}

fn url(path: &str) -> String {
    let path: Vec<String> = path
        .split('/')
        .map(|part| String::from(js_sys::encode_uri_component(part)))
        .collect();
    format!("{RAW}/{}", path.join("/"))
}

async fn fetch_text(path: &str) -> Result<String, String> {
    let url = url(path);
    let resp = gloo_net::http::Request::get(&url)
        .send()
        .await
        .map_err(|e| format!("fetching {url}: {e}"))?;
    if !resp.ok() {
        return Err(format!("fetching {url}: HTTP {}", resp.status()));
    }
    resp.text().await.map_err(|e| format!("reading {url}: {e}"))
}

async fn fetch_json<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    serde_json::from_str(&fetch_text(path).await?).map_err(|e| format!("parsing {path}: {e}"))
}

/// Downloads the repository's index of every source and stores it.
pub async fn sync_index() -> Result<Vec<HomebrewSource>, String> {
    // Ordered like the file, which lists a file's sources in its own order.
    let codes: serde_json::Map<String, serde_json::Value> = fetch_json("_generated/index-sources.json").await?;
    let metas: HashMap<String, FileMeta> = fetch_json("_generated/index-meta.json").await?;
    let times: HashMap<String, FileTimes> = fetch_json("_generated/index-timestamps.json").await?;
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut sources: Vec<HomebrewSource> = codes
        .iter()
        .filter_map(|(code, path)| {
            let path = path.as_str()?;
            let position = seen.entry(path).or_default();
            let file_name = path.split_once('/').map_or(path, |(_, name)| name);
            let meta = metas.get(file_name);
            let pick = |list: fn(&FileMeta) -> &Vec<String>| {
                meta.and_then(|meta| list(meta).get(*position))
                    .cloned()
                    .unwrap_or_else(|| code.clone())
            };
            let (title, abbreviation) = (pick(|m| &m.n), pick(|m| &m.a));
            *position += 1;
            Some(HomebrewSource {
                code: code.clone(),
                abbreviation,
                title,
                path: path.to_string(),
                modified: times.get(path).map_or(0, |t| t.m),
            })
        })
        .collect();
    sources.sort_by_cached_key(|s| s.title.to_lowercase());
    let text = serde_json::to_string(&sources).map_err(|e| e.to_string())?;
    db::put(db::STORE_META, KEY_INDEX, &text).await?;
    Ok(sources)
}

/// The stored index, if it was downloaded before.
pub async fn stored_index() -> Result<Option<Vec<HomebrewSource>>, String> {
    Ok(db::get(db::STORE_META, KEY_INDEX)
        .await?
        .and_then(|text| serde_json::from_str(&text).ok()))
}

/// Brings the cached homebrew files in line with the `enabled` sources:
/// downloads the files they are in that are missing or changed since, and
/// deletes the files no enabled source is in any longer.
pub async fn sync_files(
    index: &[HomebrewSource],
    enabled: &BTreeSet<String>,
    mut progress: Progress,
) -> Result<(), String> {
    let mut wanted: HashMap<&str, u64> = HashMap::new();
    for source in index.iter().filter(|s| enabled.contains(&s.code.to_lowercase())) {
        wanted.insert(&source.path, source.modified);
    }
    let known = stored_files().await?;
    let stale: Vec<String> = known
        .keys()
        .filter(|p| !wanted.contains_key(p.as_str()))
        .cloned()
        .collect();
    let removed: Vec<String> = stale.iter().map(|p| format!("{PREFIX}{p}")).collect();
    let changed: Vec<&str> = wanted
        .iter()
        .filter(|(path, modified)| known.get(**path) != Some(*modified))
        .map(|(path, _)| *path)
        .collect();
    if changed.is_empty() && removed.is_empty() {
        return Ok(());
    }
    let total = changed.len();
    let fetches = changed.iter().enumerate().map(|(i, path)| async move {
        let mut progress = progress;
        progress.report(
            format!("Downloading homebrew ({}/{total}): {path}", i + 1),
            i as f64 / total as f64,
        );
        Ok::<_, String>((format!("{PREFIX}{path}"), fetch_text(path).await?))
    });
    let results: Vec<Result<(String, String), String>> =
        stream::iter(fetches).buffer_unordered(CONCURRENCY).collect().await;
    let downloaded = results.into_iter().collect::<Result<Vec<_>, _>>()?;
    progress.report("Saving the homebrew…", 1.0);
    db::write_many(db::STORE_FILES, downloaded, removed).await?;
    super::snapshot::remove_homebrew(stale).await?;
    let text = serde_json::to_string(&wanted).map_err(|e| e.to_string())?;
    db::put(db::STORE_META, KEY_FILES, &text).await
}

/// The cached homebrew files, with their modification times.
pub async fn stored_files() -> Result<HashMap<String, u64>, String> {
    Ok(db::get(db::STORE_META, KEY_FILES)
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

/// The files the `enabled` sources (lowercased codes) are in, each with
/// the version of it in `index` and the enabled sources (lowercased) it
/// holds.
pub fn wanted_files(index: &[HomebrewSource], enabled: &BTreeSet<String>) -> BTreeMap<String, (u64, BTreeSet<String>)> {
    let mut files: BTreeMap<String, (u64, BTreeSet<String>)> = BTreeMap::new();
    for source in index {
        let code = source.code.to_lowercase();
        if enabled.contains(&code) {
            let file = files
                .entry(source.path.clone())
                .or_insert((source.modified, BTreeSet::new()));
            file.1.insert(code);
        }
    }
    files
}
