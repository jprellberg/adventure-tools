use std::rc::Rc;

use dioxus::prelude::*;

use crate::data::Library;

/// The library: whatever parts of it are loaded so far (see
/// `crate::data::load`).
pub type LibrarySignal = Signal<Rc<Library>>;
