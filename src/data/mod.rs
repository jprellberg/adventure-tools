pub mod books;
pub mod db;
mod github;
pub mod homebrew;
pub mod load;
pub mod loader;
mod props;
pub mod snapshot;
mod sync;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::model::{
    Action, Background, BookMeta, Class, ClassFeature, Condition, Feat, Hazard, Item, Monster, Object, Other, Race,
    Spell,
};
use crate::routes::EntityKind;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::pins::PinId;
use crate::search::{BucketIndex, SearchIndex};

/// How many buckets the stored library of the `data/` files is split into,
/// by the hash of each entity's kind, source and name (its [`PinId`]), so
/// that the bucket of a given entity can be read before the others.
pub const BUCKETS: u16 = 256;

/// The entities of a library, or of a part of it, by kind.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Entities {
    pub monsters: Vec<Monster>,
    pub spells: Vec<Spell>,
    pub items: Vec<Item>,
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
}

/// What a library holds besides its entities: the lookups the statblocks
/// rely on and the list of books.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Common {
    pub item_types: Vec<ItemType>,
    pub spell_lookup: SpellLookup,
    pub books: Vec<BookMeta>,
    /// The cache key of the file each book's or adventure's text is in, by
    /// its lowercased source.
    pub book_files: HashMap<String, String>,
}

/// A part of the library: some of its entities, with their search index.
pub struct Bucket {
    pub entities: Entities,
    pub index: BucketIndex,
}

impl Bucket {
    /// Indexes `entities`, whose spells' classes are looked up in `lookup`.
    pub fn new(entities: Entities, lookup: &SpellLookup) -> Self {
        let index = BucketIndex::build(&entities, lookup);
        Bucket { entities, index }
    }
}

/// The parsed reference library, read-only: whatever parts of it are
/// loaded so far. Its parts are shared, so a library with one more part is
/// cheap to make.
#[derive(Clone, Default)]
pub struct Library {
    /// The [`Common`] of the `data/` files and of each homebrew file.
    commons: Vec<Arc<Common>>,
    /// Every source of the homebrew repository, enabled or not; stored apart
    /// from the library.
    pub homebrew: Arc<Vec<homebrew::HomebrewSource>>,
    buckets: Vec<Arc<Bucket>>,
    /// The positions in `buckets` of the buckets holding the entities of
    /// each bucket number; `unnumbered` those that may hold any.
    numbered: HashMap<u16, Vec<usize>>,
    unnumbered: Vec<usize>,
    /// What the filter menu offers, merged from the buckets' indexes.
    pub search_index: SearchIndex,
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

    /// The entity's id, which also names its bucket.
    pub fn id(&self, kind: EntityKind) -> PinId {
        PinId::new(kind, self.source(), self.name())
    }
}

/// Moves the entities of `items` into the bucket of each one's id.
fn split_into<T>(
    items: Vec<T>,
    kind: EntityKind,
    as_ref: impl Fn(&T) -> EntityRef<'_>,
    buckets: &mut BTreeMap<u16, Entities>,
    field: impl Fn(&mut Entities) -> &mut Vec<T>,
) {
    for item in items {
        let bucket = as_ref(&item).id(kind).bucket();
        field(buckets.entry(bucket).or_default()).push(item);
    }
}

impl Entities {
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

    /// Adds the entities of `other` to these.
    pub fn append(&mut self, other: Entities) {
        self.monsters.extend(other.monsters);
        self.spells.extend(other.spells);
        self.items.extend(other.items);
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
    }

    /// Keeps only the entities of the sources `keep` accepts (by code).
    pub fn retain_sources(&mut self, keep: impl Fn(&str) -> bool) {
        self.monsters.retain(|e| keep(&e.source));
        self.spells.retain(|e| keep(&e.source));
        self.items.retain(|e| keep(&e.source));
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
    }

