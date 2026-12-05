//! Live search across every loaded entity, with fuzzy
//! matching against names plus each entity's kind and source so a query
//! like "blight bes" finds bestiary Blights and "smogre" finds the Smoke
//! Grenade even though its letters aren't contiguous.
//!
//! Everything a query compares against is lowercased once, when the
//! library is loaded (a [`BucketIndex`] per part of it), so a search allocates nothing per
//! entity; only the best [`MAX_RESULTS`] matches are kept, in a bounded heap
//! (all of them when there is no query and the filters narrow the results
//! down, so that a filtered list such as a class's spells is complete).

use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde_json::Value;

use crate::data::{is_base_source, Entities, EntityRef, Library, SpellLookup};
use crate::pins::PinId;
use crate::routes::EntityKind;
use crate::sources::SourceSelection;
use crate::statblock::format::{cr_string, cr_to_number, habitat_name, title_case};

pub struct SearchHit<'a> {
    pub kind: EntityKind,
    pub entity: EntityRef<'a>,
}

/// How many cards a single search renders at once. The corpus can hold tens
/// of thousands of entities across all sources; without a cap a broad query
/// (e.g. a single letter) would try to render all of them at once.
const MAX_RESULTS: usize = 60;

/// Extra cost added when a query word only matched an entity's source or
/// kind rather than its name, so a name match always outranks a
/// kind/source match of otherwise equal quality.
const FIELD_PENALTY: i32 = 1000;

/// Keywords (aliases, an owner's name) rank between a name match and a
/// kind/source match.
const KEYWORD_PENALTY: i32 = FIELD_PENALTY / 2;

/// A property of one kind's entities that the filter menu narrows the
/// results by.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Facet {
    Habitat,
    Rarity,
    SpellClass,
}

impl Facet {
    /// The kind whose entities have this property; selecting a value of it
    /// restricts the results to that kind.
    pub fn kind(self) -> EntityKind {
        match self {
            Facet::Habitat => EntityKind::Bestiary,
            Facet::Rarity => EntityKind::Items,
            Facet::SpellClass => EntityKind::Spells,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Facet::Habitat => "Habitat",
            Facet::Rarity => "Rarity",
            Facet::SpellClass => "Class",
        }
    }

    /// The facet's name in a search address.
    fn key(self) -> &'static str {
        match self {
            Facet::Habitat => "habitat",
            Facet::Rarity => "rarity",
            Facet::SpellClass => "class",
        }
    }
}

/// An ordered property of one kind's entities that the filter menu narrows
/// the results to a range of.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Scale {
    Cr,
    SpellLevel,
}

impl Scale {
    /// The kind whose entities lie on this scale; setting a bound restricts
    /// the results to that kind.
    pub fn kind(self) -> EntityKind {
        match self {
            Scale::Cr => EntityKind::Bestiary,
            Scale::SpellLevel => EntityKind::Spells,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Scale::Cr => "CR",
            Scale::SpellLevel => "Level",
        }
    }

    /// The scale's name in a search address.
    fn key(self) -> &'static str {
        match self {
            Scale::Cr => "cr",
            Scale::SpellLevel => "level",
        }
    }
}

/// An entity's value on its kind's scale, with its label: a monster's
/// challenge rating ("1/4" is 0.25), a spell's level ("Cantrip" is 0).
fn scale_value(entity: &EntityRef) -> Option<(Scale, Box<str>, f64)> {
    match entity {
        EntityRef::Monster(m) => {
            let cr = m.cr.as_ref().and_then(cr_string)?;
            let value = cr_to_number(&cr)?;
            Some((Scale::Cr, cr.into(), value))
        }
        EntityRef::Spell(s) => {
            let level = s.level?;
            let label = if level == 0 {
                "Cantrip".into()
            } else {
                level.to_string().into()
            };
            Some((Scale::SpellLevel, label, level.into()))
        }
        _ => None,
    }
}

/// Item rarities from least to most rare, the order the rarity filter lists
/// them in.
const RARITIES: [&str; 10] = [
    "None",
    "Common",
    "Uncommon",
    "Rare",
    "Very Rare",
    "Legendary",
    "Artifact",
    "Varies",
    "Unknown",
    "Unknown (Magic)",
];

