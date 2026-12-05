//! Loads the library in the background, a part at a time, while the page
//! is in use: every part that is loaded is published as a new library (at
//! most every [`PUBLISH_INTERVAL`]), so what the page shows - search results
//! included - fills in as the parts arrive. The parts holding what the page
//! the app was opened at shows (its pins, the entity or book it links to)
//! are loaded first.
//!
//! The library of the `data/` files is decoded from its snapshot one bucket
//! at a time, or parsed one kind at a time when there is none; the library
//! of each enabled homebrew file is a part of its own, so switching a
//! homebrew source on or off only loads or drops the parts of its file.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use dioxus::prelude::*;

use super::homebrew::{self, HomebrewSource};
use super::snapshot::{self, HomebrewFile, Stored};
use super::{loader, pause, settle, sync, Bucket, Common, Entities, Library};
use crate::pins::PinId;
use crate::routes::EntityKind;

/// How often at most, in milliseconds, the library is published while its
/// parts load.
const PUBLISH_INTERVAL: f64 = 200.0;

/// How long, in milliseconds, the library is decoded at a time before the
/// page gets to handle what happened meanwhile.
const SLICE: f64 = 12.0;

/// What the background loading is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadStatus {
    /// What is being done; empty while nothing is.
    pub task: String,
    /// How much of it is done, from 0 to 1.
    pub done: f64,
    /// Why the last load failed.
    pub error: Option<String>,
}

impl LoadStatus {
    /// The status of the app as it starts.
    pub fn starting() -> Self {
        LoadStatus {
            task: "Starting…".to_string(),
            ..Default::default()
        }
    }

    pub fn busy(&self) -> bool {
        !self.task.is_empty()
    }
}

/// Reports the progress of a part of a task into the [`LoadStatus`]: how
/// much of the part is done is mapped into the span of the whole it takes.
#[derive(Clone, Copy)]
pub struct Progress {
    status: Signal<LoadStatus>,
    start: f64,
    span: f64,
}

impl Progress {
    pub fn new(status: Signal<LoadStatus>) -> Self {
        Progress {
            status,
            start: 0.0,
            span: 1.0,
        }
    }

    pub fn report(&mut self, task: impl Into<String>, done: f64) {
        self.status.set(LoadStatus {
            task: task.into(),
            done: self.start + self.span * done.clamp(0.0, 1.0),
            error: None,
        });
    }

    /// The part of this one from `from` to `to` (both from 0 to 1).
    pub fn part(self, from: f64, to: f64) -> Progress {
        Progress {
            status: self.status,
            start: self.start + self.span * from,
            span: self.span * (to - from),
        }
    }
}

/// What the page the app was opened at shows, whose parts of the library
/// are loaded first.
#[derive(Default)]
pub struct Priority {
    /// The pins, and the entity the page links to.
    pub ids: Vec<PinId>,
    /// The kind of the entity or book the page links to.
    pub kind: Option<EntityKind>,
    /// The source of the book the page links to.
    pub book: Option<String>,
}

impl Priority {
    /// The buckets holding the entities, given the list of books.
    fn buckets(&self, common: &Common) -> Vec<u16> {
        let book = self.book.as_deref().into_iter().flat_map(|source| {
            common
                .books
                .iter()
                .filter(move |b| b.source.eq_ignore_ascii_case(source))
                .map(|b| PinId::new(EntityKind::Books, &b.source, &b.name))
        });
        let mut buckets: Vec<u16> = Vec::new();
        for bucket in self.ids.iter().copied().chain(book).map(PinId::bucket) {
            if !buckets.contains(&bucket) {
                buckets.push(bucket);
            }
        }
        buckets
    }
}

/// The part of the library of one homebrew file.
struct BrewFile {
    /// What it was loaded for (see [`brew_key`]).
    key: String,
    common: Arc<Common>,
    bucket: Arc<Bucket>,
}

