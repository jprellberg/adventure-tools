//! The grid views: the pinned entities and the search results, both as
//! entity cards.

use dioxus::prelude::*;

use crate::card::{CardSize, EntityCard, EntityRow};
use crate::data::load::use_busy;
use crate::layout::LoadingStatus;
use crate::pins::{PinId, Pins};
use crate::routes::EntityKind;
use crate::search::{self, Filters};
use crate::sources::SourceSelection;
use crate::state::LibrarySignal;
use crate::viewport::Viewport;

/// The pinned entities of the sources switched on, whatever the filters
/// say. They are reordered by dragging them.
#[component]
pub fn PinnedPage() -> Element {
    let library = use_context::<LibrarySignal>();
    let busy = use_busy();
    let sources = use_context::<Signal<SourceSelection>>();
    let pins = use_context::<Pins>();
    let viewport = use_context::<Signal<Viewport>>();
    let dragged = use_signal(|| None::<PinId>);
    let lib = library.read().clone();
    if pins.list.read().is_empty() {
        return rsx! {
            p { class: "mt-32 text-center text-gray-400",
                "Search above, then pin entities with the 📍 button to keep them here."
            }
        };
    }
    // Only entities the library actually has (a pin can outlive a data
    // update that renamed or dropped its entity).
    let known: Vec<_> = pins
        .list
        .read()
        .iter()
        .filter_map(|id| lib.pinned(*id))
        .filter(|(_, entity)| sources.read().shown(entity.source()))
        .map(|(kind, entity)| (kind, entity.source().to_string(), entity.name().to_string()))
        .collect();
    let count = pins.list.read().len();
    // Pins whose parts of the library are still loading.
    let loading = busy() && pins.list.read().iter().any(|id| lib.pinned(*id).is_none());
    rsx! {
        div { class: "w-full", {entities(&known, viewport(), Some(dragged))} }
        if loading {
            LoadingStatus {}
        }
        p { class: "mt-6 text-center text-xs text-gray-400",
            "{count} pinned · "
            button {
                class: "underline hover:text-gray-700",
                onclick: move |_| unpin_all(pins),
                "unpin all"
            }
        }
    }
}

/// Unpins every entity, once the user confirms it.
fn unpin_all(mut pins: Pins) {
    spawn(async move {
        let confirmed = document::eval("return confirm('Unpin every entity?')")
            .join::<bool>()
            .await
            .unwrap_or(false);
        if confirmed {
            pins.set(Vec::new());
        }
    });
}

/// The search results for `query`; with nothing typed, everything the
/// filters let through, alphabetically.
#[component]
pub fn ResultsPage(query: ReadSignal<String>) -> Element {
    let library = use_context::<LibrarySignal>();
    let busy = use_busy();
    let filters = use_context::<Signal<Filters>>();
    let sources = use_context::<Signal<SourceSelection>>();
    let viewport = use_context::<Signal<Viewport>>();
    // The hits are recomputed only when the query, the filters, the sources
    // or the library change, not on every render of this page.
    let hits = use_memo(move || {
        let lib = library.read().clone();
        search::search(&lib, &query.read(), &filters.read(), &sources.read())
            .into_iter()
            .map(|hit| (hit.kind, hit.entity.source().to_string(), hit.entity.name().to_string()))
            .collect::<Vec<_>>()
    });
    let hits = hits.read();
    // More results may come with the parts of the library still loading.
    if hits.is_empty() && busy() {
        return rsx! {
            LoadingStatus {}
        };
    }
    if hits.is_empty() {
        let q = query.read();
        return rsx! {
            p { class: "mt-32 text-center text-gray-400",
                if q.trim().is_empty() {
                    "Nothing matches the current filters."
                } else {
                    "No results for \"{q}\"."
                }
            }
        };
    }
    rsx! {
        div { class: "w-full", {entities(&hits, viewport(), None)} }
    }
}

/// How many search results are shown as cards at most; more are listed as
/// one-line rows, which take far less room to scan.
const MAX_RESULT_CARDS: usize = 12;