/// The facet values of an entity: a monster's habitats,
/// an item's rarity, the classes that can cast a spell.
fn facet_values(entity: &EntityRef, lookup: &SpellLookup) -> Vec<(Facet, Box<str>)> {
    match entity {
        EntityRef::Monster(m) => m
            .environment
            .iter()
            .map(|e| (Facet::Habitat, habitat_name(e).into()))
            .collect(),
        EntityRef::Item(i) => i.rarity.iter().map(|r| (Facet::Rarity, title_case(r).into())).collect(),
        EntityRef::Spell(s) => {
            let classes = lookup
                .get(&s.source.to_lowercase())
                .and_then(|by_name| by_name.get(&s.name.to_lowercase()))
                .and_then(|entry| entry.get("class"))
                .and_then(Value::as_object);
            let mut names: Vec<&str> = classes
                .into_iter()
                .flat_map(|by_source| by_source.values())
                .filter_map(Value::as_object)
                .flat_map(|list| list.keys().map(String::as_str))
                .collect();
            names.sort_unstable();
            names.dedup();
            names.into_iter().map(|c| (Facet::SpellClass, c.into())).collect()
        }
        _ => Vec::new(),
    }
}

/// The order a facet's values are listed in: rarities by rank, everything
/// else alphabetically.
fn facet_order(facet: Facet, value: &str) -> (usize, String) {
    let rank = match facet {
        Facet::Rarity => RARITIES.iter().position(|r| *r == value).unwrap_or(RARITIES.len()),
        Facet::Habitat | Facet::SpellClass => 0,
    };
    (rank, value.to_lowercase())
}

/// The kinds the filter switches off by default: rarely looked-up kinds
/// that would otherwise crowd the results.
const DEFAULT_HIDDEN_KINDS: [EntityKind; 4] = [
    EntityKind::Recipes,
    EntityKind::CrochetPatterns,
    EntityKind::Decks,
    EntityKind::Cards,
];

/// What the filter menu lets through: the kinds not switched off, a range
/// per scale and, per facet, the selected values. By default the
/// [`DEFAULT_HIDDEN_KINDS`] are off, every other kind is on, and neither a
/// range bound nor a facet value is set.
///
/// Written as the parameters that differ from the default, as in
/// `kinds=spells&level=1-2&class=Wizard,Sorcerer`: the kinds switched on
/// (`kinds=`) or, when fewer are off, those switched off (`hide=`), each
/// range as `min-max` with an open end left empty, and each facet's selected
/// values; values are separated by commas, and `%`, `,`, `&` and `=` in them
/// are percent-escaped.
#[derive(Clone, Debug, PartialEq)]
pub struct Filters {
    hidden_kinds: HashSet<EntityKind>,
    /// The lowest and highest value shown on each scale; `None` leaves that
    /// end open. Only scales with a bound set are present.
    ranges: BTreeMap<Scale, [Option<f64>; 2]>,
    /// Only facets with at least one selected value are present.
    facets: BTreeMap<Facet, BTreeSet<Box<str>>>,
}

impl Default for Filters {
    fn default() -> Self {
        Filters {
            hidden_kinds: DEFAULT_HIDDEN_KINDS.into_iter().collect(),
            ranges: BTreeMap::new(),
            facets: BTreeMap::new(),
        }
    }
}

