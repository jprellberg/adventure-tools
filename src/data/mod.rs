pub mod books;
pub mod db;
mod github;
pub mod homebrew;
pub mod loader;
mod props;
pub mod snapshot;
mod sync;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::model::{
    Action, Background, BookMeta, Class, ClassFeature, Condition, Feat, Hazard, Item, Monster, Object, Other, Race,
    Spell,
};
use crate::routes::EntityKind;
use dioxus::prelude::{Signal, WritableExt};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::pins::PinId;
use crate::search::SearchIndex;

/// The full parsed reference library: every source found in the cached
/// `data/` tree, read-only. It is cached as [`snapshot::Part`]s.
#[derive(Clone, Default)]
pub struct Library {
    pub monsters: Vec<Monster>,
    pub spells: Vec<Spell>,
    pub items: Vec<Item>,
    pub item_types: Vec<ItemType>,
    pub classes: Vec<Class>,
    pub class_features: Vec<ClassFeature>,
    pub subclass_features: Vec<ClassFeature>,
    pub races: Vec<Race>,
    pub backgrounds: Vec<Background>,
    pub feats: Vec<Feat>,
    pub conditions: Vec<Condition>,
    pub objects: Vec<Object>,
    pub actions: Vec<Action>,
    pub hazards: Vec<Hazard>,
    /// Every kind that shares the minimal name/source/page/entries shape,
    /// keyed by the kind it belongs to.
    pub other: HashMap<EntityKind, Vec<Other>>,
    pub spell_lookup: SpellLookup,
    pub books: Vec<BookMeta>,
    /// The cache key of the file each book's or adventure's text is in, by
    /// its lowercased source.
    pub book_files: HashMap<String, String>,
    /// Every source of the homebrew repository, enabled or not; stored apart
    /// from the library.
    pub homebrew: Vec<homebrew::HomebrewSource>,
    /// Derived from the entities above, so it is rebuilt rather than
    /// stored (see [`Library::indexed`]).
    pub search_index: SearchIndex,
    /// Where each pinnable entity is, by its pin id; rebuilt like the search
    /// index.
    pin_index: HashMap<PinId, (EntityKind, usize)>,
}

/// One entry of `items-base.json`'s `itemType` array - only the code to
/// name mapping is used (to spell out an item's type).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ItemType {
    pub abbreviation: String,
    pub source: String,
    pub name: String,
}

/// Which classes/subclasses/etc. a spell is available to, keyed by the
/// spell's lowercased source then lowercased name (`generated/
/// gendata-spell-source-lookup.json`).
pub type SpellLookup = HashMap<String, HashMap<String, Value>>;

