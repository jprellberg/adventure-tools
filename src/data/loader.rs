//! Parses the cached `data/` tree (populated by `super::sync`) into typed
//! in-memory collections. Every source present in the corpus is loaded, not
//! a curated subset - this is a reference library, so completeness matters
//! more than trimming it down.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::de::DeserializeOwned;
use serde_json::{json, Map, Value};

use crate::model::copy::{
    class_feature_key, name_source_key, resolve_copies, resolve_copies_by, subclass_feature_key, subclass_key,
};
use crate::model::{
    Action, Background, BookMeta, Class, ClassFeature, Condition, Feat, Hazard, Item, Monster, Object, Other, Race,
    Spell,
};
use crate::routes::EntityKind;

use super::books;
use super::homebrew::PREFIX;
use super::props::{apply_all_properties, apply_own_properties, expand_item_entries};
use super::{db, Common, Entities, ItemType, SpellLookup};

/// Where the parser reads `data/`-relative JSON files from: the IndexedDB
/// cache in the app, the checked-out corpus on disk in the tests.
#[allow(async_fn_in_trait)]
pub trait DataSource {
    async fn value(&self, path: &str) -> Result<Value, String>;

    /// The homebrew to load besides the `data/` files.
    async fn homebrew(&self) -> Result<Brew, String> {
        Ok(Brew::default())
    }

    /// Whether only the homebrew is parsed: the `data/` files are then read
    /// only for the entities homebrew copies from (see [`official`]).
    fn brew_only(&self) -> bool {
        false
    }

    /// Whether the entities of `source` (a code) are kept.
    fn keeps(&self, _source: &str) -> bool {
        true
    }

    /// Lets the page handle what happened during a step of the parse.
    async fn pause(&self) {}
}

/// The `data/` files of the IndexedDB cache that `super::sync::sync_files`
/// populates.
struct CacheSource {
    files: HashMap<String, String>,
}

impl CacheSource {
    /// Reads every cached `data/` file in one transaction; opening the
    /// database and a transaction per file would dominate the parse
    /// otherwise.
    async fn open() -> Result<Self, String> {
        let files = db::get_all(db::STORE_FILES).await?;
        Ok(CacheSource {
            files: files
                .into_iter()
                .filter(|(path, _)| !path.starts_with(PREFIX))
                .collect(),
        })
    }
}

impl DataSource for CacheSource {
    async fn value(&self, path: &str) -> Result<Value, String> {
        let raw = self
            .files
            .get(path)
            .ok_or_else(|| format!("{path} missing from the local data cache"))?;
        serde_json::from_str(raw).map_err(|e| format!("parsing {path}: {e}"))
    }

    async fn pause(&self) {
        super::pause().await;
    }
}

/// The homebrew files of the IndexedDB cache that
/// `super::homebrew::sync_files` populates: one of them, with the few
/// `data/` files it copies from, read one at a time.
struct HomebrewCache {
    /// The repository path of the file.
    path: String,
    /// The lowercased codes of the homebrew sources to load from it.
    enabled: BTreeSet<String>,
}

impl DataSource for HomebrewCache {
    async fn value(&self, path: &str) -> Result<Value, String> {
        let raw = db::get(db::STORE_FILES, path)
            .await?
            .ok_or_else(|| format!("{path} missing from the local data cache"))?;
        serde_json::from_str(&raw).map_err(|e| format!("parsing {path}: {e}"))
    }

    async fn homebrew(&self) -> Result<Brew, String> {
        let path = format!("{PREFIX}{}", self.path);
        let file = self.value(&path).await?;
        Ok(Brew::new(vec![(path, file)], &self.enabled))
    }

    fn brew_only(&self) -> bool {
        true
    }

    fn keeps(&self, source: &str) -> bool {
        self.enabled.contains(&source.to_lowercase())
    }

    async fn pause(&self) {
        super::pause().await;
    }
}

/// The entities of homebrew files, by the array they are listed in, keeping
/// only those of the enabled sources (a file may hold several).
#[derive(Default)]
pub struct Brew {
    arrays: HashMap<String, Vec<Value>>,
    /// The cache key of the file each book's or adventure's text is in, by
    /// its lowercased id.
    book_files: HashMap<String, String>,
}