impl Filters {
    /// The filters and the query a 5etools filter link
    /// (`{@filter text|spells|class=wizard|level=1;2}`) stands for: only
    /// `kind`, narrowed by the parameters the filter menu can express (a
    /// spell's class and level, a monster's habitat and challenge rating, an
    /// item's rarity) and a `search=` query; other parameters are ignored.
    pub fn for_link(kind: EntityKind, params: &[String], index: &SearchIndex) -> (Filters, String) {
        let mut filters = Filters::default();
        filters.set_all_kinds(false);
        filters.toggle_kind(kind);
        let mut query = String::new();
        for (key, values) in params.iter().filter_map(|p| p.split_once('=')) {
            let key = key.to_lowercase().replace(' ', "");
            // Values starting with "!" exclude rather than select.
            let values: Vec<&str> = values
                .split(';')
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.starts_with('!'))
                .collect();
            let mut select = |facet: Facet, name: &dyn Fn(&str) -> String| {
                for value in &values {
                    let name = name(value);
                    if let Some(option) = index
                        .facet_options(facet)
                        .iter()
                        .find(|o| o.eq_ignore_ascii_case(&name))
                    {
                        filters.toggle_facet(facet, &option.clone());
                    }
                }
            };
            match (kind, key.as_str()) {
                (EntityKind::Spells, "class") => select(Facet::SpellClass, &|v| v.to_string()),
                (EntityKind::Bestiary, "environment") => select(Facet::Habitat, &|v| habitat_name(v)),
                (EntityKind::Items, "rarity") => select(Facet::Rarity, &|v| v.to_string()),
                (EntityKind::Spells, "level") | (EntityKind::Bestiary, "challengerating") => {
                    let scale = if kind == EntityKind::Spells {
                        Scale::SpellLevel
                    } else {
                        Scale::Cr
                    };
                    let numbers: Vec<f64> = values.iter().filter_map(|v| cr_to_number(v)).collect();
                    let min = numbers.iter().copied().reduce(f64::min);
                    let max = numbers.iter().copied().reduce(f64::max);
                    filters.set_range_bound(scale, false, min);
                    filters.set_range_bound(scale, true, max);
                }
                (_, "search") => query = values.join(" "),
                _ => {}
            }
        }
        (filters, query)
    }

    /// Whether nothing is filtered out beyond the [`DEFAULT_HIDDEN_KINDS`]:
    /// every other kind is on, and neither a range bound nor a facet value
    /// is set.
    pub fn is_default(&self) -> bool {
        self.kinds_default() && self.ranges.is_empty() && self.facets.is_empty()
    }

    /// The kinds the ranges and the selected facet values restrict the
    /// results to, in `EntityKind::all()` order. More than one lets nothing
    /// through.
    pub fn facet_kinds(&self) -> Vec<EntityKind> {
        let kinds: HashSet<EntityKind> = self
            .facets
            .keys()
            .map(|f| f.kind())
            .chain(self.ranges.keys().map(|s| s.kind()))
            .collect();
        EntityKind::all().filter(|k| kinds.contains(k)).collect()
    }

    /// The lowest (`max` false) or highest value shown on `scale`, if set.
    pub fn range_bound(&self, scale: Scale, max: bool) -> Option<f64> {
        self.ranges.get(&scale).and_then(|range| range[max as usize])
    }

    /// Sets the lowest (`max` false) or highest value shown on `scale`;
    /// `None` leaves that end of the range open.
    pub fn set_range_bound(&mut self, scale: Scale, max: bool, value: Option<f64>) {
        let range = self.ranges.entry(scale).or_default();
        range[max as usize] = value;
        if range.iter().all(Option::is_none) {
            self.ranges.remove(&scale);
        }
    }

    pub fn clear_range(&mut self, scale: Scale) {
        self.ranges.remove(&scale);
    }

    /// Whether an entity with the given value on its kind's scale lies in
    /// every range that is set.
    fn ranges_admit(&self, value: Option<f64>) -> bool {
        self.ranges
            .values()
            .all(|[min, max]| value.is_some_and(|v| min.is_none_or(|min| v >= min) && max.is_none_or(|max| v <= max)))
    }

    pub fn facet_selected(&self, facet: Facet, value: &str) -> bool {
        self.facets.get(&facet).is_some_and(|values| values.contains(value))
    }

    pub fn toggle_facet(&mut self, facet: Facet, value: &str) {
        let values = self.facets.entry(facet).or_default();
        if !values.remove(value) {
            values.insert(value.into());
        }
        if values.is_empty() {
            self.facets.remove(&facet);
        }
    }

    /// Whether any value of `facet` is selected.
    pub fn facet_set(&self, facet: Facet) -> bool {
        self.facets.contains_key(&facet)
    }

    pub fn clear_facet(&mut self, facet: Facet) {
        self.facets.remove(&facet);
    }

    /// Whether an entity with the given facet values passes every facet
    /// with a selection: it has at least one of the selected values of each.
    fn facets_admit(&self, values: &[(Facet, Box<str>)]) -> bool {
        self.facets
            .iter()
            .all(|(facet, selected)| values.iter().any(|(f, v)| f == facet && selected.contains(v)))
    }

    pub fn kind_shown(&self, kind: EntityKind) -> bool {
        !self.hidden_kinds.contains(&kind)
    }

    /// The only kind the filters let through, if there is one: the kind
    /// the kind-specific filters restrict the results to, or the only kind
    /// switched on.
    pub fn single_kind(&self) -> Option<EntityKind> {
        match self.facet_kinds()[..] {
            [kind] => Some(kind),
            [] => {
                let mut shown = EntityKind::all().filter(|k| self.kind_shown(*k));
                shown.next().filter(|_| shown.next().is_none())
            }
            _ => None,
        }
    }

    pub fn toggle_kind(&mut self, kind: EntityKind) {
        if !self.hidden_kinds.remove(&kind) {
            self.hidden_kinds.insert(kind);
        }
    }

    /// Switches off exactly the [`DEFAULT_HIDDEN_KINDS`].
    pub fn set_default_kinds(&mut self) {
        self.hidden_kinds = DEFAULT_HIDDEN_KINDS.into_iter().collect();
    }

    /// Whether exactly the [`DEFAULT_HIDDEN_KINDS`] are off.
    pub fn kinds_default(&self) -> bool {
        self.hidden_kinds == HashSet::from(DEFAULT_HIDDEN_KINDS)
    }

    pub fn set_all_kinds(&mut self, shown: bool) {
        self.hidden_kinds = if shown {
            HashSet::new()
        } else {
            EntityKind::all().collect()
        };
    }

    /// What the filters set beyond their default, in a few words each: the
    /// kinds switched on (up to three, else how many), each range ("Level
    /// 1–2", "CR ≤ 1/2") and the selected facet values.
    pub fn summary(&self, index: &SearchIndex) -> Vec<String> {
        let mut parts = Vec::new();
        if !self.kinds_default() {
            let shown: Vec<&str> = EntityKind::all()
                .filter(|k| self.kind_shown(*k))
                .map(|k| k.label())
                .collect();
            parts.push(match shown.len() {
                0 => "no kinds".to_string(),
                1..=3 => shown.join(", "),
                n => format!("{n} kinds"),
            });
        }
        for (scale, [min, max]) in &self.ranges {
            let label = |value: f64| {
                index
                    .scale_steps(*scale)
                    .iter()
                    .find(|(_, v)| *v == value)
                    .map_or_else(|| value.to_string(), |(label, _)| label.to_string())
            };
            parts.push(match (min, max) {
                (Some(a), Some(b)) if a == b => format!("{} {}", scale.label(), label(*a)),
                (Some(a), Some(b)) => format!("{} {}–{}", scale.label(), label(*a), label(*b)),
                (Some(a), None) => format!("{} ≥ {}", scale.label(), label(*a)),
                (None, Some(b)) => format!("{} ≤ {}", scale.label(), label(*b)),
                (None, None) => continue,
            });
        }
        for values in self.facets.values() {
            parts.push(values.iter().map(|v| &**v).collect::<Vec<_>>().join(", "));
        }
        parts
    }
}