/// What the library of a homebrew file depends on: the `data/` files it
/// copies from, its version and the sources loaded from it.
fn brew_key(sha: &str, modified: u64, sources: &BTreeSet<String>) -> String {
    let sources: Vec<&str> = sources.iter().map(String::as_str).collect();
    format!("{sha}:{modified}:{}", sources.join(","))
}

/// Loads the parts of the library and publishes them into the library
/// signal, reporting what it does in the status signal.
pub struct Loader {
    library: Signal<Rc<Library>>,
    status: Signal<LoadStatus>,
    /// The commit of the `data/` files in use.
    sha: Option<String>,
    index: Arc<Vec<HomebrewSource>>,
    official_common: Arc<Common>,
    official: Vec<(Option<u16>, Arc<Bucket>)>,
    /// Whether `official` holds every entity of the `data/` files.
    official_complete: bool,
    /// By the file's repository path.
    brew: BTreeMap<String, BrewFile>,
    last_publish: f64,
}

impl Loader {
    pub fn new(library: Signal<Rc<Library>>, status: Signal<LoadStatus>) -> Self {
        Loader {
            library,
            status,
            sha: None,
            index: Arc::default(),
            official_common: Arc::default(),
            official: Vec::new(),
            official_complete: false,
            brew: BTreeMap::new(),
            last_publish: 0.0,
        }
    }

    fn progress(&self) -> Progress {
        Progress::new(self.status)
    }

    /// Makes the parts loaded so far the library in use.
    fn publish(&mut self) {
        let mut commons = vec![self.official_common.clone()];
        let mut buckets = self.official.clone();
        for file in self.brew.values() {
            commons.push(file.common.clone());
            buckets.push((None, file.bucket.clone()));
        }
        self.library
            .set(Rc::new(Library::new(commons, self.index.clone(), buckets)));
        self.last_publish = js_sys::Date::now();
    }

    /// [`Self::publish`], unless the library was published a moment ago.
    fn publish_batched(&mut self) {
        if js_sys::Date::now() - self.last_publish >= PUBLISH_INTERVAL {
            self.publish();
        }
    }

    /// Ends a task: the status says it is done, or why it failed.
    fn finish(&mut self, result: Result<(), String>) {
        self.status.set(LoadStatus {
            error: result.err(),
            ..Default::default()
        });
    }

    /// Loads the library as the app starts, with the `enabled` homebrew
    /// sources (lowercased codes): downloads the `data/` files first if none
    /// are cached, then decodes the stored library (or parses it, when there
    /// is none for this data and build), and loads the homebrew.
    pub async fn start(&mut self, enabled: &BTreeSet<String>, priority: Priority) {
        let result = self.try_start(enabled, priority).await;
        self.finish(result);
    }

    async fn try_start(&mut self, enabled: &BTreeSet<String>, priority: Priority) -> Result<(), String> {
        let mut progress = self.progress();
        if let Some(index) = homebrew::stored_index().await? {
            self.index = Arc::new(index);
            self.publish();
        }
        let (sha, mut progress) = match sync::stored_sha().await? {
            Some(sha) if sync::cached_file_count().await? > 0 => (sha, progress),
            _ => {
                progress.report("Checking for data…", 0.0);
                let sha = sync::remote_sha().await?;
                sync::sync_files(&sha, progress.part(0.0, 0.6)).await?;
                (sha, progress.part(0.6, 1.0))
            }
        };
        if self.index.is_empty() {
            progress.report("Fetching the homebrew index…", 0.0);
            self.index = Arc::new(homebrew::sync_index().await?);
        }
        self.sha = Some(sha.clone());
        let decoded = match snapshot::read(&sha).await? {
            Some(stored) => self
                .decode_official(stored, &priority, enabled, progress.part(0.0, 0.9))
                .await
                .is_ok(),
            None => false,
        };
        if !decoded {
            self.parse_official(priority.kind, true, progress.part(0.0, 0.9))
                .await?;
        }
        self.load_brew(enabled, progress.part(0.9, 1.0)).await
    }

