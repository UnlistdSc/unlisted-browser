//! Native Task Manager: VEIL's own process tree and tabs. Sampled every 2 s only
//! while the window is open and visible (no timer otherwise).
//! Contract: `open(cx)` opens the window, or focuses it if already open.

mod model;
mod sys;
mod view;

use gpui::{App, Global, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions, prelude::*, px, size};

use view::TaskManagerView;

#[derive(Default)]
struct Slot(Option<WindowHandle<TaskManagerView>>);

impl Global for Slot {}

pub(crate) fn open(cx: &mut App) {
    if let Some(handle) = cx.try_global::<Slot>().and_then(|s| s.0) {
        // `update` fails once the window has been closed; then open a new one.
        if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
            return;
        }
    }
    let bounds = crate::app::fit_bounds(crate::app::window_display(cx), size(px(880.0), px(640.0)), cx).0;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // GPUI validates `bounds` against this display (primary when None).
        display_id: crate::app::window_display(cx),
        titlebar: Some(TitlebarOptions {
            title: Some("Task Manager".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_min_size: Some(size(px(640.0), px(400.0))),
        ..Default::default()
    };
    match cx.open_window(options, |window, cx| cx.new(|cx| TaskManagerView::new(window, cx))) {
        Ok(handle) => cx.set_global(Slot(Some(handle))),
        Err(e) => tracing::error!("failed to open the task manager: {e}"),
    }
}
