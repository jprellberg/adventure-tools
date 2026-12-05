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

use data::load::{LoadStatus, Loader, Priority};
use data::Library;
use routes::{EntityKind, Route};

fn main() {
    dioxus::launch(App);
}

/// Whether a newer data release is available for download - checked once in
/// the background after startup, surfaced by the sources button and offered
/// in the sources view.
#[derive(Clone, Copy, PartialEq)]
pub struct UpdateAvailable(pub bool);

/// What a [`ReloadRequest`] loads the library again for.
#[derive(Clone, Copy, PartialEq)]
pub enum Reload {
    /// Downloads every update (the action behind the update button).
    Update,
    /// Loads the enabled homebrew sources, after the selection changed.
    Homebrew,
}

/// Sends a message to load the library again in the background (see
/// `data::load::Loader`).
pub type ReloadRequest = Coroutine<Reload>;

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

/// What the page the app was opened at shows - its pins, or the entity or
/// book it links to - whose parts of the library are loaded first.
fn priority(pins: &[pins::PinId]) -> Priority {
    let mut priority = Priority {
        ids: pins.to_vec(),
        ..Default::default()
    };
    let path = js_sys::eval("location.pathname")
        .ok()
        .and_then(|path| path.as_string())
        .unwrap_or_default();
    // The path within the app, after the base path it is served under.
    let route = ["/entities/", "/books/"]
        .iter()
        .find_map(|start| path.find(start))
        .map_or("/", |start| &path[start..]);
    match route.parse::<Route>() {
        Ok(Route::EntityDetail { detail }) => {
            if let Some(target) = detail.0 {
                priority
                    .ids
                    .push(pins::PinId::new(target.kind, &target.source, &target.name));
                if target.kind == EntityKind::Books {
                    priority.book = Some(target.source);
                }
                priority.kind = Some(target.kind);
            }
        }
        Ok(Route::Book { source, .. }) => {
            priority.kind = Some(EntityKind::Books);
            priority.book = Some(source);
        }
        _ => {}
    }
    priority
}

#[component]
fn App() -> Element {
    let library = use_context_provider(|| Signal::new(Rc::new(Library::default())));
    let status = use_context_provider(|| Signal::new(LoadStatus::starting()));
    let pins = pins::Pins::provide();
    use_context_provider(|| SearchInput(Signal::new(String::new())));
    let mut update_available = use_context_provider(|| Signal::new(UpdateAvailable(false)));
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

    // Loads the library in the background, then whatever is asked for, one
    // task after the other.
    let reload: ReloadRequest = use_coroutine(move |mut rx: UnboundedReceiver<Reload>| async move {
        pins.load().await;
        if let Some(selection) = sources::load().await {
            sources.set(selection);
        }
        selection_loaded.set(true);
        let mut loader = Loader::new(library, status);
        let first = priority(&pins.list.peek());
        loader.start(&homebrew(), first).await;
        if status.peek().error.is_none() {
            spawn(async move {
                if let Ok(true) = data::load::update_available().await {
                    update_available.set(UpdateAvailable(true));
                }
            });
        }
        while let Some(first) = rx.next().await {
            // Requests that queued up meanwhile are served at once.
            let mut requests = vec![first];
            while let Ok(request) = rx.try_recv() {
                requests.push(request);
            }
            if requests.contains(&Reload::Update) {
                loader.update(&homebrew()).await;
                if status.peek().error.is_none() {
                    update_available.set(UpdateAvailable(false));
                }
            } else {
                loader.homebrew(&homebrew()).await;
            }
        }
    });
    use_context_provider(|| reload);

    rsx! {
        document::Link { rel: "stylesheet", href: asset!("/assets/tailwind.css") }
        Router::<Route> {}
    }
}