impl Brew {
    /// `enabled` holds lowercased source codes.
    pub fn new(files: Vec<(String, Value)>, enabled: &BTreeSet<String>) -> Self {
        let mut brew = Brew::default();
        for (path, file) in files {
            let Value::Object(file) = file else { continue };
            for (key, value) in file {
                let Value::Array(entities) = value else { continue };
                if key.starts_with('_') {
                    continue;
                }
                for entity in entities {
                    if matches!(key.as_str(), "bookData" | "adventureData") {
                        if let Some(id) = entity.get("id").and_then(Value::as_str) {
                            brew.book_files.insert(id.to_lowercase(), path.clone());
                        }
                    }
                    let source = entity.get("source").and_then(Value::as_str);
                    if source.is_none_or(|s| enabled.contains(&s.to_lowercase())) {
                        brew.arrays.entry(key.clone()).or_default().push(entity);
                    }
                }
            }
        }
        brew
    }

    /// A copy of every entity listed in `key` arrays.
    fn get(&self, key: &str) -> Vec<Value> {
        self.arrays.get(key).cloned().unwrap_or_default()
    }

    fn listed<'a>(&'a self, keys: &'a [&str]) -> impl Iterator<Item = &'a Value> {
        keys.iter().flat_map(|key| self.arrays.get(*key)).flatten()
    }

    /// Whether any entity is listed in `keys` arrays.
    fn has(&self, keys: &[&str]) -> bool {
        self.listed(keys).next().is_some()
    }

    /// What the `_copy`s of the entities listed in `keys` arrays name as
    /// their base's source and class (lowercased): the `data/` files they
    /// copy from are listed under one of these in their directory's index.
    fn copied(&self, keys: &[&str]) -> HashSet<String> {
        self.listed(keys)
            .filter_map(|entity| entity.get("_copy"))
            .flat_map(|copy| ["source", "className"].map(|field| copy.get(field).and_then(Value::as_str)))
            .flatten()
            .map(str::to_lowercase)
            .collect()
    }
}

/// The `data/` file at `path`, or nothing (`null`) when only the homebrew
/// is parsed and it isn't `needed` for that.
async fn official(src: &impl DataSource, path: &str, needed: bool) -> Result<Value, String> {
    if src.brew_only() && !needed {
        return Ok(Value::Null);
    }
    src.value(path).await
}

/// Takes the array at `file[key]` out of the file, or empty if the file or
/// key is missing. Moving it out avoids copying every entity.
pub(super) fn take_array(file: &mut Value, key: &str) -> Vec<Value> {
    match file.get_mut(key).map(Value::take) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// Takes the chapter list of the book or adventure with the given id out of
/// its file: the `data` of its entry of the file's `bookData` or
/// `adventureData` array, or of the array's only entry.
pub(super) fn take_chapters(file: &mut Value, id: &str) -> Vec<Value> {
    let entries: Vec<Value> = ["bookData", "adventureData"]
        .into_iter()
        .flat_map(|key| take_array(file, key))
        .collect();
    let single = entries.len() == 1;
    entries
        .into_iter()
        .find(|e| {
            single
                || e.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|i| i.eq_ignore_ascii_case(id))
        })
        .map(|mut book| take_array(&mut book, "data"))
        .unwrap_or_default()
}

/// Deserializes every resolved entity into `T`, skipping (rather than
/// failing the whole kind on) any single entry a `_copy`/`_mod` merge left
/// in a shape that doesn't fit the typed struct.
fn from_values<T: DeserializeOwned>(values: Vec<Value>) -> Vec<T> {
    values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect()
}

/// `bestiary/index.json`, `spells/index.json`, `class/index.json` all share
/// this shape: a flat map from source/class code to the relative filename
/// holding that source's content. Loading through it (rather than a
/// hardcoded source list) means every source the corpus ships gets picked
/// up automatically.
async fn fetch_index(src: &impl DataSource, path: &str) -> Result<BTreeMap<String, String>, String> {
    let value = src.value(path).await?;
    serde_json::from_value(value).map_err(|e| format!("parsing {path}: {e}"))
}

/// Every array named in `keys`, concatenated across all of the files listed
/// in the `index` (a `data/`-relative path) and the homebrew. When only the homebrew is parsed,
/// just the files it copies from are read.
async fn indexed_arrays(
    src: &impl DataSource,
    brew: &Brew,
    index_path: &str,
    keys: &[&str],
) -> Result<Vec<Vec<Value>>, String> {
    let dir = index_path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let copied = brew.copied(keys);
    let mut index = match src.brew_only() && copied.is_empty() {
        true => BTreeMap::new(),
        false => fetch_index(src, index_path).await?,
    };
    if src.brew_only() {
        index.retain(|listed, _| copied.contains(&listed.to_lowercase()));
    }
    let mut out = vec![Vec::new(); keys.len()];
    for filename in index.values() {
        let mut file = src.value(&format!("{dir}/{filename}")).await?;
        src.pause().await;
        for (bucket, key) in out.iter_mut().zip(keys) {
            bucket.extend(take_array(&mut file, key));
        }
    }
    for (bucket, key) in out.iter_mut().zip(keys) {
        bucket.extend(brew.get(key));
    }
    Ok(out)
}

