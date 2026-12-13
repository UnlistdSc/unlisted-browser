//! Host module of the Settings page (`settings/`). Settings is no longer a window: it is an
//! internal `veil://settings` tab (see `browser_window::internal`). This module only
//! keeps the path of the shared controls used by the other native pages.

#[path = "settings/mod.rs"]
pub(crate) mod settings;
