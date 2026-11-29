//! Which sources are on, stored locally: the ruleset, the official sources
//! the filter hides and the homebrew sources enabled (which are downloaded
//! and loaded into the library).

use std::collections::BTreeSet;

use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::data::db;

/// `STORE_META` key of the stored [`Selection`].
const DB_KEY: &str = "sources";

/// The lowercased codes of the enabled homebrew sources.
#[derive(Clone, Copy, PartialEq)]
pub struct EnabledHomebrew(pub Signal<BTreeSet<String>>);

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Selection {
    pub use_2024: bool,
    /// Lowercased codes of the official sources switched off.
    pub hidden: BTreeSet<String>,
    /// Lowercased codes of the homebrew sources switched on.
    pub homebrew: BTreeSet<String>,
}

/// The stored selection, if one was stored before.
pub async fn load() -> Option<Selection> {
    match db::get(db::STORE_META, DB_KEY).await {
        Ok(text) => serde_json::from_str(&text?).ok(),
        Err(e) => {
            dioxus::logger::tracing::warn!("loading the source selection: {e}");
            None
        }
    }
}

pub async fn save(selection: &Selection) {
    let Ok(text) = serde_json::to_string(selection) else {
        return;
    };
    if let Err(e) = db::put(db::STORE_META, DB_KEY, &text).await {
        dioxus::logger::tracing::warn!("storing the source selection: {e}");
    }
}