    /// The entities split into the [`BUCKETS`] buckets of their ids (only
    /// those that hold any).
    pub fn split(self) -> BTreeMap<u16, Entities> {
        let mut out = BTreeMap::new();
        split_into(
            self.monsters,
            EntityKind::Bestiary,
            |e| EntityRef::Monster(e),
            &mut out,
            |e| &mut e.monsters,
        );
        split_into(
            self.spells,
            EntityKind::Spells,
            |e| EntityRef::Spell(e),
            &mut out,
            |e| &mut e.spells,
        );
        split_into(
            self.items,
            EntityKind::Items,
            |e| EntityRef::Item(e),
            &mut out,
            |e| &mut e.items,
        );
        split_into(
            self.classes,
            EntityKind::Classes,
            |e| EntityRef::Class(e),
            &mut out,
            |e| &mut e.classes,
        );
        split_into(
            self.class_features,
            EntityKind::ClassFeatures,
            |e| EntityRef::Feature(e),
            &mut out,
            |e| &mut e.class_features,
        );
        split_into(
            self.subclass_features,
            EntityKind::SubclassFeatures,
            |e| EntityRef::Feature(e),
            &mut out,
            |e| &mut e.subclass_features,
        );
        split_into(
            self.races,
            EntityKind::Races,
            |e| EntityRef::Race(e),
            &mut out,
            |e| &mut e.races,
        );
        split_into(
            self.backgrounds,
            EntityKind::Backgrounds,
            |e| EntityRef::Background(e),
            &mut out,
            |e| &mut e.backgrounds,
        );
        split_into(
            self.feats,
            EntityKind::Feats,
            |e| EntityRef::Feat(e),
            &mut out,
            |e| &mut e.feats,
        );
        split_into(
            self.conditions,
            EntityKind::Conditions,
            |e| EntityRef::Condition(e),
            &mut out,
            |e| &mut e.conditions,
        );
        split_into(
            self.objects,
            EntityKind::Objects,
            |e| EntityRef::Object(e),
            &mut out,
            |e| &mut e.objects,
        );
        split_into(
            self.actions,
            EntityKind::Actions,
            |e| EntityRef::Action(e),
            &mut out,
            |e| &mut e.actions,
        );
        split_into(
            self.hazards,
            EntityKind::Hazards,
            |e| EntityRef::Hazard(e),
            &mut out,
            |e| &mut e.hazards,
        );
        for (kind, others) in self.other {
            split_into(
                others,
                kind,
                |o| EntityRef::Other(kind, o),
                &mut out,
                |e| e.other.entry(kind).or_default(),
            );
        }
        out
    }
}

impl Common {
    pub fn is_empty(&self) -> bool {
        self.item_types.is_empty()
            && self.spell_lookup.is_empty()
            && self.books.is_empty()
            && self.book_files.is_empty()
    }

    /// Adds what `other` holds to this.
    pub fn append(&mut self, other: Common) {
        self.item_types.extend(other.item_types);
        self.spell_lookup.extend(other.spell_lookup);
        self.books.extend(other.books);
        self.book_files.extend(other.book_files);
    }

    /// Keeps only what belongs to the sources `keep` accepts (by code).
    pub fn retain_sources(&mut self, keep: impl Fn(&str) -> bool) {
        self.item_types.retain(|e| keep(&e.source));
        self.spell_lookup.retain(|source, _| keep(source));
        self.books.retain(|b| keep(&b.source));
        self.book_files.retain(|source, _| keep(source));
    }
}

impl Library {
    /// The library of the given parts: `buckets` with the bucket number of
    /// the entities each holds, or `None` for one that may hold any.
    pub fn new(
        commons: Vec<Arc<Common>>,
        homebrew: Arc<Vec<homebrew::HomebrewSource>>,
        buckets: Vec<(Option<u16>, Arc<Bucket>)>,
    ) -> Self {
        let mut numbered: HashMap<u16, Vec<usize>> = HashMap::new();
        let mut unnumbered = Vec::new();
        for (position, (number, _)) in buckets.iter().enumerate() {
            match number {
                Some(number) => numbered.entry(*number).or_default().push(position),
                None => unnumbered.push(position),
            }
        }
        let buckets: Vec<Arc<Bucket>> = buckets.into_iter().map(|(_, bucket)| bucket).collect();
        let search_index = SearchIndex::merge(buckets.iter().map(|b| &b.index));
        Library {
            commons,
            homebrew,
            buckets,
            numbered,
            unnumbered,
            search_index,
        }
    }

    /// The library of everything `common` and `entities` hold, in one
    /// bucket.
    #[cfg(test)]
    pub fn whole(common: Common, entities: Entities) -> Self {
        let bucket = Arc::new(Bucket::new(entities, &common.spell_lookup));
        Library::new(vec![Arc::new(common)], Arc::default(), vec![(None, bucket)])
    }

    /// The [`Common`] parts of the library.
    #[cfg(test)]
    pub fn commons(&self) -> &[Arc<Common>] {
        &self.commons
    }

    /// Every part of the library, in order.
    pub fn buckets(&self) -> &[Arc<Bucket>] {
        &self.buckets
    }

    /// The buckets that may hold the entity with the given id.
    fn candidates(&self, id: PinId) -> impl Iterator<Item = &Bucket> {
        let numbered = self.numbered.get(&id.bucket()).into_iter().flatten();
        numbered.chain(&self.unnumbered).map(|i| &*self.buckets[*i])
    }

