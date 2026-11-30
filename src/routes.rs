use std::fmt;
use std::str::FromStr;

use dioxus::prelude::*;
use dioxus::router::{FromRouteSegments, ToRouteSegments};

use crate::layout::RootLayout;
use crate::pages::book::BookPage;
use crate::pages::entity_detail::EntityDetailPage;
use crate::pages::home::{PinnedPage, ResultsPage};
use crate::pages::sources::SourcesPage;
use crate::pins::PinList;
use crate::search::Filters;
use crate::EntityTarget;

/// The kinds of reference entities the app knows about.
/// Declaration order must match [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    Bestiary,
    Spells,
    Items,
    Classes,
    Subclasses,
    ClassFeatures,
    SubclassFeatures,
    Races,
    Backgrounds,
    Feats,
    Conditions,
    Objects,
    Actions,
    Hazards,
    Deities,
    Vehicles,
    VariantRules,
    OptionalFeatures,
    Rewards,
    Psionics,
    Recipes,
    CultsBoons,
    Languages,
    CharOptions,
    Facilities,
    ItemProperties,
    ItemMasteries,
    Skills,
    Senses,
    Tables,
    Decks,
    Cards,
    Encounters,
    LegendaryGroups,
    CrochetPatterns,
    Rules,
    Books,
}

/// Per-kind presentation: the route/persistence slug, the label shown in
/// the kind tag (and matched by search), and the tag's colors. The classes
/// are literal Tailwind classes (not built from a format string) so the
/// Tailwind JIT scanner - which only sees complete class names in the
/// source text - generates the CSS for each of them.
struct KindInfo {
    slug: &'static str,
    label: &'static str,
    badge: &'static str,
}

const fn info(slug: &'static str, label: &'static str, badge: &'static str) -> KindInfo {
    KindInfo { slug, label, badge }
}