/// Every array named in `keys`, concatenated across the `data/` file at
/// `path` and the homebrew. When only the homebrew is parsed, the file is
/// read only if the homebrew copies from it.
async fn arrays(src: &impl DataSource, brew: &Brew, path: &str, keys: &[&str]) -> Result<Vec<Value>, String> {
    let mut file = official(src, path, !brew.copied(keys).is_empty()).await?;
    let mut out = Vec::new();
    for key in keys {
        out.extend(take_array(&mut file, key));
        out.extend(brew.get(key));
    }
    Ok(out)
}

async fn load_monsters(src: &impl DataSource, brew: &Brew) -> Result<Vec<Monster>, String> {
    let raw = indexed_arrays(src, brew, "bestiary/index.json", &["monster"])
        .await?
        .remove(0);
    let fluff = indexed_arrays(src, brew, "bestiary/fluff-index.json", &["monsterFluff"])
        .await?
        .remove(0);
    let fluff: HashMap<String, Value> = resolve_copies(fluff)
        .into_iter()
        .filter_map(|f| Some((name_source_key(&f)?, f)))
        .collect();
    let mut monsters = resolve_copies(raw);
    for monster in &mut monsters {
        attach_fluff(monster, &fluff);
    }
    Ok(from_values(monsters))
}

/// Sets a monster's `fluff` to its lore and pictures: those given inline,
/// where those of the `monsterFluff` entry it names in `_monsterFluff`
/// take precedence and those of the one named in `_appendMonsterFluff` are
/// added; otherwise those of the `monsterFluff` entry of its own name and
/// source.
fn attach_fluff(monster: &mut Value, fluff: &HashMap<String, Value>) {
    let named = |v: &Value| {
        name_source_key(v)
            .and_then(|k| fluff.get(&k))
            .and_then(Value::as_object)
    };
    let parts = |f: &Map<String, Value>| -> Map<String, Value> {
        f.iter()
            .filter(|(k, v)| matches!(k.as_str(), "entries" | "images") && v.is_array())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    };
    let Some(Value::Object(inline)) = monster.as_object_mut().and_then(|m| m.remove("fluff")) else {
        if let Some(own) = named(monster).map(parts).filter(|p| !p.is_empty()) {
            monster["fluff"] = Value::Object(own);
        }
        return;
    };
    let mut out = parts(&inline);
    if let Some(base) = inline.get("_monsterFluff").and_then(named) {
        out.extend(parts(base));
    }
    for (part, more) in inline
        .get("_appendMonsterFluff")
        .and_then(named)
        .map(parts)
        .unwrap_or_default()
    {
        match (out.get_mut(&part), more) {
            (Some(Value::Array(have)), Value::Array(more)) => have.extend(more),
            (_, more) => {
                out.insert(part, more);
            }
        }
    }
    if !out.is_empty() {
        monster["fluff"] = Value::Object(out);
    }
}

async fn load_spells(src: &impl DataSource, brew: &Brew) -> Result<Vec<Spell>, String> {
    let raw = indexed_arrays(src, brew, "spells/index.json", &["spell"])
        .await?
        .remove(0);
    Ok(from_values(resolve_copies(raw)))
}

/// Magic-item variants (`magicvariants.json`) define an item template plus
/// the base items it applies to; their `inherits` block holds the fields a
/// concrete item would carry (source, rarity, entries, ...). Lifted to the
/// top level so a variant reads like any other item, with `{=field}`
/// placeholders in its text filled from the merged fields.
fn variant_as_item(mut variant: Map<String, Value>) -> Value {
    if let Some(Value::Object(inherits)) = variant.remove("inherits") {
        for (key, value) in inherits {
            if !matches!(key.as_str(), "namePrefix" | "nameSuffix" | "nameRemove") {
                variant.entry(key).or_insert(value);
            }
        }
    }
    let fields = variant.clone();
    let mut item = Value::Object(variant);
    apply_all_properties(&mut item, &fields);
    item
}