/// Escapes the characters [`Filters`] separates its parameters and values by.
fn escape_value(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace(',', "%2C")
        .replace('&', "%26")
        .replace('=', "%3D")
}

fn unescape_value(value: &str) -> String {
    value
        .replace("%2C", ",")
        .replace("%26", "&")
        .replace("%3D", "=")
        .replace("%25", "%")
}

impl fmt::Display for Filters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut params: Vec<(&str, String)> = Vec::new();
        if !self.kinds_default() {
            let (hidden, shown): (Vec<EntityKind>, Vec<EntityKind>) =
                EntityKind::all().partition(|k| self.hidden_kinds.contains(k));
            let (key, kinds) = if shown.len() <= hidden.len() {
                ("kinds", shown)
            } else {
                ("hide", hidden)
            };
            params.push((key, kinds.iter().map(EntityKind::slug).collect::<Vec<_>>().join(",")));
        }
        for (scale, [min, max]) in &self.ranges {
            let bound = |value: &Option<f64>| value.map(|v| v.to_string()).unwrap_or_default();
            params.push((scale.key(), format!("{}-{}", bound(min), bound(max))));
        }
        for (facet, values) in &self.facets {
            let values: Vec<String> = values.iter().map(|v| escape_value(v)).collect();
            params.push((facet.key(), values.join(",")));
        }
        let params: Vec<String> = params
            .into_iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        f.write_str(&params.join("&"))
    }
}

/// Parameters and values that aren't understood are left out.
impl FromStr for Filters {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut filters = Filters::default();
        for (key, value) in s.split('&').filter_map(|param| param.split_once('=')) {
            let values = value.split(',').filter(|v| !v.is_empty());
            let kinds = values.clone().filter_map(|slug| slug.parse::<EntityKind>().ok());
            if key == "kinds" {
                filters.set_all_kinds(false);
                kinds.for_each(|kind| filters.toggle_kind(kind));
            } else if key == "hide" {
                filters.hidden_kinds = kinds.collect();
            } else if let Some(scale) = [Scale::Cr, Scale::SpellLevel].into_iter().find(|s| s.key() == key) {
                let (min, max) = value.split_once('-').unwrap_or((value, value));
                filters.set_range_bound(scale, false, min.parse().ok());
                filters.set_range_bound(scale, true, max.parse().ok());
            } else if let Some(facet) = [Facet::Habitat, Facet::Rarity, Facet::SpellClass]
                .into_iter()
                .find(|f| f.key() == key)
            {
                for value in values {
                    filters
                        .facets
                        .entry(facet)
                        .or_default()
                        .insert(unescape_value(value).into());
                }
            }
        }
        Ok(filters)
    }
}

