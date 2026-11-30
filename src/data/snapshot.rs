//! The prepared library as a cached snapshot: parsing and resolving the
//! downloaded files into a [`Library`] is the expensive part of startup, so
//! its result is serialized once (MessagePack, which - unlike bincode or
//! postcard - handles the self-describing `serde_json::Value`s the model
//! keeps) and every later start just deserializes it.
//!
//! The snapshot is stored as [`Part`]s of at most [`PART_SIZE`] entities,
//! each under a key naming its collection, and decoded one part at a time
//! with a pause in between, so that the page stays responsive meanwhile. The
//! parts a page needs (the collections of the entity a direct link shows)
//! are decoded first, into a library of their own that the page can show
//! until the rest is decoded.
//!
//! The libraries of the `data/` files and of the enabled homebrew are
//! snapshots of their own ([`OFFICIAL`], [`HOMEBREW`]). A snapshot is valid
//! for one data key (the synced commit sha, and for the homebrew the sources
//! and file versions loaded) *and* one fingerprint of the code that prepares
//! the library (`build.rs`), so changing either discards it and the library
//! is prepared again from the cached files.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{db, pause, ItemType, Library, SpellLookup};
use crate::model::{
    Action, Background, BookMeta, Class, ClassFeature, Condition, Feat, Hazard, Item, Monster, Object, Other, Race,
    Spell,
};
use crate::routes::EntityKind;

/// Where a snapshot is stored: the object store of its parts, and the
/// `STORE_META` key of the key it was saved for.
pub struct Store {
    parts: &'static str,
    key: &'static str,
}

/// The library of the `data/` files.
pub const OFFICIAL: Store = Store {
    parts: db::STORE_SNAPSHOT,
    key: "snapshot_key",
};

/// The library of the enabled homebrew sources.
pub const HOMEBREW: Store = Store {
    parts: db::STORE_HOMEBREW_SNAPSHOT,
    key: "homebrew_snapshot_key",
};

/// How many entities one part of the snapshot holds at most.
const PART_SIZE: usize = 500;

/// One part of the snapshot: a slice of one of the library's collections.
#[derive(Clone, Serialize, Deserialize)]
pub enum Part {
    Monsters(Vec<Monster>),
    Spells(Vec<Spell>),
    Items(Vec<Item>),
    ItemTypes(Vec<ItemType>),
    Classes(Vec<Class>),
    ClassFeatures(Vec<ClassFeature>),
    SubclassFeatures(Vec<ClassFeature>),
    Races(Vec<Race>),
    Backgrounds(Vec<Background>),
    Feats(Vec<Feat>),
    Conditions(Vec<Condition>),
    Objects(Vec<Object>),
    Actions(Vec<Action>),
    Hazards(Vec<Hazard>),
    Other(EntityKind, Vec<Other>),
    SpellLookup(SpellLookup),
    Books(Vec<BookMeta>),
    BookFiles(HashMap<String, String>),
}

impl Part {
    /// The collection the part belongs to, which its key starts with.
    fn collection(&self) -> String {
        let name = match self {
            Part::Monsters(_) => "monsters",
            Part::Spells(_) => "spells",
            Part::Items(_) => "items",
            Part::ItemTypes(_) => "itemtypes",
            Part::Classes(_) => "classes",
            Part::ClassFeatures(_) => "classfeatures",
            Part::SubclassFeatures(_) => "subclassfeatures",
            Part::Races(_) => "races",
            Part::Backgrounds(_) => "backgrounds",
            Part::Feats(_) => "feats",
            Part::Conditions(_) => "conditions",
            Part::Objects(_) => "objects",
            Part::Actions(_) => "actions",
            Part::Hazards(_) => "hazards",
            Part::Other(kind, _) => return format!("other-{kind}"),
            Part::SpellLookup(_) => "spelllookup",
            Part::Books(_) => "booklist",
            Part::BookFiles(_) => "bookfiles",
        };
        name.to_string()
    }
}

/// Splits a collection into parts of at most [`PART_SIZE`] entities.
fn chunked<T: Clone>(items: &[T], part: impl Fn(Vec<T>) -> Part) -> Vec<Part> {
    items.chunks(PART_SIZE).map(|chunk| part(chunk.to_vec())).collect()
}

/// The library as parts.
pub fn parts(library: &Library) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    parts.extend(chunked(&library.monsters, Part::Monsters));
    parts.extend(chunked(&library.spells, Part::Spells));
    parts.extend(chunked(&library.items, Part::Items));
    parts.push(Part::ItemTypes(library.item_types.clone()));
    parts.extend(chunked(&library.classes, Part::Classes));
    parts.extend(chunked(&library.class_features, Part::ClassFeatures));
    parts.extend(chunked(&library.subclass_features, Part::SubclassFeatures));
    parts.extend(chunked(&library.races, Part::Races));
    parts.extend(chunked(&library.backgrounds, Part::Backgrounds));
    parts.extend(chunked(&library.feats, Part::Feats));
    parts.extend(chunked(&library.conditions, Part::Conditions));
    parts.extend(chunked(&library.objects, Part::Objects));
    parts.extend(chunked(&library.actions, Part::Actions));
    parts.extend(chunked(&library.hazards, Part::Hazards));
    for (kind, others) in &library.other {
        parts.extend(chunked(others, |chunk| Part::Other(*kind, chunk)));
    }
    parts.push(Part::SpellLookup(library.spell_lookup.clone()));
    parts.push(Part::Books(library.books.clone()));
    parts.push(Part::BookFiles(library.book_files.clone()));
    parts
}