/// A borrowed reference into whichever typed collection an entity lives in,
/// so search/link-resolution/rendering can work generically across kinds.
pub enum EntityRef<'a> {
    Monster(&'a Monster),
    Spell(&'a Spell),
    Item(&'a Item),
    Class(&'a Class),
    /// A class or subclass feature.
    Feature(&'a ClassFeature),
    Race(&'a Race),
    Background(&'a Background),
    Feat(&'a Feat),
    Condition(&'a Condition),
    Object(&'a Object),
    Action(&'a Action),
    Hazard(&'a Hazard),
    Other(EntityKind, &'a Other),
}

impl<'a> EntityRef<'a> {
    pub fn name(&self) -> &'a str {
        match self {
            EntityRef::Monster(e) => &e.name,
            EntityRef::Spell(e) => &e.name,
            EntityRef::Item(e) => &e.name,
            EntityRef::Class(e) => &e.name,
            EntityRef::Feature(e) => e.title(),
            EntityRef::Race(e) => &e.name,
            EntityRef::Background(e) => &e.name,
            EntityRef::Feat(e) => &e.name,
            EntityRef::Condition(e) => &e.name,
            EntityRef::Object(e) => &e.name,
            EntityRef::Action(e) => &e.name,
            EntityRef::Hazard(e) => &e.name,
            EntityRef::Other(_, e) => &e.name,
        }
    }

    pub fn source(&self) -> &'a str {
        match self {
            EntityRef::Monster(e) => &e.source,
            EntityRef::Spell(e) => &e.source,
            EntityRef::Item(e) => &e.source,
            EntityRef::Class(e) => &e.source,
            EntityRef::Feature(e) => &e.source,
            EntityRef::Race(e) => &e.source,
            EntityRef::Background(e) => &e.source,
            EntityRef::Feat(e) => &e.source,
            EntityRef::Condition(e) => &e.source,
            EntityRef::Object(e) => &e.source,
            EntityRef::Action(e) => &e.source,
            EntityRef::Hazard(e) => &e.source,
            EntityRef::Other(_, e) => &e.source,
        }
    }

    /// The fields the typed struct doesn't model, for generic access.
    pub fn extra(&self) -> &'a Map<String, Value> {
        match self {
            EntityRef::Monster(e) => &e.extra,
            EntityRef::Spell(e) => &e.extra,
            EntityRef::Item(e) => &e.extra,
            EntityRef::Class(e) => &e.extra,
            EntityRef::Feature(e) => &e.extra,
            EntityRef::Race(e) => &e.extra,
            EntityRef::Background(e) => &e.extra,
            EntityRef::Feat(e) => &e.extra,
            EntityRef::Condition(e) => &e.extra,
            EntityRef::Object(e) => &e.extra,
            EntityRef::Action(e) => &e.extra,
            EntityRef::Hazard(e) => &e.extra,
            EntityRef::Other(_, e) => &e.extra,
        }
    }

    /// Extra words search matches besides the name: alternative names
    /// (`alias`, `altNames`) and, for entities that belong to another
    /// (subclasses, subraces, cards, class features), the owner's name.
    pub fn keywords(&self) -> Vec<&'a str> {
        let extra = self.extra();
        let mut words = Vec::new();
        for key in ["alias", "altNames"] {
            if let Some(Value::Array(a)) = extra.get(key) {
                words.extend(a.iter().filter_map(Value::as_str));
            }
        }
        for key in ["className", "raceName", "set", "path"] {
            if let Some(Value::String(s)) = extra.get(key) {
                words.push(s);
            }
        }
        if let EntityRef::Feature(f) = self {
            words.push(&f.class_name);
            words.extend(f.subclass_short_name.as_deref());
        }
        words
    }
}

impl Library {
    /// The library holding the entities of `parts` (not yet indexed).
    pub fn from_parts(parts: impl IntoIterator<Item = snapshot::Part>) -> Self {
        use snapshot::Part;
        let mut library = Library::default();
        for part in parts {
            match part {
                Part::Monsters(v) => library.monsters.extend(v),
                Part::Spells(v) => library.spells.extend(v),
                Part::Items(v) => library.items.extend(v),
                Part::ItemTypes(v) => library.item_types.extend(v),
                Part::Classes(v) => library.classes.extend(v),
                Part::ClassFeatures(v) => library.class_features.extend(v),
                Part::SubclassFeatures(v) => library.subclass_features.extend(v),
                Part::Races(v) => library.races.extend(v),
                Part::Backgrounds(v) => library.backgrounds.extend(v),
                Part::Feats(v) => library.feats.extend(v),
                Part::Conditions(v) => library.conditions.extend(v),
                Part::Objects(v) => library.objects.extend(v),
                Part::Actions(v) => library.actions.extend(v),
                Part::Hazards(v) => library.hazards.extend(v),
                Part::Other(kind, v) => library.other.entry(kind).or_default().extend(v),
                Part::SpellLookup(v) => library.spell_lookup.extend(v),
                Part::Books(v) => library.books.extend(v),
                Part::BookFiles(v) => library.book_files.extend(v),
            }
        }
        library
    }

    /// Adds the entities of `other` (a homebrew library) to this one's (not
    /// yet indexed).
    pub fn append(&mut self, other: Library) {
        self.monsters.extend(other.monsters);
        self.spells.extend(other.spells);
        self.items.extend(other.items);
        self.item_types.extend(other.item_types);
        self.classes.extend(other.classes);
        self.class_features.extend(other.class_features);
        self.subclass_features.extend(other.subclass_features);
        self.races.extend(other.races);
        self.backgrounds.extend(other.backgrounds);
        self.feats.extend(other.feats);
        self.conditions.extend(other.conditions);
        self.objects.extend(other.objects);
        self.actions.extend(other.actions);
        self.hazards.extend(other.hazards);
        for (kind, others) in other.other {
            self.other.entry(kind).or_default().extend(others);
        }
        self.spell_lookup.extend(other.spell_lookup);
        self.books.extend(other.books);
        self.book_files.extend(other.book_files);
    }

    /// Keeps only the entities of the sources `keep` accepts (by code).
    pub fn retain_sources(&mut self, keep: impl Fn(&str) -> bool) {
        self.monsters.retain(|e| keep(&e.source));
        self.spells.retain(|e| keep(&e.source));
        self.items.retain(|e| keep(&e.source));
        self.item_types.retain(|e| keep(&e.source));
        self.classes.retain(|e| keep(&e.source));
        self.class_features.retain(|e| keep(&e.source));
        self.subclass_features.retain(|e| keep(&e.source));
        self.races.retain(|e| keep(&e.source));
        self.backgrounds.retain(|e| keep(&e.source));
        self.feats.retain(|e| keep(&e.source));
        self.conditions.retain(|e| keep(&e.source));
        self.objects.retain(|e| keep(&e.source));
        self.actions.retain(|e| keep(&e.source));
        self.hazards.retain(|e| keep(&e.source));
        for others in self.other.values_mut() {
            others.retain(|e| keep(&e.source));
        }
        self.spell_lookup.retain(|source, _| keep(source));
        self.books.retain(|b| keep(&b.source));
        self.book_files.retain(|source, _| keep(source));
    }

    /// Builds the search and pin indexes; every constructor of a usable
    /// library (parsing, decoding a snapshot) ends with this.
    pub fn indexed(mut self) -> Self {
        self.search_index = SearchIndex::build(&self);
        let mut pin_index = HashMap::new();
        for kind in EntityKind::all() {
            for (position, entity) in self.entities_of(kind).enumerate() {
                pin_index
                    .entry(PinId::new(kind, entity.source(), entity.name()))
                    .or_insert((kind, position));
            }
        }
        self.pin_index = pin_index;
        self
    }

    /// The entity a pin refers to, if the library has it.
    pub fn pinned(&self, id: PinId) -> Option<(EntityKind, EntityRef<'_>)> {
        let (kind, position) = *self.pin_index.get(&id)?;
        Some((kind, self.entity_at(kind, position)?))
    }

    /// The entity at `position` in the iteration order of `entities_of(kind)`.
    pub fn entity_at(&self, kind: EntityKind, position: usize) -> Option<EntityRef<'_>> {
        Some(match kind {
            EntityKind::Bestiary => EntityRef::Monster(self.monsters.get(position)?),
            EntityKind::Spells => EntityRef::Spell(self.spells.get(position)?),
            EntityKind::Items => EntityRef::Item(self.items.get(position)?),
            EntityKind::Classes => EntityRef::Class(self.classes.get(position)?),
            EntityKind::ClassFeatures => EntityRef::Feature(self.class_features.get(position)?),
            EntityKind::SubclassFeatures => EntityRef::Feature(self.subclass_features.get(position)?),
            EntityKind::Races => EntityRef::Race(self.races.get(position)?),
            EntityKind::Backgrounds => EntityRef::Background(self.backgrounds.get(position)?),
            EntityKind::Feats => EntityRef::Feat(self.feats.get(position)?),
            EntityKind::Conditions => EntityRef::Condition(self.conditions.get(position)?),
            EntityKind::Objects => EntityRef::Object(self.objects.get(position)?),
            EntityKind::Actions => EntityRef::Action(self.actions.get(position)?),
            EntityKind::Hazards => EntityRef::Hazard(self.hazards.get(position)?),
            other => EntityRef::Other(other, self.other.get(&other)?.get(position)?),
        })
    }

    pub fn entities_of(&self, kind: EntityKind) -> Box<dyn Iterator<Item = EntityRef<'_>> + '_> {
        match kind {
            EntityKind::Bestiary => Box::new(self.monsters.iter().map(EntityRef::Monster)),
            EntityKind::Spells => Box::new(self.spells.iter().map(EntityRef::Spell)),
            EntityKind::Items => Box::new(self.items.iter().map(EntityRef::Item)),
            EntityKind::Classes => Box::new(self.classes.iter().map(EntityRef::Class)),
            EntityKind::ClassFeatures => Box::new(self.class_features.iter().map(EntityRef::Feature)),
            EntityKind::SubclassFeatures => Box::new(self.subclass_features.iter().map(EntityRef::Feature)),
            EntityKind::Races => Box::new(self.races.iter().map(EntityRef::Race)),
            EntityKind::Backgrounds => Box::new(self.backgrounds.iter().map(EntityRef::Background)),
            EntityKind::Feats => Box::new(self.feats.iter().map(EntityRef::Feat)),
            EntityKind::Conditions => Box::new(self.conditions.iter().map(EntityRef::Condition)),
            EntityKind::Objects => Box::new(self.objects.iter().map(EntityRef::Object)),
            EntityKind::Actions => Box::new(self.actions.iter().map(EntityRef::Action)),
            EntityKind::Hazards => Box::new(self.hazards.iter().map(EntityRef::Hazard)),
            other => Box::new(
                self.other
                    .get(&other)
                    .into_iter()
                    .flatten()
                    .map(move |o| EntityRef::Other(other, o)),
            ),
        }
    }

    /// Case-insensitive lookup, used both to resolve routes and to resolve
    /// `{@tag name|source}` markup - 5etools authors write these names
    /// casually (e.g. `{@creature air elemental}`), unlike routes which
    /// come from an exact name already in hand. `source` is matched
    /// case-insensitively too, and ignored (searching all sources) when
    /// absent - a reasonable simplification of 5etools' more elaborate
    /// default-source rules.
    pub fn find_ci(&self, kind: EntityKind, source: Option<&str>, name: &str) -> Option<EntityRef<'_>> {
        self.entities_of(kind)
            .find(|e| e.name().eq_ignore_ascii_case(name) && source.is_none_or(|s| e.source().eq_ignore_ascii_case(s)))
    }

    /// [`Self::find_ci`] for link markup: with no explicit `source`, a match
    /// from a source that is switched off (a 2014 core rulebook under 2024
    /// rules, ...) loses to one from a source that is `shown`, falling back
    /// to the hidden one only when it's the sole match.
    pub fn find_preferring(
        &self,
        kind: EntityKind,
        source: Option<&str>,
        name: &str,
        shown: impl Fn(&str) -> bool,
    ) -> Option<EntityRef<'_>> {
        let mut matches = self.entities_of(kind).filter(|e| {
            e.name().eq_ignore_ascii_case(name) && source.is_none_or(|s| e.source().eq_ignore_ascii_case(s))
        });
        let first = matches.next()?;
        if source.is_some() || shown(first.source()) {
            return Some(first);
        }
        Some(matches.find(|e| shown(e.source())).unwrap_or(first))
    }

    /// The book printed under `source`.
    pub fn book(&self, source: &str) -> Option<&Other> {
        self.other
            .get(&EntityKind::Books)?
            .iter()
            .find(|b| b.source.eq_ignore_ascii_case(source))
    }

    /// The full title of a source code, where known - for the source tag's tooltip.
    pub fn source_full_name(&self, code: &str) -> Option<&str> {
        self.books
            .iter()
            .find(|b| b.source.eq_ignore_ascii_case(code))
            .map(|b| b.name.as_str())
            .or_else(|| {
                self.homebrew
                    .iter()
                    .find(|s| s.code.eq_ignore_ascii_case(code))
                    .map(|s| s.title.as_str())
            })
    }

    /// Whether `code` is a source of the homebrew repository.
    pub fn is_homebrew(&self, code: &str) -> bool {
        self.homebrew.iter().any(|s| s.code.eq_ignore_ascii_case(code))
    }

    /// What a source's tag says: its code, or a homebrew source's
    /// abbreviation (its code tends to be long).
    pub fn source_label<'a>(&'a self, code: &'a str) -> &'a str {
        self.homebrew
            .iter()
            .find(|s| s.code.eq_ignore_ascii_case(code))
            .map_or(code, |s| s.abbreviation.as_str())
    }
}

/// The core rulebooks, in either edition, called out with their own
/// source-tag color since nearly every card traces back to
/// one of them.
pub fn is_base_source(code: &str) -> bool {
    matches!(
        code.to_ascii_uppercase().as_str(),
        "PHB" | "DMG" | "MM" | "XPHB" | "XDMG" | "XMM"
    )
}

/// The core rulebooks the given 2014/2024 ruleset selection hides. Only the
/// core rulebooks have both a 2014 and a 2024 edition in the corpus.
pub fn ruleset_excluded_sources(use_2024: bool) -> &'static [&'static str] {
    if use_2024 {
        &["PHB", "DMG", "MM"]
    } else {
        &["XPHB", "XDMG", "XMM"]
    }
}

/// Whether a newer commit of the tracked 5etools-src branch is available
/// than what's cached locally. Used to decide whether to show the update
/// icon button.
pub async fn update_available() -> Result<bool, String> {
    let stored = sync::stored_sha().await?;
    let remote = sync::remote_sha().await?;
    Ok(stored.as_deref() != Some(remote.as_str()))
}

/// Loads the library with the `enabled` homebrew sources (lowercased codes):
/// if no data is cached yet, downloads the full `data/` tree and the
/// homebrew index first, and downloads the homebrew files that are missing
/// (reporting progress); then loads the cached library snapshot, preparing
/// (parsing and saving) it first when there is none for this data, homebrew
/// and build. With `first`, the parts of the snapshot a page showing an
/// entity of that kind needs are decoded first and handed to `publish` as
/// a library of their own (see [`snapshot::load`]). It doesn't check for
/// updates - that's a separate, explicit action (see [`update_available`]
/// and [`resync_and_reload`]).
pub async fn load_library(
    enabled: BTreeSet<String>,
    mut progress: Signal<String>,
    first: Option<EntityKind>,
    publish: impl FnMut(Library),
) -> Result<Library, String> {
    let stored = sync::stored_sha().await?;
    let sha = match stored {
        Some(sha) if sync::cached_file_count().await? > 0 => sha,
        _ => {
            progress.set("Checking for updates...".to_string());
            let sha = sync::remote_sha().await?;
            sync::sync_files(&sha, progress).await?;
            sha
        }
    };
    let index = match homebrew::stored_index().await? {
        Some(index) => index,
        None => {
            progress.set("Fetching the homebrew index...".to_string());
            homebrew::sync_index().await?
        }
    };
    finish_loading(&sha, index, enabled, progress, first, publish).await
}

/// Downloads what changed in the latest `data/` tree, the homebrew index and
/// the enabled homebrew sources, and prepares the library from them - the
/// action behind the update icon button.
pub async fn resync_and_reload(enabled: BTreeSet<String>, mut progress: Signal<String>) -> Result<Library, String> {
    progress.set("Checking for updates...".to_string());
    let sha = sync::remote_sha().await?;
    sync::sync_files(&sha, progress).await?;
    progress.set("Fetching the homebrew index...".to_string());
    let index = homebrew::sync_index().await?;
    finish_loading(&sha, index, enabled, progress, None, |_| {}).await
}

/// Brings the homebrew files in line with `enabled`, then loads the
/// libraries of the `data/` files and of the homebrew from their snapshots
/// (see [`load_library`] for `first` and `publish`), preparing each when
/// there is none for this data, homebrew and build, and joins them.
async fn finish_loading(
    sha: &str,
    index: Vec<homebrew::HomebrewSource>,
    enabled: BTreeSet<String>,
    mut progress: Signal<String>,
    first: Option<EntityKind>,
    mut publish: impl FnMut(Library),
) -> Result<Library, String> {
    homebrew::sync_files(&index, &enabled, progress).await?;
    let brew = homebrew_library(sha, enabled, progress).await?;
    progress.set("Loading library...".to_string());
    let joined = |mut library: Library, brew: Library| {
        library.append(brew);
        library.homebrew = index.clone();
        library.indexed()
    };
    let early = |library: Library| publish(joined(library, brew.clone()));
    let library = match snapshot::load(&snapshot::OFFICIAL, sha, first, early).await? {
        Some(library) => library,
        None => {
            let library = loader::parse_library(progress).await?;
            progress.set("Caching the prepared library...".to_string());
            // The snapshot only speeds up later starts, so failing to save it
            // (e.g. storage quota) must not fail this one.
            let _ = snapshot::save(&snapshot::OFFICIAL, &library, sha).await;
            library
        }
    };
    Ok(joined(library, brew))
}

/// The library of the `enabled` homebrew sources (lowercased codes), from
/// its snapshot, or parsed (and saved) when there is none for this data,
/// homebrew and build. Its files must be cached (see
/// [`homebrew::sync_files`]).
async fn homebrew_library(
    sha: &str,
    enabled: BTreeSet<String>,
    mut progress: Signal<String>,
) -> Result<Library, String> {
    if enabled.is_empty() {
        return Ok(Library::default());
    }
    let mut hasher = DefaultHasher::new();
    enabled.hash(&mut hasher);
    let mut files: Vec<(String, u64)> = homebrew::stored_files().await?.into_iter().collect();
    files.sort();
    files.hash(&mut hasher);
    let key = format!("{sha}:{:x}", hasher.finish());
    if let Some(library) = snapshot::load(&snapshot::HOMEBREW, &key, None, |_| {}).await? {
        return Ok(library);
    }
    let library = loader::parse_homebrew(enabled, progress).await?;
    progress.set("Caching the prepared homebrew...".to_string());
    let _ = snapshot::save(&snapshot::HOMEBREW, &library, &key).await;
    Ok(library)
}

/// `current` with the `enabled` homebrew sources (lowercased codes) in
/// place of those it has: downloads the files that are missing and loads
/// the homebrew's library (see [`homebrew_library`]), leaving the library
/// of the `data/` files as it is.
pub async fn reload_homebrew(
    current: &Library,
    enabled: BTreeSet<String>,
    mut progress: Signal<String>,
) -> Result<Library, String> {
    let sha = sync::stored_sha().await?.ok_or("no data is cached")?;
    homebrew::sync_files(&current.homebrew, &enabled, progress).await?;
    let brew = homebrew_library(&sha, enabled, progress).await?;
    progress.set("Loading library...".to_string());
    pause().await;
    let codes: HashSet<String> = current.homebrew.iter().map(|s| s.code.to_lowercase()).collect();
    let mut library = current.clone();
    library.retain_sources(|code| !codes.contains(&code.to_lowercase()));
    library.append(brew);
    Ok(library.indexed())
}

/// Lets the page handle what happened during a long task. A message to
/// itself rather than a timeout, which a browser delays to a second in a
/// tab in the background (a link opened in a new tab, say).
pub(crate) async fn pause() {
    let message =
        "new Promise(r => { const c = new MessageChannel(); c.port1.onmessage = () => r(); c.port2.postMessage(0); })";
    if let Ok(promise) = js_sys::eval(message) {
        let _ = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::from(promise)).await;
    }
}

/// The chapters of the book or adventure `id`, read from the cached file at
/// `path`: its text is far larger than the rest of the library, so it is
/// parsed only when its page is opened.
pub async fn load_book(path: &str, id: &str) -> Result<Vec<Value>, String> {
    let raw = db::get(db::STORE_FILES, path)
        .await?
        .ok_or_else(|| format!("{path} missing from the local data cache"))?;
    let mut file: Value = serde_json::from_str(&raw).map_err(|e| format!("parsing {path}: {e}"))?;
    Ok(loader::take_chapters(&mut file, id))
}