/// The arrays items are listed in.
const ITEM_KEYS: [&str; 4] = ["item", "itemGroup", "baseitem", "magicvariant"];

async fn load_items(src: &impl DataSource, brew: &Brew) -> Result<(Vec<Item>, Vec<ItemType>), String> {
    let copied = !brew.copied(&ITEM_KEYS).is_empty();
    let mut items = official(src, "items.json", copied).await?;
    // Homebrew items also take the text templates of their `{#itemEntry}`s from here.
    let mut base = official(src, "items-base.json", brew.has(&ITEM_KEYS)).await?;
    let mut variants = official(src, "magicvariants.json", copied).await?;
    let mut templates = take_array(&mut base, "itemEntry");
    templates.extend(brew.get("itemEntry"));
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    let types = take_array(&mut base, "itemType")
        .iter()
        .filter_map(|t| {
            Some(ItemType {
                abbreviation: text(t, "abbreviation")?,
                source: text(t, "source")?,
                name: text(t, "name")?,
            })
        })
        .collect();
    let mut raw = take_array(&mut items, "item");
    raw.extend(take_array(&mut items, "itemGroup"));
    raw.extend(take_array(&mut base, "baseitem"));
    for key in ["item", "itemGroup", "baseitem"] {
        raw.extend(brew.get(key));
    }
    let mut all = resolve_copies(raw);
    for item in all.iter_mut().filter_map(Value::as_object_mut) {
        expand_item_entries(item, &templates);
    }
    all.extend(
        take_array(&mut variants, "magicvariant")
            .into_iter()
            .chain(brew.get("magicvariant"))
            .filter_map(|v| v.as_object().cloned())
            .map(variant_as_item),
    );
    Ok((from_values(all), types))
}

/// Classes and their features, plus subclasses and their features. A
/// subclass is unique only together with its class (the same subclass is
/// reprinted under several class sources), so the copy keys and the
/// de-duplication below include it.
async fn load_classes(
    src: &impl DataSource,
    brew: &Brew,
) -> Result<(Vec<Class>, Vec<ClassFeature>, Vec<Other>, Vec<ClassFeature>), String> {
    let [classes, class_features, subclasses, subclass_features] = <[Vec<Value>; 4]>::try_from(
        indexed_arrays(
            src,
            brew,
            "class/index.json",
            &["class", "classFeature", "subclass", "subclassFeature"],
        )
        .await?,
    )
    .map_err(|_| "class index shape".to_string())?;
    let subclasses: Vec<Other> = from_values(resolve_copies_by(subclasses, subclass_key));
    Ok((
        from_values(resolve_copies(classes)),
        disambiguate_features(from_values(resolve_copies_by(class_features, class_feature_key))),
        subclasses,
        disambiguate_features(from_values(resolve_copies_by(subclass_features, subclass_feature_key))),
    ))
}

/// Gives every feature whose name and source it shares with another one a
/// unique name naming its (sub)class and level, since entities are keyed
/// by name and source.
fn disambiguate_features(mut features: Vec<ClassFeature>) -> Vec<ClassFeature> {
    let key = |f: &ClassFeature| (f.name.to_lowercase(), f.source.to_lowercase());
    let mut counts: HashMap<(String, String), usize> = HashMap::new();
    for feature in &features {
        *counts.entry(key(feature)).or_default() += 1;
    }
    for feature in &mut features {
        if counts[&key(feature)] > 1 {
            let owner = feature.subclass_short_name.as_deref().unwrap_or(&feature.class_name);
            feature.unique_name = Some(format!("{} ({owner} {})", feature.name, feature.level));
        }
    }
    features
}

/// A subrace has no `name` of its own worth searching by; like 5etools it is
/// presented as "Race (Subrace)". Subraces without a name are abstract
/// templates for color variants and aren't shown.
fn subrace_as_race(mut subrace: Map<String, Value>) -> Option<Value> {
    let race = subrace.get("raceName")?.as_str()?.to_string();
    let name = subrace.get("name")?.as_str()?;
    let full = format!("{race} ({name})");
    subrace.insert("name".into(), Value::String(full));
    Some(Value::Object(subrace))
}

fn subrace_key(v: &Value) -> Option<String> {
    crate::model::copy::key_with_fields(v, ["raceName", "raceSource"])
}