    /// The entity a pin refers to, if the library has it.
    pub fn pinned(&self, id: PinId) -> Option<(EntityKind, EntityRef<'_>)> {
        self.candidates(id).find_map(|bucket| {
            let (kind, position) = *bucket.index.ids.get(&id)?;
            Some((kind, bucket.entities.entity_at(kind, position)?))
        })
    }

    pub fn entities_of(&self, kind: EntityKind) -> impl Iterator<Item = EntityRef<'_>> {
        self.buckets.iter().flat_map(move |b| b.entities.entities_of(kind))
    }

    pub fn class_features(&self) -> impl Iterator<Item = &ClassFeature> {
        self.buckets.iter().flat_map(|b| &b.entities.class_features)
    }

    pub fn subclass_features(&self) -> impl Iterator<Item = &ClassFeature> {
        self.buckets.iter().flat_map(|b| &b.entities.subclass_features)
    }

    pub fn item_types(&self) -> impl Iterator<Item = &ItemType> {
        self.commons.iter().flat_map(|c| &c.item_types)
    }

    pub fn books(&self) -> impl Iterator<Item = &BookMeta> {
        self.commons.iter().flat_map(|c| &c.books)
    }

    /// Who can cast the spell `name` of `source`, from the spell source
    /// lookup.
    pub fn spell_sources(&self, source: &str, name: &str) -> Option<&Value> {
        let (source, name) = (source.to_lowercase(), name.to_lowercase());
        self.commons
            .iter()
            .find_map(|c| c.spell_lookup.get(&source)?.get(&name))
    }

    /// The cache key of the file the text of the book of `source` is in.
    pub fn book_file(&self, source: &str) -> Option<&str> {
        let source = source.to_lowercase();
        self.commons
            .iter()
            .find_map(|c| c.book_files.get(&source))
            .map(String::as_str)
    }

    /// Case-insensitive lookup, used both to resolve routes and to resolve
    /// `{@tag name|source}` markup - 5etools authors write these names
    /// casually (e.g. `{@creature air elemental}`), unlike routes which
    /// come from an exact name already in hand. `source` is matched
    /// case-insensitively too, and ignored (searching all sources) when
    /// absent - a reasonable simplification of 5etools' more elaborate
    /// default-source rules. With a source, only the buckets its id names
    /// are looked in.
    pub fn find_ci(&self, kind: EntityKind, source: Option<&str>, name: &str) -> Option<EntityRef<'_>> {
        let matches = |e: &EntityRef| {
            e.name().eq_ignore_ascii_case(name) && source.is_none_or(|s| e.source().eq_ignore_ascii_case(s))
        };
        let Some(source) = source else {
            return self.entities_of(kind).find(matches);
        };
        let id = PinId::new(kind, source, name);
        if let Some((found, entity)) = self.pinned(id) {
            if found == kind && matches(&entity) {
                return Some(entity);
            }
        }
        // Another entity with the same id took its place in the index.
        self.candidates(id)
            .flat_map(|b| b.entities.entities_of(kind))
            .find(matches)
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
        if source.is_some() {
            return self.find_ci(kind, source, name);
        }
        let mut matches = self.entities_of(kind).filter(|e| e.name().eq_ignore_ascii_case(name));
        let first = matches.next()?;
        if shown(first.source()) {
            return Some(first);
        }
        Some(matches.find(|e| shown(e.source())).unwrap_or(first))
    }

    /// The book printed under `source`.
    pub fn book(&self, source: &str) -> Option<&Other> {
        let id = self
            .books()
            .find(|b| b.source.eq_ignore_ascii_case(source))
            .map(|b| PinId::new(EntityKind::Books, &b.source, &b.name));
        if let Some(EntityRef::Other(_, book)) = id.and_then(|id| self.pinned(id)).map(|(_, e)| e) {
            return Some(book);
        }
        self.entities_of(EntityKind::Books).find_map(|e| match e {
            EntityRef::Other(_, book) if book.source.eq_ignore_ascii_case(source) => Some(book),
            _ => None,
        })
    }

    /// The full title of a source code, where known - for the source tag's tooltip.
    pub fn source_full_name(&self, code: &str) -> Option<&str> {
        self.books()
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

/// Lets the page render a frame and handle what that brings about (a card
/// scrolled into view builds its body), or waits a moment where no frame
/// comes (a tab in the background).
pub(crate) async fn settle() {
    let frame = "new Promise(r => { requestAnimationFrame(() => setTimeout(r, 0)); setTimeout(r, 100); })";
    if let Ok(promise) = js_sys::eval(frame) {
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