/// One entity's searchable text, lowercased.
struct IndexEntry {
    kind: EntityKind,
    /// The entity's position in its bucket's `Entities::entities_of(kind)`.
    position: usize,
    name: Box<str>,
    source: Box<str>,
    keywords: Box<[Box<str>]>,
    /// The entity's value on its kind's scale.
    scale_value: Option<f64>,
    /// As displayed, not lowercased.
    facets: Box<[(Facet, Box<str>)]>,
}

/// The lowercased search text of the entities of one bucket of the
/// library, in `EntityKind::all()` order, and what the filter menu offers
/// for them.
#[derive(Default)]
pub struct BucketIndex {
    entries: Vec<IndexEntry>,
    /// Where each entity is in the bucket, by its id; should two share an
    /// id, the first one wins.
    pub ids: HashMap<PinId, (EntityKind, usize)>,
    sources: HashSet<Box<str>>,
    facet_options: HashMap<Facet, HashSet<Box<str>>>,
    scale_steps: HashMap<Scale, Vec<(Box<str>, f64)>>,
}

impl BucketIndex {
    /// Indexes `entities`, whose spells' classes are looked up in `lookup`.
    pub fn build(entities: &Entities, lookup: &SpellLookup) -> Self {
        let mut index = BucketIndex::default();
        for kind in EntityKind::all() {
            for (position, entity) in entities.entities_of(kind).enumerate() {
                index.ids.entry(entity.id(kind)).or_insert((kind, position));
                if !index.sources.contains(entity.source()) {
                    index.sources.insert(entity.source().into());
                }
                // Nameless entities have no title to click, nor an address.
                if entity.name().trim().is_empty() {
                    continue;
                }
                let facets = facet_values(&entity, lookup);
                for (facet, value) in &facets {
                    index.facet_options.entry(*facet).or_default().insert(value.clone());
                }
                let scale = scale_value(&entity);
                if let Some((scale, label, value)) = &scale {
                    index
                        .scale_steps
                        .entry(*scale)
                        .or_default()
                        .push((label.clone(), *value));
                }
                index.entries.push(IndexEntry {
                    kind,
                    position,
                    name: entity.name().to_lowercase().into(),
                    source: entity.source().to_lowercase().into(),
                    keywords: entity.keywords().into_iter().map(|k| k.to_lowercase().into()).collect(),
                    scale_value: scale.map(|(_, _, value)| value),
                    facets: facets.into(),
                });
            }
        }
        index
    }
}

/// What the filter menu offers for the whole library, merged from its
/// buckets' indexes.
#[derive(Clone, Default)]
pub struct SearchIndex {
    /// Lowercased kind labels, indexed by `EntityKind as usize`.
    kind_labels: Vec<Box<str>>,
    /// Every source code in the library: the core rulebooks first, then the rest, each sorted case-insensitively.
    pub sources: Vec<Box<str>>,
    /// Every value of each facet in the library, in [`facet_order`].
    facet_options: HashMap<Facet, Vec<Box<str>>>,
    /// Every value on each scale in the library with its label, from lowest
    /// to highest.
    scale_steps: HashMap<Scale, Vec<(Box<str>, f64)>>,
}

impl SearchIndex {
    pub fn merge<'a>(buckets: impl Iterator<Item = &'a BucketIndex>) -> Self {
        let mut sources: HashSet<&str> = HashSet::new();
        let mut facet_options: HashMap<Facet, HashSet<&str>> = HashMap::new();
        let mut scale_steps: HashMap<Scale, Vec<(Box<str>, f64)>> = HashMap::new();
        for bucket in buckets {
            sources.extend(bucket.sources.iter().map(|s| &**s));
            for (facet, values) in &bucket.facet_options {
                facet_options
                    .entry(*facet)
                    .or_default()
                    .extend(values.iter().map(|v| &**v));
            }
            for (scale, steps) in &bucket.scale_steps {
                scale_steps.entry(*scale).or_default().extend(steps.iter().cloned());
            }
        }
        let kind_labels = EntityKind::all().map(|k| k.label().to_lowercase().into()).collect();
        let mut sources: Vec<Box<str>> = sources.into_iter().map(Box::from).collect();
        sources.sort_by_key(|s| (!is_base_source(s), s.to_lowercase()));
        let facet_options = facet_options
            .into_iter()
            .map(|(facet, values)| {
                let mut values: Vec<Box<str>> = values.into_iter().map(Box::from).collect();
                values.sort_by_cached_key(|v| facet_order(facet, v));
                (facet, values)
            })
            .collect();
        for steps in scale_steps.values_mut() {
            steps.sort_by(|a, b| a.1.total_cmp(&b.1));
            steps.dedup_by(|a, b| a.1 == b.1);
        }
        SearchIndex {
            kind_labels,
            sources,
            facet_options,
            scale_steps,
        }
    }

    /// Every value on `scale` in the library with its label, from lowest to
    /// highest.
    pub fn scale_steps(&self, scale: Scale) -> &[(Box<str>, f64)] {
        self.scale_steps.get(&scale).map_or(&[], Vec::as_slice)
    }

    /// Every value of `facet` in the library, in the order the filter lists them.
    pub fn facet_options(&self, facet: Facet) -> &[Box<str>] {
        self.facet_options.get(&facet).map_or(&[], Vec::as_slice)
    }
}

