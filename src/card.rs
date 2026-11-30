//! The entity card: a fixed-width, fixed-height (~3:4) rendering of one
//! entity's statblock, with a pin toggle in the top-right corner (the
//! statblock's title flows around it). Used for the pinned grid / search
//! results, and at full size in the detail view.

use dioxus::prelude::*;

use crate::data::{is_base_source, EntityRef, Library};
use crate::layout::LoadingNotice;
use crate::pages::sources::{ActionNotice, ErrorNotice};
use crate::pins::Pins;
use crate::render::RenderCtx;
use crate::routes::{EntityKind, Route};
use crate::sources::SourceSelection;
use crate::state::LibrarySignal;
use crate::viewport::Viewport;
use crate::{EntityTarget, HomebrewLoad, HoverSignal, Reload, ReloadRequest};

/// The colors of a source's tag: the core rulebooks, the homebrew sources
/// and every other source each have their own.
pub fn source_badge_classes(source: &str, lib: &Library) -> &'static str {
    if is_base_source(source) {
        "bg-yellow-100 text-yellow-800 ring-1 ring-inset ring-yellow-300"
    } else if lib.is_homebrew(source) {
        HOMEBREW_BADGE
    } else {
        "bg-indigo-50 text-indigo-700"
    }
}

/// The colors of a homebrew source's tag.
pub const HOMEBREW_BADGE: &str = "bg-teal-50 text-teal-700 ring-1 ring-inset ring-teal-200";

/// The shape and type of a tag.
const TAG: &str = "rounded px-1.75 py-0.5 align-middle text-[10px] font-medium uppercase tracking-wide";

/// The source + kind tag pair shown inline after an entity's title; they
/// wrap along with the title text. The three core rulebooks get
/// their own gold tag color since nearly every card traces back to one of
/// them; every source tag's tooltip names its sourcebook in full where
/// known.
pub fn kind_source_tags(kind: EntityKind, source: &str, lib: &Library) -> Element {
    let source_classes = source_badge_classes(source, lib);
    let source_title = lib.source_full_name(source).unwrap_or(source).to_string();
    rsx! {
        span { class: "ml-1.5 {TAG} {source_classes}",
            title: "{source_title}",
            "{lib.source_label(source)}"
        }
        span { class: "ml-1 {TAG} {kind.badge_classes()}",
            title: "{kind.label()}",
            "{kind.label()}"
        }
    }
}

/// An entity's name as a link to the entity in the detail view (for a book,
/// its page).
pub fn title_link(kind: EntityKind, source: &str, name: &str, ctx: RenderCtx) -> Element {
    let target = EntityTarget {
        kind,
        source: source.to_string(),
        name: name.to_string(),
    };
    let to = Route::detail_of(Some(target));
    rsx! {
        Link { class: "cursor-pointer hover:underline", to, {crate::render::render_inline(name, ctx)} }
    }
}

/// A grid card's size, as factors (height x width) of the base card.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CardSize {
    /// 1 x 1
    Base,
    /// 2 x 1
    Tall,
    /// 2 x 2
    Large,
}

/// Base card and grid gap, in rem; `Base.classes()` and the grids' `gap-4`
/// must agree with them.
const CARD_WIDTH: f64 = 20.0;
const CARD_HEIGHT: f64 = 29.0;
const GAP: f64 = 1.0;
/// What the page takes from the window around the grid (`layout::RootLayout`):
/// `px-4` on each side, `pt-20` above for the search bar and `pb-4` below.
const PAGE_MARGIN_X: f64 = 2.0;
const PAGE_MARGIN_Y: f64 = 6.0;

impl CardSize {
    /// (rows, columns) of base cards this size spans.
    fn factors(self) -> (f64, f64) {
        match self {
            CardSize::Base => (1.0, 1.0),
            CardSize::Tall => (2.0, 1.0),
            CardSize::Large => (2.0, 2.0),
        }
    }

