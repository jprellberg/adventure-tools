//! The sources view: which sources are on, for the whole app.

use dioxus::prelude::*;

use crate::card::{source_badge_classes, HOMEBREW_BADGE};
use crate::layout::{ListAction, MultiSelect, SelectOption};
use crate::sources::SourceSelection;
use crate::state::LibrarySignal;
use crate::{HomebrewLoad, Reload, ReloadRequest, UpdateAvailable};

/// Every source as a checkbox list: the official sources in the library
/// (with "all", "none" and the ruleset toggle) followed by every homebrew
/// source, which is downloaded and loaded in the background when switched
/// on, with its progress above the list. A data update, when there is one,
/// is offered above it too.
#[component]
pub fn SourcesPage() -> Element {
    let library = use_context::<LibrarySignal>();
    let mut sources = use_context::<Signal<SourceSelection>>();
    let reload = use_context::<ReloadRequest>();
    let homebrew_load = use_context::<HomebrewLoad>();
    let update_available = use_context::<Signal<UpdateAvailable>>()().0;
    let Some(lib) = library.read().clone() else {
        return rsx! {};
    };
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
            if update_available {
                div { class: "mb-2 flex items-center gap-2 rounded-lg border border-blue-300 bg-blue-50 px-2.5 py-1.5 text-xs text-blue-800",
                    span { class: "flex-1", "A data update is available." }
                    button {
                        class: "rounded-full border border-blue-300 bg-white px-3 py-1 font-medium hover:bg-blue-100",
                        onclick: move |_| reload.send(Reload::Update),
                        "Update"
                    }
                }
            }
            p { class: "mb-2 px-1 text-xs text-gray-500",
                "Entities of the sources switched off are hidden everywhere. Homebrew sources are downloaded when switched on."
            }
            if !homebrew_load.progress.read().is_empty() {
                p { class: "mb-2 flex items-center gap-2 rounded-lg border border-gray-200 bg-gray-50 px-2.5 py-1.5 text-xs text-gray-600",
                    if (homebrew_load.busy)() {
                        span { class: "h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-gray-200 border-t-gray-600" }
                    }
                    "{homebrew_load.progress}"
                }
            }
            MultiSelect {
                options,
                fill: true,
                page_search: true,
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
