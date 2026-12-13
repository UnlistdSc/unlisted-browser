//! CEF backend for the VEIL engine contract.
//!
//! # Threading model (see docs/ARCHITECTURE.md)
//! * CEF runs with `multi_threaded_message_loop`: CEF owns a dedicated UI thread.
//! * Every CEF object (`Browser`, `RequestContext`, ...) is created, used and
//!   dropped **only on the CEF UI thread**, inside [`state`]'s thread-local.
//! * The application's main thread runs the GPUI event loop and talks to the
//!   engine only through [`CefEngine`] (commands) and an event channel.
//! * Commands are queued and drained by a task posted to the CEF UI thread.
//!
//! # Process model
//! The executable is CEF's `bootstrap.exe` (renamed to `Unlisted.exe`), which sets up
//! the Windows sandbox and calls `RunWinMain` in `Unlisted.dll`. Every subprocess
//! (renderer, GPU, network, utility) re-enters through the same path and returns
//! from [`run`] after `execute_process`.

mod activity;
mod clear_data;
mod client;
mod engine;
mod farble;
mod forget;
mod ffi;
mod filter;
pub mod launch;
mod permissions;
mod privacy;
mod process;
mod protected;
mod shields;
mod state;
mod translate;
#[cfg(windows)]
mod win;

pub use engine::CefEngine;
pub use process::{RunOptions, chromium_version, run};

/// Page context menus whose engine callback is still pending (0 when every menu was answered).
/// Read-only diagnostic for the dev test hooks; callable from any thread.
pub fn pending_context_menus() -> usize {
    state::pending_menus()
}