/// The given entities as a grid of cards, or as a list of one-line rows in
/// single-column windows (where cards would show hardly more than one at a
/// time) and for more than [`MAX_RESULT_CARDS`] search results. With
/// `dragged` (the pin being dragged), they are pins that can be dragged
/// into another order.
fn entities(
    items: &[(EntityKind, String, String)],
    viewport: Viewport,
    dragged: Option<Signal<Option<PinId>>>,
) -> Element {
    let as_rows = CardSize::single_column(viewport) || (dragged.is_none() && items.len() > MAX_RESULT_CARDS);
    if as_rows && dragged.is_none() {
        return rsx! {
            ResultRows { items: items.to_vec() }
        };
    }
    let size = (!as_rows).then(|| CardSize::fitting(items.len(), viewport));
    let class = match size {
        Some(_) => "flex flex-wrap justify-center gap-4",
        None => "mx-auto w-full max-w-xl",
    };
    rsx! {
        div { class,
            for (kind , source , name) in items.iter().cloned() {
                GridItem { key: "{kind}|{source}|{name}", kind, source, name, size, dragged }
            }
        }
    }
}

/// How many result rows are rendered at first, and added each time the end
/// of the list comes into view: a filtered list can hold tens of thousands
/// of entities, far too many to render at once.
const ROWS_PER_PAGE: usize = 100;

/// Search results as one-line rows, rendered a page at a time as the list
/// is scrolled.
#[component]
fn ResultRows(items: Vec<(EntityKind, String, String)>) -> Element {
    let mut shown = use_signal(|| ROWS_PER_PAGE);
    // A new list starts with its first page again.
    use_effect(use_reactive!(|items| {
        let _ = items;
        shown.set(ROWS_PER_PAGE);
    }));
    let more = items.len() > shown();
    rsx! {
        div { class: "mx-auto w-full max-w-xl",
            for (kind , source , name) in items.iter().take(shown()).cloned() {
                GridItem {
                    key: "{kind}|{source}|{name}",
                    kind,
                    source,
                    name,
                    size: None,
                    dragged: None,
                }
            }
            if more {
                // A new element per page: observed afresh, it reports at once
                // whether it is in view, even if it never left it.
                div {
                    key: "more-{shown}",
                    class: "h-8",
                    onvisible: move |evt: VisibleEvent| {
                        if evt.is_intersecting().unwrap_or(false) {
                            shown += ROWS_PER_PAGE;
                        }
                    },
                }
            }
        }
    }
}

/// One entity of a grid: its card at `size`, or its row without one.
#[component]
fn GridItem(
    kind: EntityKind,
    source: String,
    name: String,
    size: Option<CardSize>,
    dragged: Option<Signal<Option<PinId>>>,
) -> Element {
    let item = match size {
        Some(size) => rsx! {
            EntityCard { kind, source: source.clone(), name: name.clone(), size }
        },
        None => rsx! {
            EntityRow { kind, source: source.clone(), name: name.clone() }
        },
    };
    let mut pins = use_context::<Pins>();
    let Some(mut dragged) = dragged else {
        return item;
    };
    let id = PinId::new(kind, &source, &name);
    rsx! {
        div {
            class: if dragged() == Some(id) { "cursor-grab opacity-40" } else { "cursor-grab" },
            draggable: true,
            ondragstart: move |evt: DragEvent| {
                // Firefox only starts a drag that carries data.
                let _ = evt.data_transfer().set_data("text/plain", "");
                evt.data_transfer().set_effect_allowed("move");
                dragged.set(Some(id));
            },
            // The dragged pin takes the place of the one under it as it goes.
            ondragover: move |evt: DragEvent| {
                evt.prevent_default();
                if let Some(pin) = dragged() {
                    if pin != id {
                        pins.move_to(pin, id);
                    }
                }
            },
            ondrop: move |evt: DragEvent| evt.prevent_default(),
            ondragend: move |_| {
                dragged.set(None);
                pins.save();
            },
            {item}
        }
    }
}
