mod card;
#[cfg(test)]
mod corpus_tests;
mod data;
mod layout;
mod model;
mod pages;
mod pins;
mod render;
mod routes;
mod search;
mod sources;
mod statblock;
mod state;
mod tags;
mod viewport;

use std::rc::Rc;

use dioxus::prelude::*;
use futures::StreamExt;

use data::Library;
use routes::{EntityKind, Route};

fn main() {
    dioxus::launch(App);
}

/// Whether a newer data release is available for download - checked once in
/// the background after startup, surfaced as the update icon button in
/// the top right corner.
#[derive(Clone, Copy, PartialEq)]
pub struct UpdateAvailable(pub bool);

/// What a [`ReloadRequest`] loads the library again for.
#[derive(Clone, Copy, PartialEq)]
pub enum Reload {
    /// Downloads every update (the action behind the update icon button).
    Update,
    /// Downloads and loads the enabled homebrew sources, after the
    /// selection changed.
    Homebrew,
}

/// Sends a message to load the library again, showing the loading screen.
pub type ReloadRequest = Coroutine<Reload>;

/// The search bar's raw text, updated on every keystroke so the input
/// itself never lags behind typing.
#[derive(Clone, Copy, PartialEq)]
pub struct SearchInput(pub Signal<String>);

/// The entity the detail view showed last, which it shows again when the
/// view toggle returns to it.
#[derive(Clone, Copy, PartialEq)]
pub struct LastDetail(pub Signal<Option<EntityTarget>>);

/// Identifies one entity, wherever a signal needs to name "this one" rather
/// than hold its rendered content.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityTarget {
    pub kind: EntityKind,
    pub source: String,
    pub name: String,
}

/// The entity currently previewed in the floating hover popup, plus where to anchor it - see `layout::HoverPopupOverlay`. Kept as
/// a single app-level signal (rather than a popup nested under each link,
/// as a pure-CSS `:hover` reveal would be) so the preview can float above
/// every card instead of being clipped by its scroll container.
#[derive(Clone, Copy, PartialEq)]
pub struct HoverSignal(pub Signal<Option<(EntityTarget, f64, f64)>>);

/// Which ruleset's core rulebooks to show. `true` (the default) shows the
/// 2024 revisions and hides their 2014 originals; `false` is the inverse.
/// Every other source is
/// unaffected - see `data::excluded_by_ruleset`.
#[derive(Clone, Copy, PartialEq)]
pub struct Use2024Rules(pub bool);

#[component]
fn App() -> Element {
    let mut library = use_signal(|| None::<Rc<Library>>);
    let mut load_error = use_signal(|| None::<String>);
    let progress = use_signal(|| "Starting…".to_string());
    let mut loading = use_signal(|| true);
    let mut update_available = use_signal(|| UpdateAvailable(false));

    use_context_provider(|| library);
    let pins = pins::Pins::provide();
    use_context_provider(|| SearchInput(Signal::new(String::new())));
    use_context_provider(|| LastDetail(Signal::new(None)));
    use_context_provider(|| update_available);
    use_context_provider(|| HoverSignal(Signal::new(None)));
    let mut rules = use_context_provider(|| Signal::new(Use2024Rules(true)));
    let mut filters = use_context_provider(|| Signal::new(search::Filters::default()));
    let mut homebrew = use_context_provider(|| sources::EnabledHomebrew(Signal::new(Default::default()))).0;

    // Stores the source selection whenever it changes, once the stored one
    // is loaded.
    let mut selection_loaded = use_signal(|| false);
    use_effect(move || {
        let selection = sources::Selection {
            use_2024: rules().0,
            hidden: filters.read().hidden_sources().map(str::to_string).collect(),
            homebrew: homebrew(),
        };
        if selection_loaded() {
            spawn(async move { sources::save(&selection).await });
        }
    });

    let reload: ReloadRequest = use_coroutine(move |mut rx: UnboundedReceiver<Reload>| async move {
        while let Some(reason) = rx.next().await {
            loading.set(true);
            let result = match reason {
                Reload::Update => data::resync_and_reload(homebrew(), progress).await,
                Reload::Homebrew => data::load_library(homebrew(), progress).await,
            };
            match result {
                Ok(lib) => {
                    library.set(Some(Rc::new(lib)));
                    if reason == Reload::Update {
                        update_available.set(UpdateAvailable(false));
                    }
                }
                Err(e) => load_error.set(Some(e)),
            }
            loading.set(false);
        }
    });
    use_context_provider(|| reload);

    use_future(move || async move {
        pins.load().await;
        if let Some(selection) = sources::load().await {
            rules.set(Use2024Rules(selection.use_2024));
            filters.write().set_hidden_sources(selection.hidden);
            homebrew.set(selection.homebrew);
        }
        selection_loaded.set(true);
        match data::load_library(homebrew(), progress).await {
            Ok(lib) => {
                library.set(Some(Rc::new(lib)));
            }
            Err(e) => {
                load_error.set(Some(e));
                loading.set(false);
                return;
            }
        }
        loading.set(false);
        if let Ok(true) = data::update_available().await {
            update_available.set(UpdateAvailable(true));
        }
    });

    rsx! {
        document::Link { rel: "stylesheet", href: asset!("/assets/tailwind.css") }
        if let Some(err) = load_error() {
            div { class: "flex h-screen items-center justify-center p-8 text-center text-red-600",
                "Failed to load data: {err}"
            }
        } else if loading() {
            // Inline layout styles: the stylesheet is injected at runtime, so
            // without them the text flashes unstyled in the corner until it loads.
            div {
                class: "flex h-screen flex-col items-center justify-center gap-4 px-8 text-center",
                style: "display:flex;height:100vh;flex-direction:column;align-items:center;justify-content:center;gap:1rem;padding:0 2rem;text-align:center;color:#6b7280;font-family:sans-serif",
                div { class: "h-10 w-10 animate-spin rounded-full border-4 border-gray-200 border-t-gray-600" }
                p { class: "text-gray-500", "{progress}" }
            }
        } else {
            Router::<Route> {}
        }
    }
}