const KINDS: [(EntityKind, KindInfo); 37] = [
    (
        EntityKind::Bestiary,
        info("bestiary", "Bestiary", "bg-red-50 text-red-700"),
    ),
    (
        EntityKind::Spells,
        info("spells", "Spells", "bg-purple-50 text-purple-700"),
    ),
    (EntityKind::Items, info("items", "Items", "bg-amber-50 text-amber-700")),
    (
        EntityKind::Classes,
        info("classes", "Classes", "bg-blue-50 text-blue-700"),
    ),
    (
        EntityKind::Subclasses,
        info("subclasses", "Subclasses", "bg-sky-50 text-sky-700"),
    ),
    (
        EntityKind::ClassFeatures,
        info("classfeatures", "Class Features", "bg-blue-50 text-blue-900"),
    ),
    (
        EntityKind::SubclassFeatures,
        info("subclassfeatures", "Subclass Features", "bg-sky-50 text-sky-900"),
    ),
    (EntityKind::Races, info("races", "Races", "bg-green-50 text-green-700")),
    (
        EntityKind::Backgrounds,
        info("backgrounds", "Backgrounds", "bg-teal-50 text-teal-700"),
    ),
    (EntityKind::Feats, info("feats", "Feats", "bg-pink-50 text-pink-700")),
    (
        EntityKind::Conditions,
        info("conditions", "Conditions & Diseases", "bg-orange-50 text-orange-700"),
    ),
    (
        EntityKind::Objects,
        info("objects", "Objects", "bg-stone-100 text-stone-700"),
    ),
    (
        EntityKind::Actions,
        info("actions", "Actions", "bg-cyan-50 text-cyan-700"),
    ),
    (
        EntityKind::Hazards,
        info("hazards", "Hazards", "bg-rose-50 text-rose-700"),
    ),
    (
        EntityKind::Deities,
        info("deities", "Deities", "bg-yellow-50 text-yellow-700"),
    ),
    (
        EntityKind::Vehicles,
        info("vehicles", "Vehicles", "bg-lime-50 text-lime-700"),
    ),
    (
        EntityKind::VariantRules,
        info("variantrules", "Variant Rules", "bg-emerald-50 text-emerald-700"),
    ),
    (
        EntityKind::OptionalFeatures,
        info(
            "optionalfeatures",
            "Optional Features",
            "bg-fuchsia-50 text-fuchsia-700",
        ),
    ),
    (
        EntityKind::Rewards,
        info("rewards", "Rewards", "bg-violet-50 text-violet-700"),
    ),
    (
        EntityKind::Psionics,
        info("psionics", "Psionics", "bg-indigo-50 text-indigo-700"),
    ),
    (
        EntityKind::Recipes,
        info("recipes", "Recipes", "bg-orange-100 text-orange-800"),
    ),
    (
        EntityKind::CultsBoons,
        info("cultsboons", "Cults & Boons", "bg-red-100 text-red-800"),
    ),
    (
        EntityKind::Languages,
        info("languages", "Languages", "bg-blue-100 text-blue-800"),
    ),
    (
        EntityKind::CharOptions,
        info("charoptions", "Character Options", "bg-green-100 text-green-800"),
    ),
    (
        EntityKind::Facilities,
        info("facilities", "Bastion Facilities", "bg-teal-100 text-teal-800"),
    ),
    (
        EntityKind::ItemProperties,
        info("itemproperties", "Item Properties", "bg-amber-100 text-amber-800"),
    ),
    (
        EntityKind::ItemMasteries,
        info("itemmasteries", "Item Masteries", "bg-yellow-100 text-yellow-800"),
    ),
    (
        EntityKind::Skills,
        info("skills", "Skills", "bg-cyan-100 text-cyan-800"),
    ),
    (EntityKind::Senses, info("senses", "Senses", "bg-sky-100 text-sky-800")),
    (
        EntityKind::Tables,
        info("tables", "Tables", "bg-gray-100 text-gray-700"),
    ),
    (
        EntityKind::Decks,
        info("decks", "Decks", "bg-purple-100 text-purple-800"),
    ),
    (EntityKind::Cards, info("cards", "Cards", "bg-pink-100 text-pink-800")),
    (
        EntityKind::Encounters,
        info("encounters", "Encounters", "bg-rose-100 text-rose-800"),
    ),
    (
        EntityKind::LegendaryGroups,
        info("legendarygroups", "Legendary Groups", "bg-red-50 text-red-900"),
    ),
    (
        EntityKind::CrochetPatterns,
        info("crochet", "Crochet Patterns", "bg-slate-100 text-slate-600"),
    ),
    (
        EntityKind::Rules,
        info("rules", "Book Rules", "bg-emerald-100 text-emerald-800"),
    ),
    (EntityKind::Books, info("books", "Books", "bg-lime-100 text-lime-800")),
];

impl EntityKind {
    pub fn all() -> impl Iterator<Item = EntityKind> {
        KINDS.iter().map(|(kind, _)| *kind)
    }

    fn info(&self) -> &'static KindInfo {
        &KINDS[*self as usize].1
    }

    pub fn label(&self) -> &'static str {
        self.info().label
    }

    /// A distinct tag color per kind so the kind tag is
    /// scannable at a glance across a grid mixing many kinds.
    pub fn badge_classes(&self) -> &'static str {
        self.info().badge
    }

    pub fn slug(&self) -> &'static str {
        self.info().slug
    }
}

impl fmt::Display for EntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

#[derive(Debug, Clone)]
pub struct UnknownEntityKind(String);

impl fmt::Display for UnknownEntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown entity kind '{}'", self.0)
    }
}

impl FromStr for EntityKind {
    type Err = UnknownEntityKind;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        EntityKind::all()
            .find(|k| k.slug() == s)
            .ok_or_else(|| UnknownEntityKind(s.to_string()))
    }
}

/// Round-trips through the route slug rather than deriving directly, so the
/// serialized form stays decoupled from the enum's variant order.
impl serde::Serialize for EntityKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> serde::Deserialize<'de> for EntityKind {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Which view the page shows: the search results, the pinned entities, a
/// single entity in full or the list of sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Results,
    Pins,
    Detail,
    Sources,
}