/// A query word, with its characters split out once for the word-prefix
/// matcher.
struct Needle {
    text: String,
    chars: Vec<char>,
}

impl Needle {
    fn new(word: &str) -> Self {
        let text = word.to_lowercase();
        let chars = text.chars().collect();
        Needle { text, chars }
    }
}

/// A match in the bounded result heap. Ordered worst-first (highest cost,
/// then alphabetically last), so the heap's top is the one to evict.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Candidate<'a> {
    cost: i32,
    name: &'a str,
    /// The bucket and the position of its index entry.
    entry: (usize, usize),
}

/// Whitespace-separated words each fuzzy-match against name, kind label,
/// source code, or an entity's keywords (aliases, owning class/race); an
/// entity is a hit only if every word matches at least one of those fields
/// (in any combination), so "blight bes" needs "blight" somewhere and "bes"
/// somewhere, not necessarily in the same field. Ranked by summed match cost
/// (lower is better - see [`fuzzy_cost`]), then alphabetically; a query
/// without words matches everything, so the first entities alphabetically
/// are listed. `filters` hides the kinds switched off in the filter menu
/// and, while facet values are selected, every entity of another kind or
/// without the selected values; `sources` hides the sources switched off.
pub fn search<'a>(
    library: &'a Library,
    query: &str,
    filters: &Filters,
    sources: &SourceSelection,
) -> Vec<SearchHit<'a>> {
    let needles: Vec<Needle> = query.split_whitespace().map(Needle::new).collect();
    let index = &library.search_index;
    let facet_kinds = filters.facet_kinds();
    if facet_kinds.len() > 1 {
        return Vec::new();
    }

    let cap = if needles.is_empty() && !filters.is_default() {
        usize::MAX
    } else {
        MAX_RESULTS
    };
    let mut best: BinaryHeap<Candidate> = BinaryHeap::with_capacity(MAX_RESULTS + 1);
    let buckets = library.buckets();
    let entries = buckets
        .iter()
        .enumerate()
        .flat_map(|(b, bucket)| bucket.index.entries.iter().enumerate().map(move |(i, e)| ((b, i), e)));
    for (i, entry) in entries {
        if !filters.kind_shown(entry.kind)
            || !sources.shown(&entry.source)
            || facet_kinds.first().is_some_and(|kind| *kind != entry.kind)
            || !filters.facets_admit(&entry.facets)
            || !filters.ranges_admit(entry.scale_value)
        {
            continue;
        }
        let kind_label = &index.kind_labels[entry.kind as usize];
        let mut total = 0;
        let mut matched_all = true;
        for needle in &needles {
            let keywords = entry
                .keywords
                .iter()
                .map(|k| fuzzy_cost(k, needle).map(|c| c + KEYWORD_PENALTY));
            let best_cost = [
                fuzzy_cost(&entry.name, needle),
                fuzzy_cost(kind_label, needle).map(|c| c + FIELD_PENALTY),
                fuzzy_cost(&entry.source, needle).map(|c| c + FIELD_PENALTY),
            ]
            .into_iter()
            .chain(keywords)
            .flatten()
            .min();
            match best_cost {
                Some(cost) => total += cost,
                None => {
                    matched_all = false;
                    break;
                }
            }
        }
        if !matched_all {
            continue;
        }
        let candidate = Candidate {
            cost: total,
            name: &entry.name,
            entry: i,
        };
        if best.len() < cap {
            best.push(candidate);
        } else if best.peek().is_some_and(|worst| candidate < *worst) {
            best.pop();
            best.push(candidate);
        }
    }

    let mut chosen = best.into_sorted_vec();
    // Spells alone are listed by level, monsters alone by CR, then by name.
    if matches!(filters.single_kind(), Some(EntityKind::Spells | EntityKind::Bestiary)) {
        let scale = |c: &Candidate| {
            buckets[c.entry.0].index.entries[c.entry.1]
                .scale_value
                .unwrap_or(f64::INFINITY)
        };
        chosen.sort_by(|a, b| scale(a).total_cmp(&scale(b)).then_with(|| a.name.cmp(b.name)));
    }
    chosen
        .into_iter()
        .filter_map(|c| {
            let bucket = &buckets[c.entry.0];
            let entry = &bucket.index.entries[c.entry.1];
            Some(SearchHit {
                kind: entry.kind,
                entity: bucket.entities.entity_at(entry.kind, entry.position)?,
            })
        })
        .collect()
}