async fn load_races(src: &impl DataSource, brew: &Brew) -> Result<Vec<Race>, String> {
    let mut all = resolve_copies(arrays(src, brew, "races.json", &["race"]).await?);
    let subraces = resolve_copies_by(arrays(src, brew, "races.json", &["subrace"]).await?, subrace_key);
    all.extend(
        subraces
            .into_iter()
            .filter_map(|v| v.as_object().cloned())
            .filter_map(subrace_as_race),
    );
    Ok(from_values(all))
}

async fn load_backgrounds(src: &impl DataSource, brew: &Brew) -> Result<Vec<Background>, String> {
    Ok(from_values(resolve_copies(
        arrays(src, brew, "backgrounds.json", &["background"]).await?,
    )))
}

async fn load_feats(src: &impl DataSource, brew: &Brew) -> Result<Vec<Feat>, String> {
    Ok(from_values(resolve_copies(
        arrays(src, brew, "feats.json", &["feat"]).await?,
    )))
}

async fn load_conditions(src: &impl DataSource, brew: &Brew) -> Result<Vec<Condition>, String> {
    let raw = arrays(
        src,
        brew,
        "conditionsdiseases.json",
        &["condition", "disease", "status"],
    )
    .await?;
    Ok(from_values(resolve_copies(raw)))
}

async fn load_objects(src: &impl DataSource, brew: &Brew) -> Result<Vec<Object>, String> {
    Ok(from_values(resolve_copies(
        arrays(src, brew, "objects.json", &["object"]).await?,
    )))
}

async fn load_actions(src: &impl DataSource, brew: &Brew) -> Result<Vec<Action>, String> {
    Ok(from_values(resolve_copies(
        arrays(src, brew, "actions.json", &["action"]).await?,
    )))
}

async fn load_hazards(src: &impl DataSource, brew: &Brew) -> Result<Vec<Hazard>, String> {
    Ok(from_values(resolve_copies(
        arrays(src, brew, "trapshazards.json", &["trap", "hazard"]).await?,
    )))
}

/// Where each kind that shares the minimal (name, source, page, entries)
/// shape lives: its data file and the arrays within it. Bestiary-adjacent
/// and item-adjacent kinds (legendary groups, properties, masteries) are
/// listed here too - they're entities of their own, not just lookup data.
const OTHER_SOURCES: &[(EntityKind, &str, &[&str])] = &[
    (EntityKind::Deities, "deities.json", &["deity"]),
    (EntityKind::Vehicles, "vehicles.json", &["vehicle", "vehicleUpgrade"]),
    (EntityKind::VariantRules, "variantrules.json", &["variantrule"]),
    (
        EntityKind::OptionalFeatures,
        "optionalfeatures.json",
        &["optionalfeature"],
    ),
    (EntityKind::Rewards, "rewards.json", &["reward"]),
    (EntityKind::Psionics, "psionics.json", &["psionic"]),
    (EntityKind::Recipes, "recipes.json", &["recipe"]),
    (EntityKind::CultsBoons, "cultsboons.json", &["cult", "boon"]),
    (EntityKind::Languages, "languages.json", &["language"]),
    (EntityKind::CharOptions, "charcreationoptions.json", &["charoption"]),
    (EntityKind::Facilities, "bastions.json", &["facility"]),
    (EntityKind::ItemProperties, "items-base.json", &["itemProperty"]),
    (EntityKind::ItemMasteries, "items-base.json", &["itemMastery"]),
    (EntityKind::Skills, "skills.json", &["skill"]),
    (EntityKind::Senses, "senses.json", &["sense"]),
    (EntityKind::Tables, "tables.json", &["table"]),
    (EntityKind::Decks, "decks.json", &["deck"]),
    (EntityKind::Cards, "decks.json", &["card"]),
    (EntityKind::Encounters, "encounters.json", &["encounter"]),
    (
        EntityKind::LegendaryGroups,
        "bestiary/legendarygroups.json",
        &["legendaryGroup"],
    ),
    (EntityKind::CrochetPatterns, "homecrafts.json", &["crochetPattern"]),
    (EntityKind::Books, "books.json", &["book"]),
    (EntityKind::Books, "adventures.json", &["adventure"]),
];