    /// Decodes the stored library of the `data/` files: its common part,
    /// the buckets the `priority` entities are in, the stored libraries of
    /// the `enabled` homebrew files, and then the other buckets.
    async fn decode_official(
        &mut self,
        stored: Stored,
        priority: &Priority,
        enabled: &BTreeSet<String>,
        mut progress: Progress,
    ) -> Result<(), String> {
        progress.report("Loading the library…", 0.0);
        let common: Common = snapshot::decode(&stored.common)?;
        let first = priority.buckets(&common);
        self.official_common = Arc::new(common);
        self.official.clear();
        self.official_complete = false;
        self.publish();
        let mut buckets = stored.buckets;
        let total = buckets.len().max(1) as f64;
        for number in first {
            if let Some(bytes) = buckets.remove(&number) {
                self.add_official(number, &bytes)?;
            }
        }
        self.publish();
        self.load_homebrew(enabled, false, progress).await?;
        self.publish();
        // What the page shows first is rendered before the rest is decoded.
        settle().await;
        let mut done = total - buckets.len() as f64;
        let mut slice = js_sys::Date::now();
        for (number, bytes) in buckets {
            if js_sys::Date::now() - slice >= SLICE {
                progress.report("Loading the library…", done / total);
                pause().await;
                slice = js_sys::Date::now();
            }
            self.add_official(number, &bytes)?;
            done += 1.0;
            self.publish_batched();
        }
        self.official_complete = true;
        self.publish();
        Ok(())
    }

    /// Decodes and adds bucket `number` of the library of the `data/` files.
    fn add_official(&mut self, number: u16, bytes: &[u8]) -> Result<(), String> {
        let entities = snapshot::decode(bytes)?;
        let bucket = Bucket::new(entities, &self.official_common.spell_lookup);
        self.official.push((Some(number), Arc::new(bucket)));
        Ok(())
    }

    /// Parses the library of the cached `data/` files, starting with the
    /// kind `first`, and stores it. `live` publishes each kind as it is
    /// parsed; otherwise the library in use stays until the new one is
    /// complete.
    async fn parse_official(
        &mut self,
        first: Option<EntityKind>,
        live: bool,
        mut progress: Progress,
    ) -> Result<(), String> {
        let sha = self.sha.clone().ok_or("no data is cached")?;
        progress.report("Reading the data…", 0.0);
        let mut parser = loader::official_parser(first).await?;
        if live {
            self.official_common = Arc::default();
            self.official.clear();
            self.official_complete = false;
        }
        let mut common = Arc::new(Common::default());
        let mut buckets = Vec::new();
        // The entities of each bucket, for the snapshot.
        let mut stored: BTreeMap<u16, Entities> = BTreeMap::new();
        loop {
            let (task, done) = parser.progress();
            progress.report(task, 0.9 * done);
            let Some((more_common, entities)) = parser.next().await? else {
                break;
            };
            if !more_common.is_empty() {
                Arc::make_mut(&mut common).append(more_common);
            }
            for (number, bucket) in entities.clone().split() {
                stored.entry(number).or_default().append(bucket);
            }
            pause().await;
            buckets.push((None, Arc::new(Bucket::new(entities, &common.spell_lookup))));
            if live {
                self.official_common = common.clone();
                self.official = buckets.clone();
                self.publish();
            }
        }
        self.official_common = common;
        self.official = buckets;
        self.official_complete = true;
        self.publish();
        progress.report("Saving the library for the next start…", 0.9);
        let mut parts = Vec::new();
        for (number, entities) in stored {
            parts.push((snapshot::bucket_key(number), snapshot::encode(&entities)?));
            pause().await;
        }
        // The snapshot only speeds up later starts, so failing to save it
        // (e.g. storage quota) must not fail this one.
        let _ = snapshot::save(&sha, &self.official_common, parts).await;
        Ok(())
    }