    fn classes(self) -> &'static str {
        match self {
            CardSize::Base => "h-[29rem] w-[20rem]",
            CardSize::Tall => "h-[59rem] w-[20rem]",
            CardSize::Large => "h-[59rem] w-[41rem]",
        }
    }

    /// Whether `count` cards of this size fit into the window at once,
    /// wrapped into as many columns as the width allows.
    fn fits(self, count: usize, viewport: Viewport) -> bool {
        let (rows, columns) = self.factors();
        let width = columns * CARD_WIDTH + (columns - 1.0) * GAP;
        let height = rows * CARD_HEIGHT + (rows - 1.0) * GAP;
        let per_row = ((viewport.width - PAGE_MARGIN_X + GAP) / (width + GAP)).floor();
        if per_row < 1.0 {
            return false;
        }
        let grid_rows = (count as f64 / per_row).ceil();
        grid_rows * (height + GAP) - GAP <= viewport.height - PAGE_MARGIN_Y
    }

    /// Whether the window is too narrow to lay out two base cards side by
    /// side. Unmeasured (zero-width) windows don't count.
    pub fn single_column(viewport: Viewport) -> bool {
        let two_cards = 2.0 * CARD_WIDTH + GAP;
        viewport.width > 0.0 && viewport.width - PAGE_MARGIN_X < two_cards
    }

    /// The largest size at which all `count` cards are on screen without
    /// scrolling, or `Base` when none is.
    pub fn fitting(count: usize, viewport: Viewport) -> Self {
        [CardSize::Large, CardSize::Tall]
            .into_iter()
            .find(|size| size.fits(count, viewport))
            .unwrap_or(CardSize::Base)
    }
}

/// An entity reduced to one line - the title (followed by a spell's level
/// and school or a monster's challenge rating) and its tags, with the pin toggle right-aligned - for single-column
/// windows, where full cards would leave next to nothing of the result
/// list visible (especially with the on-screen keyboard open), and long
/// result lists. Clicking the title opens the entity like a card's title
/// does.
#[component]
pub fn EntityRow(kind: EntityKind, source: String, name: String) -> Element {
    let library = use_context::<LibrarySignal>();
    let hover = use_context::<HoverSignal>();
    let mut pins = use_context::<Pins>();
    let Some(lib) = library.read().clone() else {
        return rsx! {};
    };
    let Some(entity) = lib.find_ci(kind, Some(&source), &name) else {
        return rsx! {};
    };
    let (source, name) = (entity.source().to_string(), entity.name().to_string());
    let subtitle = match &entity {
        EntityRef::Spell(spell) => Some(crate::statblock::format_level_school(spell)),
        EntityRef::Monster(monster) => monster
            .cr
            .as_ref()
            .and_then(crate::statblock::format::cr_string)
            .map(|cr| format!("CR {cr}")),
        _ => None,
    };
    let ctx = RenderCtx::new(&lib, hover);
    let pinned = pins.is_pinned(kind, &source, &name);
    let toggle = {
        let (source, name) = (source.clone(), name.clone());
        move |_| pins.toggle(kind, &source, &name)
    };

    rsx! {
        div { class: "flex items-center gap-2 py-0.5",
            // One line, whose overflow fades out before the pin toggle.
            div { class: "min-w-0 flex-1 overflow-hidden whitespace-nowrap text-base font-bold leading-tight [mask-image:linear-gradient(to_right,black_calc(100%-1.5rem),transparent)]",
                {title_link(kind, &source, &name, ctx)}
                if let Some(subtitle) = subtitle {
                    span { class: "ml-2 text-sm font-normal text-gray-600", "{subtitle}" }
                }
                {kind_source_tags(kind, &source, &lib)}
            }
            button {
                class: if pinned {
                    "shrink-0 rounded-full bg-blue-600 px-1.75 py-0.5 text-xs text-white"
                } else {
                    "shrink-0 rounded-full border border-gray-300 bg-white px-1.75 py-0.5 text-xs text-gray-500 hover:border-gray-400"
                },
                title: if pinned { "Unpin" } else { "Pin" },
                onclick: toggle,
                if pinned { "📌" } else { "📍" }
            }
        }
    }
}

/// What a card says when the library has no `name` of `source`. For a
/// homebrew source that is switched off, it offers to switch it on (whether
/// the source has such an entity is only known once it is loaded), and
/// shows the progress while it loads.
#[component]
fn NotFound(source: String, name: String) -> Element {
    let library = use_context::<LibrarySignal>();
    let mut sources = use_context::<Signal<SourceSelection>>();
    let reload = use_context::<ReloadRequest>();
    let HomebrewLoad { busy, progress } = use_context::<HomebrewLoad>();
    let not_found = rsx! {
        ErrorNotice { "{name} ({source}) not found." }
    };
    let Some(brew) = library.read().as_ref().and_then(|lib| {
        lib.homebrew
            .iter()
            .find(|s| s.code.eq_ignore_ascii_case(&source))
            .cloned()
    }) else {
        return not_found;
    };
    if !sources.read().homebrew_enabled(&brew.code) {
        return rsx! {
            ActionNotice {
                button: "Switch it on",
                onclick: move |_| {
                    sources.write().toggle_homebrew(&brew.code);
                    reload.send(Reload::Homebrew);
                },
                "{name} is from the homebrew source "
                i { "{brew.title}" }
                ", which is switched off."
            }
        };
    }
    let text = progress();
    match (text.is_empty(), busy()) {
        (true, _) => not_found,
        (false, true) => rsx! {
            LoadingNotice { text }
        },
        // Why loading the homebrew failed.
        (false, false) => rsx! {
            ErrorNotice { "{text}" }
        },
    }
}