/// Reshapes the few kinds whose source data isn't already name/source/
/// entries: a standalone table *is* the table block; an item property is
/// named by the heading of its only entry.
fn normalize(kind: EntityKind, mut entity: Map<String, Value>) -> Map<String, Value> {
    match kind {
        EntityKind::Tables => {
            let mut table = entity.clone();
            for key in ["source", "page", "otherSources", "srd", "basicRules"] {
                table.remove(key);
            }
            table.insert("type".into(), json!("table"));
            entity.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "name" | "source" | "page" | "otherSources" | "srd" | "basicRules"
                )
            });
            entity.insert("entries".into(), Value::Array(vec![Value::Object(table)]));
        }
        EntityKind::ItemProperties => {
            let inner = entity
                .get("entries")
                .and_then(Value::as_array)
                .and_then(|e| e.first())
                .cloned();
            if let Some(Value::Object(mut first)) = inner {
                if let Some(name) = first.get("name").cloned() {
                    entity.entry("name").or_insert(name);
                }
                if let Some(entries) = first.remove("entries") {
                    entity.insert("entries".into(), entries);
                }
            }
        }
        EntityKind::Recipes => {
            let mut recipe = Value::Object(entity);
            apply_own_properties(&mut recipe, &Map::new());
            entity = recipe.as_object().cloned().unwrap_or_default();
        }
        _ => {}
    }
    entity
}

/// The field that tells apart same-named entities of a kind within one
/// source (a card in two sets, a deity in two pantheons).
fn disambiguator(kind: EntityKind) -> Option<&'static str> {
    match kind {
        EntityKind::Cards => Some("set"),
        EntityKind::Rules | EntityKind::Tables => Some("path"),
        EntityKind::Deities => Some("pantheon"),
        _ => None,
    }
}

/// Entities are looked up and keyed by name and source, so a repeat of the
/// same pair is either renamed with its [`disambiguator`] or dropped.
fn dedupe(kind: EntityKind, items: Vec<Other>) -> Vec<Other> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(items.len());
    for mut item in items {
        let key = |i: &Other| (i.name.to_lowercase(), i.source.to_lowercase());
        if !seen.insert(key(&item)) {
            let Some(Value::String(extra)) = disambiguator(kind).and_then(|f| item.extra.get(f)).cloned() else {
                continue;
            };
            item.name = format!("{} ({extra})", item.name);
            if !seen.insert(key(&item)) {
                continue;
            }
        }
        out.push(item);
    }
    out
}

/// The kinds of [`OTHER_SOURCES`], and the cache key of the file each book's
/// text is in, by its lowercased source.
async fn load_other(
    src: &impl DataSource,
    brew: &Brew,
) -> Result<(HashMap<EntityKind, Vec<Other>>, HashMap<String, String>), String> {
    let mut by_kind: HashMap<EntityKind, Vec<Other>> = HashMap::new();
    for (kind, path, keys) in OTHER_SOURCES {
        let raw = resolve_copies(arrays(src, brew, path, keys).await?)
            .into_iter()
            .filter_map(|v| v.as_object().cloned())
            .map(|m| Value::Object(normalize(*kind, m)))
            .collect();
        by_kind.entry(*kind).or_default().extend(from_values::<Other>(raw));
    }
    let (rules, tables, book_files) = load_book_content(src, brew).await?;
    by_kind.entry(EntityKind::Rules).or_default().extend(rules);
    // Standalone tables are the curated copies of tables that also sit in books.
    let known: HashSet<(String, String)> = by_kind
        .get(&EntityKind::Tables)
        .into_iter()
        .flatten()
        .map(|t| (t.name.to_lowercase(), t.source.to_lowercase()))
        .collect();
    by_kind.entry(EntityKind::Tables).or_default().extend(
        tables
            .into_iter()
            .filter(|t| !known.contains(&(t.name.to_lowercase(), t.source.to_lowercase()))),
    );
    for (kind, items) in by_kind.iter_mut() {
        *items = dedupe(*kind, std::mem::take(items));
    }
    Ok((by_kind, book_files))
}