    /// Downloads the files of the `enabled` homebrew sources that are
    /// missing and loads them, leaving out the files no longer wanted.
    async fn load_brew(&mut self, enabled: &BTreeSet<String>, progress: Progress) -> Result<(), String> {
        homebrew::sync_files(&self.index, enabled, progress.part(0.0, 0.5)).await?;
        self.load_homebrew(enabled, true, progress.part(0.5, 1.0)).await?;
        self.publish();
        Ok(())
    }

    /// Brings the parts of the homebrew files in line with the `enabled`
    /// sources: drops the files no longer wanted and loads the libraries of
    /// the others that are not loaded, from their snapshots or, with
    /// `parse`, by parsing the cached files when there is none.
    async fn load_homebrew(
        &mut self,
        enabled: &BTreeSet<String>,
        parse: bool,
        mut progress: Progress,
    ) -> Result<(), String> {
        let sha = self.sha.clone().ok_or("no data is cached")?;
        let wanted = homebrew::wanted_files(&self.index, enabled);
        self.brew.retain(|path, _| wanted.contains_key(path));
        let total = wanted.len() as f64;
        for (i, (path, (modified, sources))) in wanted.into_iter().enumerate() {
            let key = brew_key(&sha, modified, &sources);
            if self.brew.get(&path).is_some_and(|file| file.key == key) {
                continue;
            }
            let file = match snapshot::read_homebrew(&path, &key).await? {
                Some(file) => file,
                None if parse => {
                    progress.report(format!("Parsing homebrew: {path}"), i as f64 / total);
                    let (common, entities) = loader::homebrew_parser(&path, sources).await?.collect().await?;
                    let file = HomebrewFile {
                        key: snapshot::snapshot_key(&key),
                        common,
                        entities,
                    };
                    let _ = snapshot::save_homebrew(&path, &file).await;
                    file
                }
                None => continue,
            };
            let bucket = Bucket::new(file.entities, &self.official_common.spell_lookup);
            let file = BrewFile {
                key,
                common: Arc::new(file.common),
                bucket: Arc::new(bucket),
            };
            self.brew.insert(path, file);
            pause().await;
            self.publish_batched();
        }
        Ok(())
    }

    /// Loads the library again for the `enabled` homebrew sources (after the
    /// selection changed): only the parts of the files that changed.
    pub async fn homebrew(&mut self, enabled: &BTreeSet<String>) {
        let result = self.load_brew(enabled, self.progress()).await;
        self.finish(result);
    }

    /// Downloads what changed in the latest `data/` tree, the homebrew index
    /// and the files of the `enabled` homebrew sources, and prepares the
    /// library from them, while the library in use stays until then.
    pub async fn update(&mut self, enabled: &BTreeSet<String>) {
        let result = self.try_update(enabled).await;
        self.finish(result);
    }

    async fn try_update(&mut self, enabled: &BTreeSet<String>) -> Result<(), String> {
        let mut progress = self.progress();
        progress.report("Checking for updates…", 0.0);
        let sha = sync::remote_sha().await?;
        sync::sync_files(&sha, progress.part(0.0, 0.4)).await?;
        progress.report("Fetching the homebrew index…", 0.4);
        self.index = Arc::new(homebrew::sync_index().await?);
        self.sha = Some(sha);
        let live = !self.official_complete;
        self.parse_official(None, live, progress.part(0.4, 0.9)).await?;
        self.load_brew(enabled, progress.part(0.9, 1.0)).await
    }
}

/// Whether a newer commit of the tracked 5etools-src branch is available
/// than what's cached locally. Used to decide whether to offer an update.
pub async fn update_available() -> Result<bool, String> {
    let stored = sync::stored_sha().await?;
    let remote = sync::remote_sha().await?;
    Ok(stored.as_deref() != Some(remote.as_str()))
}

/// Whether the library is being loaded, as a memo, so that a component that
/// only needs to know that isn't rendered again with every step of the
/// progress.
pub fn use_busy() -> Memo<bool> {
    let status = use_context::<Signal<LoadStatus>>();
    use_memo(move || status.read().busy())
}
