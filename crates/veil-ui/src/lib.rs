//! Unlisted GPUI interface: components and browser chrome. Talks to the engine only via veil-engine.

mod accent;
pub(crate) mod account;
mod address_bar;
mod app;
mod assets;
mod backgrounds;
mod blocked_stats;
mod brand;
mod engine_logos;
mod favicons;
mod browser_window;
mod clear_data;
mod downloads;
mod forget;
mod permission_prompt;
mod profiles;
mod protected_content;
mod receipt;
mod scene_photos;
mod monogram;
mod online_photos;
mod site_permissions;
mod task_manager;
mod toast;
mod site_info;
mod tooltip;
mod translate;
mod updates;
#[cfg(feature = "ui-test-hooks")]
pub mod test_hooks;
mod focus_visible;
mod fuzzy;
pub mod material;
mod motion;
mod nero_pop;
mod onboarding;
mod palette;
mod platform;
pub mod settings_window;
pub mod library_window;
mod organise;
mod shortcuts;
mod space_ops;
mod text_input;
mod tint;
mod theme;

pub use address_bar::{AddressBar, AddressBarEvent, compact_url};
pub use app::{FilterListInfo, FilterLists, Services, SettingsHook, run};
pub use shortcuts::Cmd;
pub use text_input::{DisplaySegment, TextInput, TextInputEvent, TextTone};
pub use theme::{ActiveTheme, ThemeExt, font_family, hsla, set_theme};

/// Install the default theme (if none is set) and bind text-input keys.
pub fn init(cx: &mut gpui::App) {
    if cx.try_global::<ActiveTheme>().is_none() {
        set_theme(cx, veil_design::nero());
    }
    text_input::bind_keys(cx);
    address_bar::bind_keys(cx);
    settings_window::settings::bind_keys(cx);
}
