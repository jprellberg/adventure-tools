//! Which sources are on, app-wide and stored locally: the ruleset, the
//! official sources switched off and the homebrew sources switched on
//! (which are downloaded and loaded into the library). Entities of a source
//! that is off are left out of the search results and the pinned view, and
//! a link prefers an entity of a source that is on.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::data::{db, ruleset_excluded_sources};

/// `STORE_META` key of the stored [`SourceSelection`].
const DB_KEY: &str = "sources";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceSelection {
    /// Whether the 2024 core rulebooks are on rather than the 2014 ones.
    pub use_2024: bool,
    /// Lowercased codes of the official sources switched off.
    hidden: BTreeSet<String>,
    /// Lowercased codes of the homebrew sources switched on.
    pub homebrew: BTreeSet<String>,
}

/// The 2024 ruleset: every official source on but the 2014 core rulebooks,
/// no homebrew.
impl Default for SourceSelection {
    fn default() -> Self {
        let mut selection = SourceSelection {
            use_2024: true,
            hidden: BTreeSet::new(),
            homebrew: BTreeSet::new(),
        };
        selection.set_ruleset(true);
        selection
    }
}

impl SourceSelection {
    /// Whether entities of the source `code` are shown.
    pub fn shown(&self, code: &str) -> bool {
        !self.hidden.contains(&code.to_lowercase())
    }

    /// Switches an official source on or off.
    pub fn toggle(&mut self, code: &str) {
        let code = code.to_lowercase();
        if !self.hidden.remove(&code) {
            self.hidden.insert(code);
        }
    }

    /// Switches every one of the `official` sources on or off.
    pub fn set_all(&mut self, shown: bool, official: &[Box<str>]) {
        self.hidden = if shown {
            BTreeSet::new()
        } else {
            official.iter().map(|s| s.to_lowercase()).collect()
        };
    }

    /// Switches on the core rulebooks of the selected edition and off those
    /// of the other; every other source keeps its state.
    pub fn set_ruleset(&mut self, use_2024: bool) {
        self.use_2024 = use_2024;
        for source in ruleset_excluded_sources(use_2024) {
            self.hidden.insert(source.to_lowercase());
        }
        for source in ruleset_excluded_sources(!use_2024) {
            self.hidden.remove(&source.to_lowercase());
        }
    }

    pub fn homebrew_enabled(&self, code: &str) -> bool {
        self.homebrew.contains(&code.to_lowercase())
    }

    /// Switches a homebrew source on or off; the library must be loaded
    /// again for it to take effect.
    pub fn toggle_homebrew(&mut self, code: &str) {
        let code = code.to_lowercase();
        if !self.homebrew.remove(&code) {
            self.homebrew.insert(code);
        }
    }
}

/// The stored selection, if one was stored before.
pub async fn load() -> Option<SourceSelection> {
    match db::get(db::STORE_META, DB_KEY).await {
        Ok(text) => serde_json::from_str(&text?).ok(),
        Err(e) => {
            dioxus::logger::tracing::warn!("loading the source selection: {e}");
            None
        }
    }
}

pub async fn save(selection: &SourceSelection) {
    let Ok(text) = serde_json::to_string(selection) else {
        return;
    };
    if let Err(e) = db::put(db::STORE_META, DB_KEY, &text).await {
        dioxus::logger::tracing::warn!("storing the source selection: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::SourceSelection;

    #[test]
    fn the_ruleset_switches_only_the_core_rulebooks() {
        let mut selection = SourceSelection::default();
        assert!(!selection.shown("PHB") && selection.shown("XPHB") && selection.shown("MPMM"));
        selection.toggle("MPMM");
        selection.set_ruleset(false);
        assert!(selection.shown("phb") && !selection.shown("XPHB") && !selection.shown("MPMM"));
    }
}