#[component]
pub fn EntityCard(
    kind: EntityKind,
    source: String,
    name: String,
    #[props(default = false)] full: bool,
    #[props(default = CardSize::Base)] size: CardSize,
) -> Element {
    let library = use_context::<LibrarySignal>();
    let mut pins = use_context::<Pins>();
    let hover = use_context::<HoverSignal>();
    // A card's body is only built once the card has scrolled into view: a
    // search shows up to 60 cards, but only the few on screen are worth
    // rendering. Cards have a fixed size, so the empty ones keep the layout.
    let mut visible = use_signal(|| full);
    let Some(lib) = library.read().clone() else {
        return rsx! {};
    };

    let size_class = if full {
        "detail relative w-full overflow-x-hidden bg-white".to_string()
    } else {
        format!(
            "relative {} max-w-full shrink-0 overflow-y-auto overflow-x-hidden rounded border border-gray-50 bg-gray-50 p-2 shadow-sm",
            size.classes()
        )
    };

    let Some(entity) = lib.find_ci(kind, Some(&source), &name) else {
        return rsx! {
            div { class: size_class, NotFound { source, name } }
        };
    };
    let canonical_source = entity.source().to_string();
    let canonical_name = entity.name().to_string();
    let pinned = pins.is_pinned(kind, &canonical_source, &canonical_name);
    let onclick = {
        let source = canonical_source.clone();
        let name = canonical_name.clone();
        move |_| pins.toggle(kind, &source, &name)
    };

    let ctx = RenderCtx::new(&lib, hover);

    rsx! {
        div {
            class: size_class,
            onvisible: move |evt: VisibleEvent| {
                if !visible() && evt.is_intersecting().unwrap_or(false) {
                    visible.set(true);
                }
            },
            button {
                class: if pinned {
                    "float-right ml-1 rounded-full bg-blue-600 px-1.75 py-0.5 text-xs text-white"
                } else {
                    "float-right ml-1 rounded-full border border-gray-300 bg-white px-1.75 py-0.5 text-xs text-gray-500 hover:border-gray-400"
                },
                title: if pinned { "Unpin" } else { "Pin" },
                onclick,
                if pinned { "📌" } else { "📍" }
            }
            if visible() {
                {crate::statblock::render(&entity, kind, &canonical_name, ctx)}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CardSize;
    use crate::viewport::Viewport;

    fn full_hd() -> Viewport {
        Viewport {
            width: 120.0,
            height: 67.5,
        }
    }

    #[test]
    fn few_cards_grow_to_fill_the_window() {
        assert_eq!(CardSize::fitting(1, full_hd()), CardSize::Large);
        assert_eq!(CardSize::fitting(2, full_hd()), CardSize::Large);
        assert_eq!(CardSize::fitting(4, full_hd()), CardSize::Tall);
    }

    #[test]
    fn six_tall_cards_fit() {
        assert_eq!(
            CardSize::fitting(
                6,
                Viewport {
                    width: 127.0,
                    height: 65.0
                }
            ),
            CardSize::Tall
        );
        assert_eq!(
            CardSize::fitting(
                6,
                Viewport {
                    width: 126.9,
                    height: 65.0
                }
            ),
            CardSize::Base
        );
        assert_eq!(
            CardSize::fitting(
                6,
                Viewport {
                    width: 127.0,
                    height: 64.9
                }
            ),
            CardSize::Base
        );
    }

    #[test]
    fn many_cards_stay_base() {
        assert_eq!(CardSize::fitting(60, full_hd()), CardSize::Base);
    }

    #[test]
    fn a_window_too_small_for_the_larger_sizes_stays_base() {
        // Fits one base card but not a 2 x 1 card.
        assert_eq!(
            CardSize::fitting(
                1,
                Viewport {
                    width: 30.0,
                    height: 50.0
                }
            ),
            CardSize::Base
        );
        assert_eq!(CardSize::fitting(1, Viewport::default()), CardSize::Base);
    }
}