/// The rules and captioned tables inside the text of every book, and the
/// tables of every adventure (see [`books::extract`]), and the cache key of
/// the file each one's text is in, by its lowercased source.
async fn load_book_content(
    src: &impl DataSource,
    brew: &Brew,
) -> Result<(Vec<Other>, Vec<Other>, HashMap<String, String>), String> {
    let (mut rules, mut tables, mut files) = (Vec::new(), Vec::new(), HashMap::new());
    for (index, dir, with_rules) in [("books.json", "book", true), ("adventures.json", "adventure", false)] {
        let key = if with_rules { "book" } else { "adventure" };
        let mut listing = official(src, index, false).await?;
        let official = take_array(&mut listing, key).into_iter().map(|meta| (meta, false));
        for (meta, homebrew) in official.chain(brew.get(key).into_iter().map(|meta| (meta, true))) {
            let (Some(id), Some(source), Some(name)) = (
                meta.get("id").and_then(Value::as_str),
                meta.get("source").and_then(Value::as_str),
                meta.get("name").and_then(Value::as_str),
            ) else {
                continue;
            };
            let path = if homebrew {
                let Some(path) = brew.book_files.get(&id.to_lowercase()) else {
                    continue;
                };
                path.clone()
            } else {
                format!("{dir}/{dir}-{}.json", id.to_lowercase())
            };
            let mut file = src.value(&path).await?;
            src.pause().await;
            let content = books::extract(source, name, &take_chapters(&mut file, id), with_rules);
            rules.extend(from_values::<Other>(content.rules));
            tables.extend(from_values::<Other>(content.tables));
            files.insert(source.to_lowercase(), path);
        }
    }
    Ok((rules, tables, files))
}

/// Metadata for every bundled book/adventure - not the Books section itself
/// (not entities), just used to resolve a source
/// code to its full title for the source tag's tooltip (`Library::source_full_name`).
async fn load_books(src: &impl DataSource, brew: &Brew) -> Result<Vec<BookMeta>, String> {
    let mut raw = arrays(src, brew, "books.json", &["book"]).await?;
    raw.extend(arrays(src, brew, "adventures.json", &["adventure"]).await?);
    Ok(from_values(raw))
}

async fn load_spell_lookup(src: &impl DataSource) -> Result<SpellLookup, String> {
    let value = src.value("generated/gendata-spell-source-lookup.json").await?;
    serde_json::from_value(value).map_err(|e| format!("parsing spell source lookup: {e}"))
}

/// A step of the parse: the kinds of entities it yields, and with them the
/// parts of the [`Common`] that come from the same files.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    /// The spell source lookup and the list of books, which the other steps'
    /// entities are indexed and labelled with.
    Lookups,
    Classes,
    Monsters,
    Spells,
    Items,
    Races,
    Backgrounds,
    Feats,
    Conditions,
    Objects,
    Actions,
    Hazards,
    Other,
}

impl Step {
    /// The steps after [`Step::Lookups`], in their usual order.
    const ENTITIES: [Step; 12] = [
        Step::Classes,
        Step::Monsters,
        Step::Spells,
        Step::Items,
        Step::Races,
        Step::Backgrounds,
        Step::Feats,
        Step::Conditions,
        Step::Objects,
        Step::Actions,
        Step::Hazards,
        Step::Other,
    ];

    /// The step that yields the entities of `kind`.
    fn of(kind: EntityKind) -> Step {
        match kind {
            EntityKind::Classes | EntityKind::Subclasses | EntityKind::ClassFeatures | EntityKind::SubclassFeatures => {
                Step::Classes
            }
            EntityKind::Bestiary => Step::Monsters,
            EntityKind::Spells => Step::Spells,
            EntityKind::Items => Step::Items,
            EntityKind::Races => Step::Races,
            EntityKind::Backgrounds => Step::Backgrounds,
            EntityKind::Feats => Step::Feats,
            EntityKind::Conditions => Step::Conditions,
            EntityKind::Objects => Step::Objects,
            EntityKind::Actions => Step::Actions,
            EntityKind::Hazards => Step::Hazards,
            _ => Step::Other,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Step::Lookups => "Parsing the books and spell lists…",
            Step::Classes => "Parsing classes…",
            Step::Monsters => "Parsing monsters…",
            Step::Spells => "Parsing spells…",
            Step::Items => "Parsing items…",
            Step::Races => "Parsing races…",
            Step::Backgrounds => "Parsing backgrounds…",
            Step::Feats => "Parsing feats…",
            Step::Conditions => "Parsing conditions…",
            Step::Objects => "Parsing objects…",
            Step::Actions => "Parsing actions…",
            Step::Hazards => "Parsing hazards…",
            Step::Other => "Parsing books, rules and the rest…",
        }
    }
}

/// Parses a [`DataSource`] one [`Step`] at a time, so that what each step
/// yields can be shown before the next one runs.
pub struct Parser<S> {
    src: S,
    brew: Brew,
    steps: Vec<Step>,
    done: usize,
}

impl<S: DataSource> Parser<S> {
    /// A parser that runs the step yielding the entities of `first` right
    /// after the lookups.
    pub async fn new(src: S, first: Option<EntityKind>) -> Result<Self, String> {
        let brew = src.homebrew().await?;
        let mut steps = vec![Step::Lookups];
        let mut rest = Step::ENTITIES.to_vec();
        if let Some(first) = first.map(Step::of) {
            rest.retain(|step| *step != first);
            steps.push(first);
        }
        steps.extend(rest);
        Ok(Parser {
            src,
            brew,
            steps,
            done: 0,
        })
    }

