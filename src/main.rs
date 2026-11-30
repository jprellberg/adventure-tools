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
    /// selection changed, in the background.
    Homebrew,
}

/// Sends a message to load the library again: an update behind the loading
/// screen, the homebrew in the background (see [`HomebrewLoad`]).
pub type ReloadRequest = Coroutine<Reload>;

/// The library being loaded again in the background for the homebrew
/// sources switched on or off, while the current one stays in use.
#[derive(Clone, Copy, PartialEq)]
pub struct HomebrewLoad {
    pub busy: Signal<bool>,
    /// What is being done, or why it failed; empty once it is done.
    pub progress: Signal<String>,
}

/// The search bar's raw text, updated on every keystroke so the input
/// itself never lags behind typing.
#[derive(Clone, Copy, PartialEq)]
pub struct SearchInput(pub Signal<String>);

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

/// What the first load of the library is doing, shown in place of the
/// page's content until there is a library to show.
#[derive(Clone, Copy, PartialEq)]
pub struct LoadProgress(pub Signal<String>);

/// The kind of entity the address the app was opened at shows, if any (a
/// direct link to an entity or a book), whose parts of the library are
/// loaded first.
fn linked_kind() -> Option<EntityKind> {
    let path = js_sys::eval("location.pathname").ok()?.as_string()?;
    if path.contains("/books/") {
        return Some(EntityKind::Books);
    }
    let (_, rest) = path.split_once("/entities/")?;
    rest.split('/').next()?.parse().ok()
}

#[component]
fn App() -> Element {
    let mut library = use_signal(|| None::<Rc<Library>>);
    let mut load_error = use_signal(|| None::<String>);
    let progress = use_signal(|| "Starting…".to_string());
    // Only an update hides the page behind the loading screen; the first
    // load shows the page with a notice in place of its content.
    let mut loading = use_signal(|| false);
    let mut update_available = use_signal(|| UpdateAvailable(false));

    use_context_provider(|| library);
    use_context_provider(|| LoadProgress(progress));
    let pins = pins::Pins::provide();
    use_context_provider(|| SearchInput(Signal::new(String::new())));
    use_context_provider(|| update_available);
    use_context_provider(|| HoverSignal(Signal::new(None)));
    use_context_provider(|| Signal::new(search::Filters::default()));
    let mut sources = use_context_provider(|| Signal::new(sources::SourceSelection::default()));

    // Stores the source selection whenever it changes, once the stored one
    // is loaded.
    let mut selection_loaded = use_signal(|| false);
    use_effect(move || {
        let selection = sources();
        if selection_loaded() {
            spawn(async move { sources::save(&selection).await });
        }
    });
    let homebrew = move || sources.peek().homebrew.clone();
    let mut homebrew_load = use_context_provider(|| HomebrewLoad {
        busy: Signal::new(false),
        progress: Signal::new(String::new()),
    });

    let reload: ReloadRequest = use_coroutine(move |mut rx: UnboundedReceiver<Reload>| async move {
        while let Some(reason) = rx.next().await {
            match reason {
                Reload::Update => {
                    loading.set(true);
                    match data::resync_and_reload(homebrew(), progress).await {
                        Ok(lib) => {
                            library.set(Some(Rc::new(lib)));
                            update_available.set(UpdateAvailable(false));
                        }
                        Err(e) => load_error.set(Some(e)),
                    }
                    loading.set(false);
                }
                Reload::Homebrew => {
                    homebrew_load.busy.set(true);
                    let current = library.peek().clone();
                    let loaded = match current {
                        Some(current) => data::reload_homebrew(&current, homebrew(), homebrew_load.progress).await,
                        None => data::load_library(homebrew(), homebrew_load.progress, None, |_| {}).await,
                    };
                    match loaded {
                        Ok(lib) => {
                            library.set(Some(Rc::new(lib)));
                            homebrew_load.progress.set(String::new());
                        }
                        Err(e) => homebrew_load.progress.set(format!("Loading the homebrew failed: {e}")),
                    }
                    homebrew_load.busy.set(false);
                }
            }
        }
    });
    use_context_provider(|| reload);

    use_future(move || async move {
        pins.load().await;
        if let Some(selection) = sources::load().await {
            sources.set(selection);
        }
        selection_loaded.set(true);
        // A direct link's page shows as soon as the parts it needs are
        // loaded, and again with the whole library.
        let publish = move |lib: Library| library.set(Some(Rc::new(lib)));
        match data::load_library(homebrew(), progress, linked_kind(), publish).await {
            Ok(lib) => library.set(Some(Rc::new(lib))),
            Err(e) => {
                load_error.set(Some(e));
                return;
            }
        }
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
