use dioxus::prelude::*;

use crate::pins::{PinList, Pins};
use crate::render::{render_entity_preview, RenderCtx};
use crate::routes::{EntityKind, Route, View};
use crate::search::{Facet, Filters, Scale};
use crate::state::LibrarySignal;
use crate::{HoverSignal, SearchInput, UpdateAvailable};

/// How long to wait after the last keystroke before re-running the search:
/// long enough that fast typing doesn't re-filter the whole corpus on every
/// character, short enough to still feel immediate.
const SEARCH_DEBOUNCE_MS: u32 = 150;

/// Keeps the app state and the address in step whenever the route changes:
/// the pinned view's address spells out the current pins (rewritten in place
/// whenever they change), a search address puts its query into the search
/// bar and its filters into the filter menu, and the search address follows
/// the filters set in the menu (rewritten in place).
fn follow_route() {
    let route = use_route::<Route>();
    let nav = use_navigator();
    let pins = PinList(use_context::<Pins>().list.read().clone());
    let mut search_input = use_context::<SearchInput>().0;
    let mut filters = use_context::<Signal<Filters>>();
    // The filters of the search address last seen, to tell whether the
    // address or the menu changed them.
    let mut address_filters = use_hook(|| CopyValue::new(None::<Filters>));
    use_effect(use_reactive!(|route| {
        let Route::Search { query, filters: shown } = &route else {
            return;
        };
        let set = filters();
        if address_filters.peek().as_ref() != Some(&shown.0) {
            address_filters.set(Some(shown.0.clone()));
            if set != shown.0 {
                filters.set(shown.0.clone());
            }
        } else if set != shown.0 {
            address_filters.set(Some(set.clone()));
            nav.replace(Route::search(&query.0, &set));
        }
    }));
    use_effect(use_reactive!(|route, pins| {
        if route.view() == Some(View::Pins) {
            let address = Route::Pins { pins };
            if route != address {
                nav.replace(address);
            }
        }
    }));
    use_effect(use_reactive!(|route| {
        if let Route::Search { query, .. } = &route {
            if *search_input.peek() != query.0 {
                search_input.set(query.0.clone());
            }
        }
    }));
}

/// The page: the header, and below it the route's view - or, until there
/// is a library to show it from, what loading the library is doing (the
/// header works meanwhile, and what is typed into it is searched for once
/// the library is there).
#[component]
pub fn RootLayout() -> Element {
    crate::viewport::provide_viewport();
    follow_route();
    let library = use_context::<LibrarySignal>();
    let progress = use_context::<crate::LoadProgress>().0;

    rsx! {
        PageTitle {}
        div { class: "min-h-screen bg-white",
            SearchHeader {}
            main { class: "px-4 pb-4 pt-20",
                if library.read().is_some() {
                    Outlet::<Route> {}
                } else {
                    LoadingNotice { text: progress() }
                }
            }
            HoverPopupOverlay {}
        }
    }
}

/// A centered spinner with what is being loaded, in place of a page's
/// content.
#[component]
pub fn LoadingNotice(text: String) -> Element {
    rsx! {
        div { class: "mt-32 flex flex-col items-center gap-3 text-center text-sm text-gray-500",
            div { class: "h-6 w-6 animate-spin rounded-full border-2 border-gray-200 border-t-gray-600" }
            "{text}"
        }
    }
}

/// The browser tab's title, naming what the page shows: the entity or book
/// of the detail view, the query and the filters set for the search
/// results, the pins or the sources; each followed by the app's name.
#[component]
fn PageTitle() -> Element {
    let route = use_route::<Route>();
    let library = use_context::<LibrarySignal>();
    let filters = use_context::<Signal<Filters>>();
    let pins = use_context::<Pins>();
    let lib = library.read().clone();
    let page = match &route {
        Route::Home {} | Route::Pins { .. } => match pins.list.read().len() {
            0 => "Pins".to_string(),
            n => format!("Pins ({n})"),
        },
        Route::Search { query, .. } => {
            let mut parts: Vec<String> = Vec::new();
            if !query.0.trim().is_empty() {
                parts.push(format!("“{}”", query.0.trim()));
            }
            if let Some(lib) = &lib {
                parts.extend(filters.read().summary(&lib.search_index));
            }
            if parts.is_empty() {
                "Search".to_string()
            } else {
                format!("Search: {}", parts.join(" · "))
            }
        }
        Route::EntityDetail { detail } => match &detail.0 {
            Some(target) => format!("{} ({})", target.name, target.source),
            None => "Entity".to_string(),
        },
        Route::Book { source, .. } => lib
            .as_ref()
            .and_then(|lib| lib.book(source))
            .map_or_else(|| source.clone(), |book| book.name.clone()),
        Route::Sources {} => "Sources".to_string(),
        Route::NotFound { .. } => "Not found".to_string(),
    };
    rsx! {
        document::Title { "{page} – adventure-tools" }
    }
}