    /// What the next step parses, and how much of the parse is done (0 to 1).
    pub fn progress(&self) -> (&'static str, f64) {
        let label = self.steps.get(self.done).map_or("Parsing…", |step| step.label());
        (label, self.done as f64 / self.steps.len() as f64)
    }

    /// Runs every step that is left, and joins what they yield.
    pub async fn collect(mut self) -> Result<(Common, Entities), String> {
        let (mut common, mut entities) = (Common::default(), Entities::default());
        while let Some((more_common, more)) = self.next().await? {
            common.append(more_common);
            entities.append(more);
        }
        Ok((common, entities))
    }

    /// Runs the next step: what it yields of the [`Common`] and the
    /// entities, or `None` once every step ran.
    pub async fn next(&mut self) -> Result<Option<(Common, Entities)>, String> {
        let Some(step) = self.steps.get(self.done).copied() else {
            return Ok(None);
        };
        self.src.pause().await;
        let (src, brew) = (&self.src, &self.brew);
        let mut common = Common::default();
        let mut entities = Entities::default();
        match step {
            Step::Lookups => {
                if !src.brew_only() {
                    common.spell_lookup = load_spell_lookup(src).await?;
                }
                common.books = load_books(src, brew).await?;
            }
            Step::Classes => {
                let (classes, class_features, subclasses, subclass_features) = load_classes(src, brew).await?;
                entities.classes = classes;
                entities.class_features = class_features;
                entities.subclass_features = subclass_features;
                let subclasses = dedupe(EntityKind::Subclasses, subclasses);
                entities.other.insert(EntityKind::Subclasses, subclasses);
            }
            Step::Monsters => entities.monsters = load_monsters(src, brew).await?,
            Step::Spells => entities.spells = load_spells(src, brew).await?,
            Step::Items => (entities.items, common.item_types) = load_items(src, brew).await?,
            Step::Races => entities.races = load_races(src, brew).await?,
            Step::Backgrounds => entities.backgrounds = load_backgrounds(src, brew).await?,
            Step::Feats => entities.feats = load_feats(src, brew).await?,
            Step::Conditions => entities.conditions = load_conditions(src, brew).await?,
            Step::Objects => entities.objects = load_objects(src, brew).await?,
            Step::Actions => entities.actions = load_actions(src, brew).await?,
            Step::Hazards => entities.hazards = load_hazards(src, brew).await?,
            Step::Other => (entities.other, common.book_files) = load_other(src, brew).await?,
        }
        entities.retain_sources(|code| src.keeps(code));
        common.retain_sources(|code| src.keeps(code));
        self.done += 1;
        Ok(Some((common, entities)))
    }
}

/// The parser of the `data/` files of the local cache (see
/// `super::sync::sync_files`), running the step of `first` early.
pub async fn official_parser(first: Option<EntityKind>) -> Result<Parser<impl DataSource>, String> {
    Parser::new(CacheSource::open().await?, first).await
}

/// The parser of the cached homebrew file at `path` (see
/// `super::homebrew::sync_files`), keeping the entities of its `enabled`
/// sources (lowercased codes), whose `_copy`s it resolves against the
/// `data/` files they copy from.
pub async fn homebrew_parser(path: &str, enabled: BTreeSet<String>) -> Result<Parser<impl DataSource>, String> {
    let source = HomebrewCache {
        path: path.to_string(),
        enabled,
    };
    Parser::new(source, None).await
}

/// Everything `src` holds, parsed in one go.
#[cfg(test)]
pub async fn parse_all(src: impl DataSource) -> Result<(Common, Entities), String> {
    Parser::new(src, None).await?.collect().await
}

/// A [`DataSource`] lent to a [`Parser`].
impl<T: DataSource> DataSource for &T {
    async fn value(&self, path: &str) -> Result<Value, String> {
        (*self).value(path).await
    }

    async fn homebrew(&self) -> Result<Brew, String> {
        (*self).homebrew().await
    }

    fn brew_only(&self) -> bool {
        (*self).brew_only()
    }

    fn keeps(&self, source: &str) -> bool {
        (*self).keeps(source)
    }

    async fn pause(&self) {
        (*self).pause().await
    }
}