/// Lower is a better match; `None` means `needle` doesn't match `haystack`
/// at all. The haystack must already be lowercased. Cheap exact/prefix/
/// substring cases are checked first since they're both the most common
/// queries and the best possible matches; anything else falls back to
/// [`word_prefix_cost`], which requires each piece of `needle` to align to
/// a haystack *word's* start (like "smogre" -> "smoke grenade") rather than
/// letting it scatter anywhere - a plain character-subsequence scan is too
/// permissive here, since almost any short needle turns out to be *some*
/// subsequence of a long enough haystack.
fn fuzzy_cost(haystack: &str, needle: &Needle) -> Option<i32> {
    if needle.chars.is_empty() {
        return Some(0);
    }
    if haystack == needle.text {
        return Some(0);
    }
    if let Some(pos) = haystack.find(&needle.text) {
        // Prefix beats an internal substring; both beat a word-prefix match.
        return Some(if pos == 0 { 1 } else { 2 + pos as i32 });
    }
    word_prefix_cost(haystack, &needle.chars)
}

/// Whether `needle` can be split into consecutive chunks that are each a
/// prefix of a haystack word, in order - "smogre" as "smo"+"gre" against
/// "smoke grenade", or "rss" as "r"+"s"+"s" against "ring of spell storing"
/// (skipping "of"). Greedy (each word consumes the longest run of
/// remaining needle it shares a prefix with, no backtracking) rather than
/// an exhaustive search: simple, fast enough to run across the whole
/// corpus on every keystroke, and right for the word-initial queries this
/// is meant to catch.
fn word_prefix_cost(haystack: &str, needle: &[char]) -> Option<i32> {
    let mut words = 0;
    let mut consumed = 0;
    let mut cost = 50; // always ranks behind an exact/prefix/substring match
    for word in haystack.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        words += 1;
        if consumed == needle.len() {
            continue;
        }
        let common = word
            .chars()
            .zip(&needle[consumed..])
            .take_while(|(h, n)| h == *n)
            .count();
        if common == 0 {
            cost += 3; // this word contributed nothing - skipped over
            continue;
        }
        if common < word.chars().count() {
            cost += 2; // only a partial prefix of the word was used
        }
        consumed += common;
    }
    // Single-word haystacks: the fast paths above already cover them.
    (words >= 2 && consumed == needle.len()).then_some(cost)
}

#[cfg(test)]
mod tests {
    use super::{fuzzy_cost, Facet, Filters, Needle, Scale};
    use crate::routes::EntityKind;

    fn cost(haystack: &str, needle: &str) -> Option<i32> {
        fuzzy_cost(haystack, &Needle::new(needle))
    }

    #[test]
    fn filters_are_default_until_changed() {
        let mut filters = Filters::default();
        assert!(filters.is_default());
        filters.toggle_kind(EntityKind::Spells);
        assert!(!filters.is_default());
        filters.set_all_kinds(true);
        assert!(!filters.is_default());
        filters.set_default_kinds();
        assert!(filters.is_default());
    }

    #[test]
    fn group_filters_restrict_the_results_to_their_kind() {
        let mut filters = Filters::default();
        filters.set_range_bound(Scale::Cr, false, Some(1.0));
        assert_eq!(filters.facet_kinds(), [EntityKind::Bestiary]);
        filters.toggle_facet(Facet::Habitat, "Forest");
        assert_eq!(filters.facet_kinds(), [EntityKind::Bestiary]);
        assert!(!filters.is_default());
        filters.set_range_bound(Scale::SpellLevel, true, Some(3.0));
        assert_eq!(filters.facet_kinds(), [EntityKind::Bestiary, EntityKind::Spells]);
        filters.set_range_bound(Scale::Cr, false, None);
        filters.clear_range(Scale::SpellLevel);
        filters.clear_facet(Facet::Habitat);
        assert!(filters.is_default());
    }

