//! GPUI front end: one frameless 760 x 480 window.

mod assets;
mod theme;
mod view;

use std::{path::PathBuf, sync::Arc};

use gpui::{
    App, Application, Bounds, DisplayId, KeyBinding, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, prelude::*, px, size,
};

use crate::{
    paths::{Env, Existing},
    payload::Package,
};
pub use view::Mode;
use view::{Dismiss, FocusNext, FocusPrev, Installer};

pub enum Start {
    Install { package: Result<Arc<Package>, String>, existing: Option<Existing> },
    Uninstall { dir: PathBuf, version: String },
    /// Install over `existing` without a Welcome step (`--update`).
    Update { package: Result<Arc<Package>, String>, existing: Option<Existing>, update: crate::update_mode::UpdateArgs },
}

fn display(env: &Env, cx: &App) -> Option<DisplayId> {
    if !env.honour_test_display() {
        return None;
    }
    let want = std::env::var("VEIL_DISPLAY").ok()?;
    let displays = cx.displays();
    let primary = cx.primary_display().map(|d| d.id());
    let pick = if want.eq_ignore_ascii_case("secondary") {
        displays.iter().find(|d| Some(d.id()) != primary)
    } else {
        displays.get(want.trim().parse::<usize>().ok()?)
    };
    pick.map(|d| d.id())
}

pub fn run(env: Env, start: Start) {
    Application::new().with_assets(assets::Assets).run(move |cx: &mut App| {
        assets::load_fonts(cx);
        cx.bind_keys([
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrev, None),
            KeyBinding::new("escape", Dismiss, None),
        ]);
        let no_activate = env.honour_test_display() && std::env::var_os("VEIL_DEBUG_NO_ACTIVATE").is_some();
        let display_id = display(&env, cx);
        let bounds = Bounds::centered(display_id, size(px(theme::WIN_W), px(theme::WIN_H)), cx);
        let mut update = None;
        let mode = match start {
            Start::Install { package, existing } => Mode::Install { package, existing },
            Start::Update { package, existing, update: u } => {
                update = Some(u);
                Mode::Install { package, existing }
            }
            Start::Uninstall { dir, version } => Mode::Uninstall { dir, version },
        };
        let title = match mode {
            Mode::Install { .. } => "Unlisted Setup",
            Mode::Uninstall { .. } => "Uninstall Unlisted",
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), appears_transparent: true, traffic_light_position: None }),
            focus: !no_activate,
            show: true,
            kind: WindowKind::Normal,
            is_movable: true,
            is_resizable: false,
            is_minimizable: true,
            display_id,
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("Unlisted.Setup".into()),
            ..Default::default()
        };
        let env2 = env.clone();
        let opened = cx.open_window(options, move |window, cx| {
            if let Some(hwnd) = crate::platform::hwnd_of(window) {
                crate::platform::style_window(hwnd);
            }
            cx.new(|cx| Installer::new(env2, mode, update, window, cx))
        });
        if let Err(e) = opened {
            crate::platform::error_box(&format!("Unlisted Setup could not open its window.\n\n{e}"));
            cx.quit();
            return;
        }
        // Setup has exactly one window: closing it ends the process. (`cx.windows()` may
        // still list the closing window here, so do not test for an empty list.)
        cx.on_window_closed(|cx| cx.quit()).detach();
    });
}