/// The entity the segments of a detail route name (`kind/source/name`), if
/// any. The router leaves '/' and '%' unescaped when it writes a segment,
/// which would split a name such as "Armor (+1/+2)" into two segments (and
/// misread a literal "%2F"), so both are escaped here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DetailSegments(pub Option<EntityTarget>);

fn escape_segment(segment: &str) -> String {
    segment.replace('%', "%25").replace('/', "%2F")
}

impl ToRouteSegments for DetailSegments {
    fn display_route_segments(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(target) = &self.0 else {
            return Ok(());
        };
        [
            target.kind.to_string(),
            escape_segment(&target.source),
            escape_segment(&target.name),
        ]
        .display_route_segments(f)
    }
}

/// Segments that don't name a known kind name no entity.
impl FromRouteSegments for DetailSegments {
    type Err = std::convert::Infallible;

    fn from_route_segments(segments: &[&str]) -> Result<Self, Self::Err> {
        let target = match segments {
            [kind, source, name] => kind.parse().ok().map(|kind| EntityTarget {
                kind,
                source: source.to_string(),
                name: name.to_string(),
            }),
            _ => None,
        };
        Ok(DetailSegments(target))
    }
}

/// The search query, as the single segment of the search route (escaped like
/// [`DetailSegments`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchText(pub String);

impl ToRouteSegments for SearchText {
    fn display_route_segments(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return Ok(());
        }
        [escape_segment(&self.0)].display_route_segments(f)
    }
}

impl FromRouteSegments for SearchText {
    type Err = std::convert::Infallible;

    fn from_route_segments(segments: &[&str]) -> Result<Self, Self::Err> {
        Ok(SearchText(segments.join("/")))
    }
}

/// The filters of the search results, as the fragment of the search route
/// (empty, and left out, while they are the default). The router decodes the
/// fragment before parsing it, so the escapes [`Filters`] writes are escaped
/// once more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchFilters(pub Filters);

impl fmt::Display for SearchFilters {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_string().replace('%', "%25"))
    }
}

impl FromStr for SearchFilters {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(SearchFilters)
    }
}

#[derive(Clone, Debug, PartialEq, Routable)]
pub enum Route {
    #[layout(RootLayout)]
    #[route("/")]
    Home {},
    #[route("/pins/:..pins")]
    Pins { pins: PinList },
    #[route("/search/:..query#:filters")]
    Search { query: SearchText, filters: SearchFilters },
    #[route("/entities/:..detail")]
    EntityDetail { detail: DetailSegments },
    #[route("/books/:source/:..section")]
    Book { source: String, section: Vec<String> },
    #[route("/sources")]
    Sources {},
    #[end_layout]
    #[route("/:..segments")]
    NotFound { segments: Vec<String> },
}

impl Route {
    /// The detail view showing `target`. A book is shown by its page.
    pub fn detail_of(target: Option<EntityTarget>) -> Route {
        match target {
            Some(EntityTarget {
                kind: EntityKind::Books,
                source,
                ..
            }) => Route::Book {
                source,
                section: Vec::new(),
            },
            target => Route::EntityDetail {
                detail: DetailSegments(target),
            },
        }
    }

    pub fn search(query: &str, filters: &Filters) -> Route {
        Route::Search {
            query: SearchText(query.to_string()),
            filters: SearchFilters(filters.clone()),
        }
    }

    /// The view this route is; `None` for the page that is none of them.
    pub fn view(&self) -> Option<View> {
        match self {
            Route::Home {} | Route::Pins { .. } => Some(View::Pins),
            Route::Search { .. } => Some(View::Results),
            Route::EntityDetail { .. } | Route::Book { .. } => Some(View::Detail),
            Route::Sources {} => Some(View::Sources),
            Route::NotFound { .. } => None,
        }
    }
}

#[component]
fn Home() -> Element {
    rsx! {
        PinnedPage {}
    }
}

