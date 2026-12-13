//! Library (history & bookmarks) window internals.

mod model;
mod view;

pub(crate) use model::{host_of, restorable};
pub(crate) use view::{LibraryEvent, LibraryView};
