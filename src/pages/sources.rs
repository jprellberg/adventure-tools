//! The sources view: which sources are on, for the whole app.

use dioxus::prelude::*;

use crate::card::{source_badge_classes, HOMEBREW_BADGE};
use crate::data::load::LoadStatus;
use crate::layout::{ListAction, MultiSelect, SelectOption};
use crate::sources::SourceSelection;
use crate::state::LibrarySignal;
use crate::{Reload, ReloadRequest, UpdateAvailable};

/// A blue notice with a button that acts on it.
#[component]
pub fn ActionNotice(button: String, onclick: EventHandler<MouseEvent>, children: Element) -> Element {
    rsx! {
        div { class: "mb-2 flex items-center gap-2 rounded-lg border border-blue-300 bg-blue-50 px-2.5 py-1.5 text-xs text-blue-800",
            span { class: "flex-1", {children} }
            button {
                class: "rounded-full border border-blue-300 bg-white px-3 py-1 font-medium hover:bg-blue-100",
                onclick: move |e| onclick.call(e),
                "{button}"
            }
        }
    }
}

/// A red notice saying what failed, laid out like [`ActionNotice`].
#[component]
pub fn ErrorNotice(children: Element) -> Element {
    rsx! {
        p { class: "mb-2 rounded-lg border border-red-300 bg-red-50 px-2.5 py-2.5 text-xs text-red-800",
            {children}
        }
    }
}

/// The notice at the top of the sources view: what is being downloaded or
/// loaded in the background and how far it got, or else why loading
/// failed, or else the data update, if there is one, with a button to start
/// it.
#[component]
fn LoadNotice() -> Element {
    let status = use_context::<Signal<LoadStatus>>();
    let reload = use_context::<ReloadRequest>();
    let update_available = use_context::<Signal<UpdateAvailable>>()().0;
    let status = status.read();
    if status.busy() {
        let percent = (status.done * 100.0).round();
        return rsx! {
            div { class: "mb-2 rounded-lg border border-blue-300 bg-blue-50 px-2.5 py-1.5 text-xs text-blue-800",
                div { class: "flex items-center gap-2",
                    span { class: "min-w-0 flex-1 truncate", title: "{status.task}", "{status.task}" }
                    span { class: "shrink-0 tabular-nums", "{percent}%" }
                }
                div { class: "mt-1 h-1 overflow-hidden rounded-full bg-blue-100",
                    div {
                        class: "h-full rounded-full bg-blue-400 transition-[width]",
                        style: "width: {percent}%",
                    }
                }
            }
        };
    }
    if let Some(error) = &status.error {
        return rsx! {
            div { class: "mb-2 flex items-center gap-2 rounded-lg border border-red-300 bg-red-50 px-2.5 py-1.5 text-xs text-red-800",
                span { class: "flex-1", "Loading the data failed: {error}" }
                button {
                    class: "rounded-full border border-red-300 bg-white px-3 py-1 font-medium hover:bg-red-100",
                    onclick: move |_| reload.send(Reload::Update),
                    "Retry"
                }
            }
        };
    }
    if update_available {
        return rsx! {
            ActionNotice {
                button: "Update",
                onclick: move |_| reload.send(Reload::Update),
                "A data update is available."
            }
        };
    }
    rsx! {}
}

/// Every source as a checkbox list: the official sources in the library
/// (with "all", "none" and the ruleset toggle) followed by every homebrew
/// source, which is downloaded and loaded in the background when switched
/// on, with what is being loaded (or the data update, when there is one)
/// above the list.
#[component]
pub fn SourcesPage() -> Element {
    let library = use_context::<LibrarySignal>();
    let mut sources = use_context::<Signal<SourceSelection>>();
    let reload = use_context::<ReloadRequest>();
    let lib = library.read().clone();
    let selection = sources.read().clone();
    let official: Vec<Box<str>> = lib
        .search_index
        .sources
        .iter()
        .filter(|source| !lib.is_homebrew(source))
        .cloned()
        .collect();
    let options: Vec<SelectOption> = official
        .iter()
        .map(|source| SelectOption {
            label: source.to_string(),
            title: lib.source_full_name(source).map(str::to_string),
            classes: Some(source_badge_classes(source, &lib)),
            checked: selection.shown(source),
        })
        .chain(lib.homebrew.iter().map(|source| SelectOption {
            label: source.abbreviation.clone(),
            title: Some(format!("{} (homebrew)", source.title)),
            classes: Some(HOMEBREW_BADGE),
            checked: selection.homebrew_enabled(&source.code),
        }))
        .collect();

    rsx! {
        // As high as the window below the header (`main`'s `pt-20 pb-4`), so
        // that the list fills what the notices above it leave.
        div { class: "mx-auto flex h-[calc(100dvh-6rem)] w-full max-w-xl flex-col",
            LoadNotice {}
            p { class: "mb-2 px-1 text-xs text-gray-500",
                "Entities of the sources switched off are hidden everywhere. Homebrew sources are downloaded when switched on."
            }
            MultiSelect {
                options,
                fill: true,
                on_toggle: {
                    let lib = lib.clone();
                    let official = official.clone();
                    move |i: usize| {
                        if let Some(source) = official.get(i) {
                            sources.write().toggle(source);
                        } else if let Some(source) = lib.homebrew.get(i - official.len()) {
                            sources.write().toggle_homebrew(&source.code);
                            reload.send(Reload::Homebrew);
                        }
                    }
                },
                for (shown, label) in [(true, "all"), (false, "none")] {
                    ListAction {
                        key: "{label}",
                        label,
                        title: "Show {label} of the official sources",
                        onclick: {
                            let official = official.clone();
                            move |_| sources.write().set_all(shown, &official)
                        },
                    }
                }
                for (use_2024, label) in [(false, "2014"), (true, "2024")] {
                    ListAction {
                        key: "{label}",
                        label,
                        title: "Show the {label} core rulebooks and hide the other edition's",
                        pressed: selection.use_2024 == use_2024,
                        onclick: move |_| sources.write().set_ruleset(use_2024),
                    }
                }
            }
        }
    }
}
