//! Browser core model: tabs + lifecycle, omnibox input resolution, settings.
//! No UI, no engine objects: only the `veil-engine` command/event contract.

#![forbid(unsafe_code)]

pub mod data_dir;
pub mod folders;
pub mod interface;
pub mod omnibox;
pub mod profiles;
pub mod routes;
pub mod photos;
pub mod scenes;
pub mod settings;
pub mod tabs;