/// Whether a page showing an entity of `kind` needs the parts of
/// `collection`: those of the kind itself and those its rendering looks
/// things up in. Every page needs the book list, which names the sources.
fn needed_for(kind: EntityKind, collection: &str) -> bool {
    let needed: &[&str] = match kind {
        EntityKind::Bestiary => &["monsters", "other-legendarygroups"],
        EntityKind::Spells => &["spells", "spelllookup"],
        EntityKind::Items => &["items", "itemtypes", "other-itemproperties", "other-itemmasteries"],
        EntityKind::Classes | EntityKind::Subclasses | EntityKind::ClassFeatures | EntityKind::SubclassFeatures => {
            &["classes", "classfeatures", "subclassfeatures", "other-subclasses"]
        }
        EntityKind::Races => &["races"],
        EntityKind::Backgrounds => &["backgrounds"],
        EntityKind::Feats => &["feats"],
        EntityKind::Conditions => &["conditions"],
        EntityKind::Objects => &["objects"],
        EntityKind::Actions => &["actions"],
        EntityKind::Hazards => &["hazards"],
        EntityKind::Books => &["other-books", "bookfiles"],
        _ => &[],
    };
    collection == "booklist" || needed.contains(&collection) || collection == format!("other-{kind}")
}

pub fn encode(part: &Part) -> Result<Vec<u8>, String> {
    rmp_serde::to_vec_named(part).map_err(|e| format!("serializing the library: {e}"))
}

pub fn decode(bytes: &[u8]) -> Result<Part, String> {
    rmp_serde::from_slice(bytes).map_err(|e| format!("reading the cached library: {e}"))
}

fn snapshot_key(data_key: &str) -> String {
    format!("{}:{data_key}", env!("SOURCE_FINGERPRINT"))
}

/// The library cached in `store` for `data_key`, if one was saved for this
/// build, decoded a part at a time (not indexed). With `first`, the parts a
/// page showing an entity of that kind needs are decoded first and handed
/// to `publish` as a library of their own before the rest is decoded.
pub async fn load(
    store: &Store,
    data_key: &str,
    first: Option<EntityKind>,
    mut publish: impl FnMut(Library),
) -> Result<Option<Library>, String> {
    if db::get(db::STORE_META, store.key).await?.as_deref() != Some(&snapshot_key(data_key)) {
        return Ok(None);
    }
    let stored = db::get_all_bytes(store.parts).await?;
    if stored.is_empty() {
        return Ok(None);
    }
    let collection = |key: &str| key.split('/').next().unwrap_or_default().to_string();
    let (early, late): (Vec<_>, Vec<_>) = stored
        .into_iter()
        .partition(|(key, _)| first.is_some_and(|kind| needed_for(kind, &collection(key))));
    let mut parts = Vec::new();
    for (_, bytes) in &early {
        // An unreadable snapshot is just a cache miss.
        let Ok(part) = decode(bytes) else { return Ok(None) };
        parts.push(part);
        pause().await;
    }
    if !early.is_empty() {
        publish(Library::from_parts(parts.clone()));
        pause().await;
    }
    for (_, bytes) in &late {
        let Ok(part) = decode(bytes) else { return Ok(None) };
        parts.push(part);
        pause().await;
    }
    Ok(Some(Library::from_parts(parts)))
}

/// Caches `library` in `store` for `data_key`, encoding a part at a time.
pub async fn save(store: &Store, library: &Library, data_key: &str) -> Result<(), String> {
    let mut stored = Vec::new();
    for (i, part) in parts(library).iter().enumerate() {
        stored.push((format!("{}/{i:05}", part.collection()), encode(part)?));
        pause().await;
    }
    // Invalidate first so a failure midway can't leave a key that vouches
    // for bytes that were never written.
    db::put(db::STORE_META, store.key, "").await?;
    db::replace_all_bytes(store.parts, stored).await?;
    db::put(db::STORE_META, store.key, &snapshot_key(data_key)).await
}

#[cfg(test)]
mod tests {
    use super::needed_for;
    use crate::routes::EntityKind;

    #[test]
    fn a_page_first_needs_its_kind_and_what_it_looks_up() {
        assert!(needed_for(EntityKind::Spells, "spells"));
        assert!(needed_for(EntityKind::Spells, "spelllookup"));
        assert!(needed_for(EntityKind::Deities, "other-deities"));
        assert!(needed_for(EntityKind::Deities, "booklist"));
        assert!(!needed_for(EntityKind::Spells, "monsters"));
    }
}