/// The app's single search bar, fixed at the top of every
/// route so it stays reachable - and stays focused - no matter where the
/// user navigates. Clicking or typing into it while another view is showing
/// opens the search results so the results it produces are visible
/// immediately; ESC or the clear button returns to the view they were
/// opened from. The button to its left opens the pinned view, the one at
/// its right end the sources (tinted blue while a data update is
/// available, which the sources view offers).
#[component]
fn SearchHeader() -> Element {
    let mut search_input = use_context::<SearchInput>().0;
    let update_available = use_context::<Signal<UpdateAvailable>>();
    let mut pins = use_context::<Pins>();
    let mut filters_open = use_signal(|| false);
    let nav = use_navigator();
    let router = router();
    let view = use_route::<Route>().view();
    // The filter menu belongs to the search results and closes with them.
    use_effect(use_reactive!(|view| {
        if view != Some(View::Results) && *filters_open.peek() {
            filters_open.set(false);
        }
    }));
    // The page behind the open filter menu doesn't scroll; its scrollbar's
    // space stays reserved so that the page doesn't shift sideways.
    use_effect(move || {
        let script = if filters_open() {
            "const h = document.documentElement; \
             if (h.scrollHeight > h.clientHeight) h.style.scrollbarGutter = 'stable'; \
             h.style.overflow = 'hidden';"
        } else {
            "const h = document.documentElement; h.style.overflow = ''; h.style.scrollbarGutter = '';"
        };
        document::eval(script);
    });
    // The page the search results were opened from (by the search bar or a
    // filter link), which ESC returns to: the last page shown that isn't
    // the search results.
    let mut came_from = use_signal(|| Route::Home {});
    let route = use_route::<Route>();
    use_effect(use_reactive!(|route| {
        if route.view() != Some(View::Results) {
            came_from.set(route);
        }
    }));
    let mut filters = use_context::<Signal<Filters>>();
    let open_search = move || {
        if router.current::<Route>().view() != Some(View::Results) {
            nav.push(Route::search(&search_input.peek(), &filters.peek()));
        }
    };
    let view_button = |pressed: bool| {
        if pressed {
            "bg-gray-100"
        } else {
            "bg-white grayscale hover:grayscale-0"
        }
    };
    let sources_state = if view == Some(View::Sources) {
        "bg-gray-100"
    } else if update_available().0 {
        "border-blue-300 bg-blue-100 hover:border-blue-400"
    } else {
        view_button(false)
    };
    let sources_title = if update_available().0 {
        "Sources - a data update is available"
    } else {
        "Sources"
    };
    // Bumped on every keystroke so a pending debounce task can tell it's
    // been superseded and skip committing its now-stale value.
    let mut debounce_generation = use_signal(|| 0u32);

    // Instead of holding focus (which makes text unselectable), the search
    // input takes it back when the user types anywhere outside another text
    // field - or, inside a filter list, that list's search field does, and
    // on a page with a search field of its own (`data-page-search`), that
    // field. Escape anywhere but in that field goes to the search input.
    use_hook(|| {
        document::eval(
            r#"
            if (!window.__searchTypeAhead) {
                window.__searchTypeAhead = true;
                // A list re-renders when a checkbox in it is clicked, which
                // drops the focus, so the list last clicked in is remembered.
                let lastList = null;
                document.addEventListener("pointerdown", (e) => {
                    lastList = e.target.closest ? e.target.closest("[data-filter-list]") : null;
                });
                document.addEventListener("keydown", (e) => {
                    const search = document.getElementById("search-input");
                    const t = e.target;
                    if (!search || e.ctrlKey || e.metaKey || e.altKey) return;
                    if (e.key === "Escape") {
                        if (t !== search && !(t.closest && t.closest("[data-page-search]"))) {
                            search.focus();
                            search.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
                        }
                        return;
                    }
                    const list = (t.closest && t.closest("[data-filter-list]")) || (lastList && lastList.isConnected && lastList);
                    const input = (list && list.querySelector(".filter-search"))
                        || document.querySelector("[data-page-search]")
                        || search;
                    if (t === input) return;
                    const field = "input:not([type=checkbox]):not([type=range]), textarea, select, [contenteditable]";
                    if (t.closest && t.closest(field)) return;
                    if (e.key.length === 1 && e.key !== " ") input.focus();
                });
            }
            "#,
        );
    });

    // Empties the search (Escape, or the clear button - there's no Escape
    // key on a phone) and leaves the results for the page they were opened
    // from.
    let mut clear = move || {
        search_input.set(String::new());
        debounce_generation.set(debounce_generation() + 1);
        if view == Some(View::Results) {
            nav.push(came_from());
        }
    };

    // While something is filtered out, the filter button is tinted amber,
    // open or not, and joined by a button resetting every filter.
    let filtered = !filters.read().is_default();
    let dots_state = match (filters_open(), filtered) {
        (true, true) => "bg-amber-200 text-amber-900",
        (true, false) => "bg-gray-100 text-gray-900",
        (false, true) => "text-amber-800 hover:bg-amber-200",
        (false, false) => "text-gray-400 hover:text-gray-600",
    };
    // The empty search field names the filters set, which its search applies.
    let library = use_context::<LibrarySignal>();
    let placeholder = library
        .read()
        .as_ref()
        .map(|lib| filters.read().summary(&lib.search_index))
        .filter(|parts| !parts.is_empty())
        .map_or_else(
            || "Search the reference database…".to_string(),
            |parts| format!("Search {}…", parts.join(" · ")),
        );
    let in_results = view == Some(View::Results);
    // The search field leaves room for the buttons inside it at its end.
    let inner_buttons =
        usize::from(!search_input.read().is_empty()) + usize::from(in_results) + usize::from(in_results && filtered);
    let input_padding = ["pr-4", "pr-10", "pr-[4.5rem]", "pr-[6.25rem]"][inner_buttons];

    // While the filter menu is open the header only frames the menu, so the
    // page stays visible (dimmed by the backdrop) on either side of it.
    let header_state = if filters_open() {
        "pointer-events-none"
    } else {
        "bg-white/95 backdrop-blur"
    };
    let card_state = if filters_open() {
        // The filter area reaches down to the bottom of the viewport.
        "flex max-h-[calc(100dvh-1.25rem)] flex-col border-gray-300 bg-white"
    } else {
        "border-transparent"
    };

    rsx! {
        if filters_open() {
            div {
                class: "fixed inset-0 z-30 bg-black/10",
                onclick: move |_| filters_open.set(false),
            }
        }
        header { class: "fixed inset-x-0 top-0 z-40 flex items-start justify-center gap-1 px-4 py-2.5 {header_state}",
            div { class: "pointer-events-auto min-w-0 max-w-xl flex-1 rounded-2xl border py-1.5 {card_state}",
                div { class: "flex items-center gap-2",
                    // The pins button, with the button unpinning everything
                    // joined to its right in the pinned view, the two icons
                    // drawn towards the divider between them. Hidden, like
                    // the sources button, while the filter menu is open.
                    div {
                        class: "flex h-9 shrink-0 overflow-hidden rounded-full border border-gray-300 hover:border-gray-400",
                        class: if filters_open() { "hidden" },
                        button {
                            class: "flex items-center text-sm leading-none {view_button(view == Some(View::Pins))}",
                            class: if view == Some(View::Pins) { "w-10 justify-end pr-2.5" } else { "w-[2.125rem] justify-center" },
                            title: "Pinned entities",
                            aria_label: "Pinned entities",
                            aria_pressed: view == Some(View::Pins),
                            onclick: move |_| {
                                nav.push(Route::Pins {
                                    pins: PinList(pins.list.peek().clone()),
                                });
                            },
                            "📌"
                        }
                        if view == Some(View::Pins) {
                            button {
                                class: "flex w-10 items-center justify-start border-l border-gray-300 bg-white pl-2.5 leading-none text-gray-500 hover:text-gray-800 disabled:text-gray-300",
                                title: "Unpin everything",
                                aria_label: "Unpin everything",
                                disabled: pins.list.read().is_empty(),
                                onclick: move |_| async move {
                                    let confirmed = document::eval("return confirm('Unpin every entity?')")
                                        .join::<bool>()
                                        .await
                                        .unwrap_or(false);
                                    if confirmed {
                                        pins.set(Vec::new());
                                    }
                                },
                                svg {
                                    class: "h-4 w-4",
                                    view_box: "0 0 24 24",
                                    fill: "none",
                                    stroke: "currentColor",
                                    stroke_width: "1.75",
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    path { d: "M4 7h16M10 11v6M14 11v6M5 7l1 12a2 2 0 0 0 2 2h8a2 2 0 0 0 2-2l1-12M9 7V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v3" }
                                }
                            }
                        }
                    }
                    div { class: "relative min-w-0 flex-1",
                        input {
                            class: "w-full rounded-full border border-gray-300 py-2 pl-4 {input_padding} text-sm outline-none focus:border-gray-400 [&::-webkit-search-cancel-button]:appearance-none",
                            r#type: "search",
                            placeholder: "{placeholder}",
                            value: "{search_input}",
                            id: "search-input",
                            autofocus: true,
                            onclick: move |_| open_search(),
                            oninput: move |evt| {
                                let value = evt.value();
                                search_input.set(value.clone());
                                if view != Some(View::Results) {
                                    open_search();
                                    return;
                                }
                                let generation = debounce_generation() + 1;
                                debounce_generation.set(generation);
                                // The results follow the query in the address.
                                spawn(async move {
                                    gloo_timers::future::TimeoutFuture::new(SEARCH_DEBOUNCE_MS).await;
                                    let showing_results = router.current::<Route>().view()
                                        == Some(View::Results);
                                    if debounce_generation() == generation && showing_results {
                                        nav.replace(Route::search(&value, &filters.peek()));
                                    }
                                });
                            },
                            onkeydown: move |evt| {
                                // Escape pressed elsewhere is forwarded here by the
                                // type-ahead listener above.
                                if evt.key() == Key::Escape {
                                    if filters_open() {
                                        filters_open.set(false);
                                        return;
                                    }
                                    clear();
                                }
                            },
                        }
                        // The clear button and, in the search results, the
                        // filter button (with the reset button joined to its
                        // left while something is filtered out) sit inside
                        // the search field's end.
                        div { class: "absolute inset-y-0 right-1 flex items-center gap-0.5",
                            if !search_input.read().is_empty() {
                                button {
                                    class: "h-8 w-8 rounded-full text-lg leading-none text-gray-400 hover:text-gray-600",
                                    title: "Clear search",
                                    aria_label: "Clear search",
                                    onclick: move |_| {
                                        clear();
                                        // The click took the focus; typing goes on in the search bar.
                                        document::eval("document.getElementById('search-input')?.focus();");
                                    },
                                    "✕"
                                }
                            }
                            if in_results {
                                div {
                                    class: "flex h-7 overflow-hidden rounded-full",
                                    class: if filtered { "bg-amber-100" },
                                    if filtered {
                                        button {
                                            class: "flex w-7 items-center justify-center text-amber-800 hover:bg-amber-200",
                                            title: "Reset all filters",
                                            aria_label: "Reset all filters",
                                            onclick: move |_| filters.set(Filters::default()),
                                            // A funnel with a cross: clear the filters.
                                            svg {
                                                class: "h-3.5 w-3.5",
                                                view_box: "0 0 24 24",
                                                fill: "none",
                                                stroke: "currentColor",
                                                stroke_width: "2",
                                                stroke_linecap: "round",
                                                stroke_linejoin: "round",
                                                path { d: "M13 3H2l8 9.5V19l4 2v-8.5l1-1.2M22 3l-5 5M17 3l5 5" }
                                            }
                                        }
                                    }
                                    button {
                                        class: "flex w-7 items-center justify-center rounded-full {dots_state}",
                                        title: "Filters",
                                        aria_label: "Filters",
                                        aria_expanded: filters_open(),
                                        onclick: move |_| filters_open.set(!filters_open()),
                                        svg {
                                            class: "h-4 w-4",
                                            view_box: "0 0 24 24",
                                            fill: "currentColor",
                                            circle { cx: "12", cy: "5", r: "1.75" }
                                            circle { cx: "12", cy: "12", r: "1.75" }
                                            circle { cx: "12", cy: "19", r: "1.75" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    button {
                        class: "h-9 w-9 shrink-0 rounded-full border border-gray-300 text-sm leading-none hover:border-gray-400 {sources_state}",
                        class: if filters_open() { "hidden" },
                        title: sources_title,
                        aria_label: sources_title,
                        aria_pressed: view == Some(View::Sources),
                        onclick: move |_| {
                            nav.push(Route::Sources {});
                        },
                        "📚"
                    }
                }
                if filters_open() {
                    FilterPanel {}
                }
            }
        }
    }
}

/// The filter options below the search bar: a checkbox list of the kinds
/// shown, and the kind-specific filters, each of which restricts the
/// results to its own kind.
#[component]
fn FilterPanel() -> Element {
    let library = use_context::<LibrarySignal>();
    let mut filters = use_context::<Signal<Filters>>();
    let Some(lib) = library.read().clone() else {
        return rsx! {};
    };
    let current = filters.read().clone();

    let kinds: Vec<SelectOption> = EntityKind::all()
        .map(|kind| SelectOption {
            label: kind.label().to_string(),
            title: None,
            classes: Some(kind.badge_classes()),
            checked: current.kind_shown(kind),
        })
        .collect();
    let range_slider = |scale: Scale| {
        rsx! {
            RangeSlider {
                scale,
                steps: lib.search_index.scale_steps(scale).to_vec(),
            }
        }
    };
    let facet_select = |facet: Facet| {
        let options: Vec<SelectOption> = lib
            .search_index
            .facet_options(facet)
            .iter()
            .map(|value| SelectOption {
                label: value.to_string(),
                title: None,
                classes: None,
                checked: current.facet_selected(facet, value),
            })
            .collect();
        let values = lib.search_index.facet_options(facet).to_vec();
        rsx! {
            FilterRow { label: facet.label(),
                MultiSelect {
                    options,
                    columns: match facet {
                        Facet::Habitat | Facet::Rarity => "columns-2",
                        Facet::SpellClass => "columns-3",
                    },
                    on_toggle: move |i: usize| {
                        filters.write().toggle_facet(facet, &values[i]);
                    },
                    ListAction {
                        label: "clear",
                        active: current.facet_set(facet),
                        disabled: !current.facet_set(facet),
                        onclick: move |_| {
                            filters.write().clear_facet(facet);
                        },
                    }
                }
            }
        }
    };

    rsx! {
        div { class: "mt-1.5 min-h-0 flex-1 space-y-3 overflow-y-auto overscroll-contain border-t border-gray-200 px-1 pb-1 pt-2.5",
            if let Some(warning) = filter_warning(&current) {
                p { class: "rounded-lg border border-amber-300 bg-amber-50 px-2.5 py-1.5 text-xs text-amber-800",
                    "⚠ {warning}"
                }
            }
            div { class: "space-y-3",
                FilterGroup { label: "Show",
                    FilterRow { label: "Kinds",
                        MultiSelect {
                            options: kinds,
                            columns: "grid grid-cols-2 max-h-40 overflow-y-auto",
                            on_toggle: move |i: usize| {
                                if let Some(kind) = EntityKind::all().nth(i) {
                                    filters.write().toggle_kind(kind);
                                }
                            },
                            for (shown, label) in [(true, "all"), (false, "none")] {
                                ListAction {
                                    key: "{label}",
                                    label,
                                    onclick: move |_| {
                                        filters.write().set_all_kinds(shown);
                                    },
                                }
                            }
                            ListAction {
                                label: "default",
                                title: "Show every kind but recipes, crochet patterns, decks and cards",
                                pressed: current.kinds_default(),
                                onclick: move |_| {
                                    filters.write().set_default_kinds();
                                },
                            }
                        }
                    }
                }
                div { class: "space-y-3",
                    FilterGroup { label: EntityKind::Spells.label(),
                        {range_slider(Scale::SpellLevel)}
                        {facet_select(Facet::SpellClass)}
                    }
                    FilterGroup { label: EntityKind::Items.label(), {facet_select(Facet::Rarity)} }
                    FilterGroup { label: EntityKind::Bestiary.label(),
                        {range_slider(Scale::Cr)}
                        {facet_select(Facet::Habitat)}
                    }
                }
            }
        }
    }
}

/// Why the filters let nothing through, when it is the kind-specific
/// filters' doing: they are set for more than one kind, or for a kind that
/// is switched off.
fn filter_warning(filters: &Filters) -> Option<String> {
    let kinds = filters.facet_kinds();
    let labels: Vec<&str> = kinds.iter().map(|k| k.label()).collect();
    match kinds.as_slice() {
        [] => None,
        [kind] if !filters.kind_shown(*kind) => Some(format!(
            "{} filters are set, but {} is switched off under Kinds, so nothing matches.",
            labels[0], labels[0]
        )),
        [_] => None,
        _ => Some(format!(
            "Filters are set for {}. Each limits the results to its own kind, so nothing matches.",
            labels.join(" and ")
        )),
    }
}

/// A headed group of filter rows.
#[component]
fn FilterGroup(label: &'static str, children: Element) -> Element {
    rsx! {
        section { class: "space-y-1.5",
            div { class: "text-[10px] font-medium uppercase tracking-wide text-gray-400",
                "{label}"
            }
            {children}
        }
    }
}

/// One filter control with its label to the left.
#[component]
fn FilterRow(label: &'static str, children: Element) -> Element {
    rsx! {
        div { class: "flex items-start gap-2",
            span { class: "w-14 shrink-0 pt-1 text-xs text-gray-500", "{label}" }
            div { class: "min-w-0 flex-1", {children} }
        }
    }
}

/// A small text button acting on a whole filter ("all", "none", "clear", a
/// ruleset); `pressed` marks the one in effect, and `active` tints a
/// "clear" amber, like the filter button, while there is something to clear.
#[component]
pub fn ListAction(
    label: &'static str,
    title: Option<String>,
    pressed: Option<bool>,
    active: Option<bool>,
    disabled: Option<bool>,
    onclick: EventHandler<()>,
) -> Element {
    let state = match (pressed, active) {
        (Some(true), _) => "font-semibold text-gray-900",
        // The padding is offset by the margin so the label stays in place.
        (_, Some(true)) => "-mx-1 rounded bg-amber-100 px-1 text-amber-800 hover:bg-amber-200",
        _ => "text-gray-400 hover:text-gray-700 disabled:text-gray-200 disabled:hover:text-gray-200",
    };
    rsx! {
        button {
            class: "text-[10px] uppercase tracking-wide {state}",
            title,
            aria_pressed: pressed,
            disabled: disabled.unwrap_or(false),
            onclick: move |_| onclick.call(()),
            "{label}"
        }
    }
}

/// One checkbox of a [`MultiSelect`].
#[derive(Clone, PartialEq)]
pub struct SelectOption {
    pub label: String,
    pub title: Option<String>,
    /// Shows the label as a tag with these classes rather than as plain text.
    pub classes: Option<&'static str>,
    pub checked: bool,
}

/// The height of a [`MultiSelect`] option in pixels (Tailwind `h-6`): fixed,
/// so that a scrolling list can render only the options in view.
const ROW_HEIGHT: f64 = 24.0;
/// How many options a scrolling [`MultiSelect`] renders beyond those in
/// view, above and below, so that scrolling doesn't show blank rows.
const ROW_OVERSCAN: usize = 15;

/// A scrolling list of checkboxes, filtered by what is typed into its
/// search field, which typing anywhere in the list goes to; Enter toggles
/// the first match. `on_toggle` gets the index of the option clicked;
/// `columns` are Tailwind classes to lay the options out in several
/// columns, all of them rendered (`columns-*` to show them in full, or a
/// scrolling grid); a list that scrolls is `max-h-40` high, or with `fill`
/// takes the height left in its flex column; `children` are
/// [`ListAction`]s beside the search field. With `page_search`, the search
/// field is the page's own: it has the focus, typing anywhere on the page
/// goes to it, and ESC clears it.
#[component]
pub fn MultiSelect(
    options: Vec<SelectOption>,
    columns: Option<&'static str>,
    fill: Option<bool>,
    page_search: Option<bool>,
    on_toggle: EventHandler<usize>,
    children: Element,
) -> Element {
    let page_search = page_search.unwrap_or(false);
    let fill = fill.unwrap_or(false);
    // Options laid out in columns are few enough to render in full.
    let layout = match (columns, fill) {
        (Some(c), _) => format!("{c} gap-0"),
        (None, true) => "min-h-0 flex-1 overflow-y-auto".to_string(),
        (None, false) => "max-h-40 overflow-y-auto".to_string(),
    };
    let mut query = use_signal(String::new);
    // A scrolling list renders only the options in view, between spacers
    // as high as the options above and below them, so that the scrollbar
    // matches the whole list. The scroll offset and the height of the view,
    // in pixels.
    let mut viewport = use_signal(|| (0.0f64, 800.0f64));
    let needle = query().to_lowercase();
    let visible: Vec<(usize, SelectOption)> = options
        .iter()
        .cloned()
        .enumerate()
        .filter(|(_, o)| {
            o.label.to_lowercase().contains(&needle)
                || o.title.as_ref().is_some_and(|t| t.to_lowercase().contains(&needle))
        })
        .collect();
    let first_visible = visible.first().map(|(i, _)| *i);
    let (shown, above, below) = if columns.is_some() {
        (0..visible.len(), 0, 0)
    } else {
        let (top, height) = viewport();
        // A list shortened (by its search field) is scrolled back as far as
        // it now reaches, without a scroll event.
        let top = top.min((visible.len() as f64 * ROW_HEIGHT - height).max(0.0));
        let start = ((top / ROW_HEIGHT) as usize)
            .saturating_sub(ROW_OVERSCAN)
            .min(visible.len());
        let end = (start + (height / ROW_HEIGHT) as usize + 2 * ROW_OVERSCAN).min(visible.len());
        (start..end, start, visible.len() - end)
    };

    rsx! {
        div {
            class: "rounded-lg border border-gray-200 bg-white",
            class: if fill { "flex min-h-0 flex-1 flex-col" },
            "data-filter-list": true,
            div { class: "flex items-center gap-2 border-b border-gray-200 px-2 py-1",
                input {
                    class: "filter-search min-w-0 flex-1 bg-transparent py-0.5 text-xs outline-none",
                    r#type: "text",
                    placeholder: "Type to filter…",
                    value: "{query}",
                    "data-page-search": page_search.then_some("true"),
                    onmounted: move |e| async move {
                        if page_search {
                            let _ = e.set_focus(true).await;
                        }
                    },
                    oninput: move |e| {
                        query.set(e.value());
                        // A new filter starts at the top of the list.
                        viewport.write().0 = 0.0;
                        document::eval(
                            "document.activeElement?.closest('[data-filter-list]')?.querySelector('.overflow-y-auto')?.scrollTo(0, 0);",
                        );
                    },
                    onkeydown: move |e| {
                        match e.key() {
                            Key::Enter => {
                                if let Some(i) = first_visible {
                                    on_toggle.call(i);
                                }
                            }
                            Key::Escape if page_search => {
                                query.set(String::new());
                                viewport.write().0 = 0.0;
                                document::eval(
                                    "document.querySelector('[data-page-search]')?.closest('[data-filter-list]')?.querySelector('.overflow-y-auto')?.scrollTo(0, 0);",
                                );
                            }
                            _ => {}
                        }
                    },
                }
                div { class: "flex shrink-0 gap-2", {children} }
            }
            div {
                class: "py-1 {layout}",
                onscroll: move |e| {
                    let data = e.data();
                    viewport.set((data.scroll_top(), data.client_height() as f64));
                },
                if above > 0 {
                    div { style: "height: {above as f64 * ROW_HEIGHT}px" }
                }
                for (i, option) in visible[shown].iter().cloned() {
                    label {
                        key: "{i}",
                        class: "flex h-6 break-inside-avoid cursor-pointer items-center gap-2 overflow-hidden whitespace-nowrap px-2 text-xs hover:bg-gray-50",
                        title: option.title.clone().unwrap_or_else(|| option.label.clone()),
                        input {
                            r#type: "checkbox",
                            class: "accent-gray-700",
                            checked: option.checked,
                            onchange: move |_| on_toggle.call(i),
                        }
                        if let Some(classes) = option.classes {
                            span { class: "shrink-0 rounded px-1.75 py-0.5 text-[10px] font-medium uppercase tracking-wide {classes}",
                                "{option.label}"
                            }
                        } else {
                            span { "{option.label}" }
                        }
                        if let (Some(title), Some(_)) = (&option.title, option.classes) {
                            span { class: "truncate text-gray-400", "{title}" }
                        }
                    }
                }
                if below > 0 {
                    div { style: "height: {below as f64 * ROW_HEIGHT}px" }
                }
                if first_visible.is_none() {
                    p { class: "px-2 py-0.5 text-xs text-gray-400", "No matches" }
                }
            }
        }
    }
}

/// A range slider over every value on `scale` in the library, with a
/// draggable thumb for the lowest and one for the highest shown. A thumb at
/// its end of the scale leaves that end of the range open.
#[component]
fn RangeSlider(scale: Scale, steps: Vec<(Box<str>, f64)>) -> Element {
    let mut filters = use_context::<Signal<Filters>>();
    let Some(last) = steps.len().checked_sub(1).filter(|last| *last > 0) else {
        return rsx! {};
    };
    let position = |max: bool, open: usize| {
        filters
            .read()
            .range_bound(scale, max)
            .and_then(|bound| steps.iter().position(|(_, value)| *value == bound))
            .unwrap_or(open)
    };
    let min = position(false, 0);
    let max = position(true, last);
    let is_open = min == 0 && max == last;
    let summary = match (min, max) {
        _ if is_open => "Any".to_string(),
        (a, b) if a == b => steps[a].0.to_string(),
        (a, b) => format!("{} – {}", steps[a].0, steps[b].0),
    };
    let percent = |i: usize| i as f64 * 100.0 / last as f64;
    let (left, right) = (percent(min), 100.0 - percent(max));
    // The thumb last moved toward the top end lies on top, so that two thumbs
    // pushed together at either end can still be pulled apart.
    let min_on_top = min > last / 2;
    let id = move |max: bool| format!("{}-{}", scale.label().to_lowercase(), if max { "max" } else { "min" });
    let mut set = {
        let steps = steps.clone();
        move |is_max: bool, value: String| {
            let Ok(i) = value.parse::<usize>() else {
                return;
            };
            let (i, open_end) = if is_max { (i.max(min), last) } else { (i.min(max), 0) };
            let bound = (i != open_end).then_some(steps[i].1);
            filters.write().set_range_bound(scale, is_max, bound);
            // The input may have been dragged past the other thumb; put it back.
            document::eval(&format!("document.getElementById('{}').value = {i}", id(is_max)));
        }
    };
    let label = scale.label().to_lowercase();
    let thumb = "pointer-events-none absolute inset-0 h-4 w-full cursor-grab appearance-none bg-transparent [&::-webkit-slider-thumb]:pointer-events-auto [&::-webkit-slider-thumb]:h-3.5 [&::-webkit-slider-thumb]:w-3.5 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:border [&::-webkit-slider-thumb]:border-gray-500 [&::-webkit-slider-thumb]:bg-white [&::-moz-range-thumb]:pointer-events-auto [&::-moz-range-thumb]:h-3.5 [&::-moz-range-thumb]:w-3.5 [&::-moz-range-thumb]:rounded-full [&::-moz-range-thumb]:border [&::-moz-range-thumb]:border-gray-500 [&::-moz-range-thumb]:bg-white";

    rsx! {
        FilterRow { label: scale.label(),
            div { class: "flex items-center gap-2 pl-1 pr-[calc(0.5rem+1px)] pt-1",
                div { class: "relative h-4 flex-1",
                    div { class: "absolute inset-x-0 top-1.5 h-1 rounded-full bg-gray-200" }
                    div {
                        class: "absolute top-1.5 h-1 rounded-full bg-gray-500",
                        style: "left: {left}%; right: {right}%",
                    }
                    input {
                        id: id(false),
                        class: "{thumb}",
                        style: if min_on_top { "z-index: 2" } else { "z-index: 1" },
                        r#type: "range",
                        min: "0",
                        max: "{last}",
                        value: "{min}",
                        aria_label: "Lowest {label}",
                        oninput: {
                            let mut set = set.clone();
                            move |e: FormEvent| set(false, e.value())
                        },
                    }
                    input {
                        id: id(true),
                        class: "{thumb}",
                        style: "z-index: 1",
                        r#type: "range",
                        min: "0",
                        max: "{last}",
                        value: "{max}",
                        aria_label: "Highest {label}",
                        oninput: move |e: FormEvent| set(true, e.value()),
                    }
                }
                span { class: "w-20 shrink-0 text-xs text-gray-700 tabular-nums", "{summary}" }
                ListAction {
                    label: "clear",
                    active: !is_open,
                    disabled: is_open,
                    onclick: move |_| {
                        filters.write().clear_range(scale);
                    },
                }
            }
        }
    }
}

/// The floating entity preview a hyperlink shows on hover.
/// Rendered once here at the layout root - rather than nested inside each
/// card, as a pure-CSS `:hover` reveal would need to be - so it floats
/// above every card's own scroll/clip boundary instead of being clipped by
/// it.
#[component]
fn HoverPopupOverlay() -> Element {
    let hover = use_context::<HoverSignal>().0;
    let library = use_context::<LibrarySignal>();
    let Some((target, x, y)) = hover.read().clone() else {
        return rsx! {};
    };
    let Some(lib) = library.read().clone() else {
        return rsx! {};
    };
    let ctx = RenderCtx::new(&lib, HoverSignal(hover));

    rsx! {
        div {
            class: "fixed z-[300] w-80 max-h-[70vh] overflow-y-auto rounded border border-gray-300 bg-white p-2 text-xs shadow-lg",
            style: "pointer-events: none; left: min({x}px, calc(100vw - 336px)); top: min({y + 16.0}px, calc(100vh - 300px));",
            {render_entity_preview(target.kind, &target.name, &target.source, ctx)}
        }
    }
}