/// The address spells out the pins; the page shows the pins themselves.
#[component]
fn Pins(pins: PinList) -> Element {
    let _ = pins;
    rsx! {
        PinnedPage {}
    }
}

/// The address carries the filters; the page shows those the filter menu
/// sets, which follow it.
#[component]
fn Search(query: SearchText, filters: SearchFilters) -> Element {
    let _ = filters;
    rsx! {
        ResultsPage { query: query.0 }
    }
}

#[component]
fn EntityDetail(detail: DetailSegments) -> Element {
    rsx! {
        EntityDetailPage { target: detail.0 }
    }
}

#[component]
fn Book(source: String, section: Vec<String>) -> Element {
    rsx! {
        BookPage { source, section }
    }
}

#[component]
fn Sources() -> Element {
    rsx! {
        SourcesPage {}
    }
}

#[component]
fn NotFound(segments: Vec<String>) -> Element {
    let path = segments.join("/");
    rsx! {
        div { class: "p-8 text-center text-gray-500", "Nothing here: /{path}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Facet;

    fn target(kind: EntityKind, source: &str, name: &str) -> EntityTarget {
        EntityTarget {
            kind,
            source: source.into(),
            name: name.into(),
        }
    }

    #[test]
    fn kind_table_follows_declaration_order() {
        for (i, (kind, _)) in KINDS.iter().enumerate() {
            assert_eq!(*kind as usize, i, "{kind:?} is out of order in KINDS");
        }
    }

    #[test]
    fn names_and_queries_survive_the_url() {
        for text in ["Legendary Resistance (4/Day)", "a/b c?d#e%f", "100%2F", "Cloak"] {
            let route = Route::detail_of(Some(target(EntityKind::Items, "XDMG", text)));
            assert_eq!(route.to_string().parse::<Route>().unwrap(), route, "{text}");
            let route = Route::search(text, &Filters::default());
            assert_eq!(route.to_string().parse::<Route>().unwrap(), route, "{text}");
        }
    }

    #[test]
    fn filters_survive_the_search_url() {
        let mut filters = Filters::default();
        filters.toggle_facet(Facet::SpellClass, "Wizard");
        filters.toggle_facet(Facet::SpellClass, "100%, & more=");
        filters.toggle_facet(Facet::Rarity, "Very Rare");
        let route = Route::search("a/b #c", &filters);
        assert_eq!(route.to_string().parse::<Route>().unwrap(), route, "{route}");
        let mut filters = Filters::default();
        filters.toggle_facet(Facet::SpellClass, "Wizard");
        assert_eq!(Route::search("fire", &filters).to_string(), "/search/fire#class=Wizard");
    }

    #[test]
    fn views_round_trip_through_the_url() {
        let ghoul = target(EntityKind::Bestiary, "XMM", "Ghoul");
        for route in [
            Route::search("", &Filters::default()),
            Route::search("blight bes", &Filters::default()),
            Route::Pins {
                pins: PinList::default(),
            },
            Route::detail_of(None),
            Route::detail_of(Some(ghoul.clone())),
            Route::Sources {},
        ] {
            assert_eq!(route.to_string().parse::<Route>().unwrap(), route, "{route}");
        }
        assert_eq!(Route::search("", &Filters::default()).to_string(), "/search");
        assert_eq!(
            Route::Pins {
                pins: PinList::default()
            }
            .to_string(),
            "/pins"
        );
        assert_eq!(
            Route::detail_of(Some(ghoul)).to_string(),
            "/entities/bestiary/XMM/Ghoul"
        );
    }

    #[test]
    fn a_book_is_shown_by_its_page_in_the_detail_view() {
        let route = Route::detail_of(Some(target(EntityKind::Books, "TST", "Test Book")));
        assert_eq!(route.to_string(), "/books/TST");
        assert_eq!(route.view(), Some(View::Detail));
    }

    #[test]
    fn slugs_round_trip() {
        for kind in EntityKind::all() {
            assert_eq!(kind.to_string().parse::<EntityKind>().unwrap(), kind);
        }
    }
}
