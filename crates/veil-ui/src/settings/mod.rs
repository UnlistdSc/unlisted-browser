//! Settings page internals: pure model (`model`), reusable controls
//! (`controls`) and the page view (`view`), embedded in a browser tab.

mod appearance;
mod colour;
pub(crate) mod controls;
pub(crate) mod fx;
mod model;
mod motion_page;
pub(crate) mod nero_look;
mod account_page;
mod profiles_page;
mod theme_editor;
mod theme_logic;
mod view;
pub(crate) use view::bind_keys;

pub(crate) use view::{SettingsEvent, SettingsView};

/// The next Shields settings page scrolls to the filter lists (the shield panel's button).
pub(crate) fn reveal_filter_lists() {
    view::reveal(model::Item::FilterLists);
}