    #[test]
    fn ranges_are_open_at_an_unset_end() {
        let mut filters = Filters::default();
        assert!(filters.ranges_admit(None));
        filters.set_range_bound(Scale::Cr, true, Some(0.5));
        assert!(filters.ranges_admit(Some(0.0)));
        assert!(filters.ranges_admit(Some(0.5)));
        assert!(!filters.ranges_admit(Some(1.0)));
        assert!(!filters.ranges_admit(None));
        filters.set_range_bound(Scale::Cr, false, Some(0.125));
        assert!(!filters.ranges_admit(Some(0.0)));
    }

    #[test]
    fn facets_admit_entities_with_one_selected_value_of_each() {
        let mut filters = Filters::default();
        filters.toggle_facet(Facet::Habitat, "Forest");
        filters.toggle_facet(Facet::Habitat, "Hill");
        filters.toggle_facet(Facet::SpellClass, "Wizard");
        let forest_wizard = [(Facet::Habitat, "Forest".into()), (Facet::SpellClass, "Wizard".into())];
        let forest_only = [(Facet::Habitat, "Forest".into())];
        assert!(filters.facets_admit(&forest_wizard));
        assert!(!filters.facets_admit(&forest_only));
    }

    #[test]
    fn filters_round_trip_through_their_parameters() {
        assert_eq!(Filters::default().to_string(), "");
        let mut filters = Filters::default();
        filters.set_all_kinds(false);
        filters.toggle_kind(EntityKind::Spells);
        filters.set_range_bound(Scale::SpellLevel, false, Some(1.0));
        filters.set_range_bound(Scale::Cr, true, Some(0.125));
        filters.toggle_facet(Facet::SpellClass, "Wizard");
        filters.toggle_facet(Facet::SpellClass, "A, B & C=100%");
        filters.toggle_facet(Facet::Rarity, "Very Rare");
        assert_eq!(
            filters.to_string(),
            "kinds=spells&cr=-0.125&level=1-&rarity=Very Rare&class=A%2C B %26 C%3D100%25,Wizard"
        );
        assert_eq!(filters.to_string().parse::<Filters>().unwrap(), filters);
        let mut filters = Filters::default();
        filters.toggle_kind(EntityKind::Bestiary);
        assert_eq!(filters.to_string(), "hide=bestiary,recipes,decks,cards,crochet");
        assert_eq!(filters.to_string().parse::<Filters>().unwrap(), filters);
        assert_eq!("level=2&nonsense=1&kinds=nokind".parse::<Filters>().unwrap(), {
            let mut f = Filters::default();
            f.set_all_kinds(false);
            f.set_range_bound(Scale::SpellLevel, false, Some(2.0));
            f.set_range_bound(Scale::SpellLevel, true, Some(2.0));
            f
        });
    }

    #[test]
    fn exact_match_is_free() {
        assert_eq!(cost("goblin", "goblin"), Some(0));
    }

    #[test]
    fn prefix_beats_substring() {
        let prefix = cost("bestiary", "bes").unwrap();
        let substring = cost("hobestiary", "bes").unwrap();
        assert!(prefix < substring);
    }

    #[test]
    fn word_initials_match_across_words() {
        // "smogre" <- "smo"+"gre", the start of each word in "smoke grenade".
        assert!(cost("smoke grenade", "smogre").is_some());
        // "rss" <- "r"+"s"+"s", skipping "of".
        assert!(cost("ring of spell storing", "rss").is_some());
    }

    #[test]
    fn word_initials_do_not_match_unrelated_words() {
        // Every character of "blight" happens to occur, in order, somewhere
        // in this phrase - but not at any word's start, so a plain
        // character-subsequence scan would wrongly accept it.
        assert_eq!(cost("blessing of health", "blight"), None);
    }

    #[test]
    fn single_word_gappy_match_is_rejected() {
        // "bes" is a subsequence of "blessy" (b, then e, then s) but not a
        // prefix of it or of any word within it (there's only one word).
        assert_eq!(cost("blessy", "bes"), None);
    }

    #[test]
    fn missing_characters_do_not_match() {
        assert_eq!(cost("goblin", "zzz"), None);
    }

    #[test]
    fn kind_prefix_matches_but_unrelated_kind_does_not() {
        assert!(cost("bestiary", "bes").is_some());
        assert_eq!(cost("spells", "bes"), None);
    }
}
