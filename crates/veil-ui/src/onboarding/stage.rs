//! The photograph of the welcome page: the whole page on the welcome itself, then a panel on
//! the right that makes room for the choices. It shows the chosen scene and crosses into the
//! next one when another is picked.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui::{AnyElement, Bounds, Context, ContentMask, Corners, Div, ParentElement, Pixels, RenderImage, Styled, Window, canvas, div, point, prelude::*, px, size};
use veil_design::nero::motion as nm;

use super::view::Onboarding;
use crate::backgrounds::{self as bg, Source, Spec};

/// Gap between the panel and the page's edges, and the panel's corners.
pub(super) const INSET: f32 = 12.0;
const RADIUS: f32 = 10.0;
/// Width of the column of choices beside the panel; a page narrower than `SPLIT_MIN` has no
/// panel next to the choices.
pub(super) const COLUMN_W: f32 = 540.0;
const SPLIT_MIN: f32 = 860.0;
/// The panel making room (or taking the page back).
const MAKE_ROOM: u64 = 520;
/// The first photograph settles from slightly larger as it appears.
const SETTLE: u64 = 1100;
const SETTLE_ZOOM: f32 = 0.04;
/// Photographs are made in this shape, large enough for the whole page, then cropped to the panel
/// as it moves. Widths go in steps, so a resize seldom makes another.
const PHOTO_ASPECT: f32 = 1.6;
const PHOTO_STEP: f32 = 240.0;

pub(super) struct Stage {
    /// The page's size, measured when it was last painted.
    area: Rc<Cell<(f32, f32)>>,
    /// The photograph shown and the one it replaces, with when that began.
    now: Option<(Spec, Arc<RenderImage>)>,
    from: Option<Arc<RenderImage>>,
    at: Instant,
    /// How far the choices' column is open (0 = the photograph has the whole page): where it
    /// started, where it goes, since when.
    room: (f32, f32, Instant),
}

fn progress(at: Instant, dur: u64, speed: f32) -> f32 {
    if speed <= 0.0 { 1.0 } else { (at.elapsed().as_secs_f32() * 1000.0 * speed / dur as f32).min(1.0) }
}

impl Stage {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self { area: Rc::new(Cell::new((0.0, 0.0))), now: None, from: None, at: now, room: (0.0, 0.0, now) }
    }

    /// The images the window still holds for this page (to free them when it closes).
    pub(super) fn images(&mut self) -> Vec<Arc<RenderImage>> {
        self.now.take().map(|n| n.1).into_iter().chain(self.from.take()).collect()
    }

    /// Opens (or closes) the column; a change midway carries on from where it is.
    pub(super) fn open(&mut self, open: bool, speed: f32) {
        let to = f32::from(u8::from(open));
        if self.room.1 != to {
            self.room = (self.room_now(speed), to, Instant::now());
        }
    }

    fn room_now(&self, speed: f32) -> f32 {
        let (from, to, at) = self.room;
        from + (to - from) * nm::GLIDE.apply(progress(at, MAKE_ROOM, speed))
    }
}

/// Paints `img` (of `PHOTO_ASPECT`) over all of its box, cropped, `zoom` larger.
fn cropped(img: Arc<RenderImage>, zoom: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b: Bounds<Pixels>, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let width = w.max(h * PHOTO_ASPECT) * (1.0 + zoom) + 4.0;
            let height = width / PHOTO_ASPECT;
            let big = Bounds::new(
                point(b.origin.x - px((width - w) / 2.0), b.origin.y - px((height - h) / 2.0)),
                size(px(width), px(height)),
            );
            window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                let _ = window.paint_image(big, Corners::all(px(0.0)), img, 0, false);
            });
        },
    )
    .absolute()
    .inset_0()
}

impl Onboarding {
    /// The page is wide enough for the photograph beside the choices.
    pub(super) fn split(&self, window: &Window) -> bool {
        let (w, _) = self.stage.area.get();
        (if w > 0.0 { w } else { f32::from(window.viewport_size().width) - 240.0 }) >= SPLIT_MIN
    }

    /// Width of the column of choices.
    pub(super) fn column_w(&self, window: &Window) -> Option<f32> {
        self.split(window).then_some(COLUMN_W)
    }

    /// The photograph panel with `over` drawn on it; `None` when it has no room. `edge`: the
    /// page's colour, around the panel.
    pub(super) fn photo_panel(&mut self, edge: gpui::Hsla, over: Option<AnyElement>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let speed = crate::motion::nero_speed(cx);
        self.load_photo(window, cx);
        let (w, _) = self.stage.area.get();
        let w = if w > 0.0 { w } else { f32::from(window.viewport_size().width) - 240.0 };
        let room = self.stage.room_now(speed);
        let target = if self.split(window) { COLUMN_W } else { w };
        let left = INSET + (target - INSET) * room;
        let fade = progress(self.stage.at, nm::WALLPAPER, speed);
        let settle = nm::GLIDE.apply(progress(self.stage.at, SETTLE, speed));
        if fade >= 1.0
            && let Some(old) = self.stage.from.take()
            && self.stage.now.as_ref().is_none_or(|(_, now)| !Arc::ptr_eq(now, &old))
        {
            window.on_next_frame(move |window, _| {
                let _ = window.drop_image(old);
            });
        }
        if fade < 1.0 || settle < 1.0 || (room - self.stage.room.1).abs() > 0.0005 {
            window.request_animation_frame();
        }
        let first = self.stage.from.is_none();
        let mut panel = div().absolute().top(px(INSET)).bottom(px(INSET)).left(px(left)).right(px(INSET)).overflow_hidden();
        if let Some(old) = self.stage.from.clone() {
            panel = panel.child(cropped(old, 0.0));
        }
        if let Some((_, img)) = self.stage.now.clone() {
            let zoom = if first { SETTLE_ZOOM * (1.0 - settle) } else { 0.0 };
            panel = panel.child(div().absolute().inset_0().opacity(nm::INOUT.apply(fade)).child(cropped(img, zoom)));
        }
        panel = panel.children(over);
        // GPUI clips to a rectangle: a ring in the page's colour rounds the corners.
        let ring = div()
            .absolute()
            .top(px(-INSET))
            .left(px(-INSET))
            .right(px(-INSET))
            .bottom(px(-INSET))
            .rounded(px(RADIUS + INSET))
            .border_color(edge);
        let mut ring = ring;
        let b: gpui::AbsoluteLength = px(INSET).into();
        let s = ring.style();
        (s.border_widths.top, s.border_widths.right, s.border_widths.bottom, s.border_widths.left) = (Some(b), Some(b), Some(b), Some(b));
        let shown = left < w - INSET - 40.0;
        div().absolute().inset_0().child(self.measure(cx)).when(shown, |d| d.child(panel).child(div().absolute().top(px(INSET)).bottom(px(INSET)).left(px(left)).right(px(INSET)).child(ring)))
    }

    fn measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (cell, this) = (self.stage.area.clone(), cx.entity().downgrade());
        canvas(
            move |b: Bounds<Pixels>, window, _| {
                let size = (f32::from(b.size.width), f32::from(b.size.height));
                if cell.replace(size) != size {
                    window.on_next_frame(move |_, cx| {
                        let _ = this.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Makes the chosen scene's photograph off the UI thread; the one before stays until then.
    fn load_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = crate::app::settings(cx);
        // Online photographs (D-045): the one downloaded just now, a bundled one until then.
        let online = st.online_photos().then(crate::online_photos::current_file).flatten();
        let source = online.map_or_else(|| Source::Photo(st.scene().unwrap_or(&veil_core::scenes::DEFAULT).id), Source::Picture);
        let (w, h) = match self.stage.area.get() {
            (w, h) if w > 0.0 => (w, h),
            _ => (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height)),
        };
        let pixels = (w.max(h * PHOTO_ASPECT) * window.scale_factor() / PHOTO_STEP).ceil() * PHOTO_STEP;
        let spec = Spec::photo(source, pixels as u32, (pixels / PHOTO_ASPECT).round() as u32).plain();
        crate::online_photos::note_page(spec.w, spec.h);
        if self.stage.now.as_ref().is_some_and(|(s, _)| *s == spec) {
            return;
        }
        if let Some(img) = bg::cached(&spec) {
            let resized = self.stage.now.as_ref().is_some_and(|(s, _)| s.same_look(&spec));
            let old = self.stage.now.replace((spec, img)).map(|n| n.1);
            if resized {
                // The same photograph at another size: it just takes its place.
                if let Some(old) = old {
                    window.on_next_frame(move |window, _| {
                        let _ = window.drop_image(old);
                    });
                }
                return;
            }
            if let Some(older) = std::mem::replace(&mut self.stage.from, old) {
                window.on_next_frame(move |window, _| {
                    let _ = window.drop_image(older);
                });
            }
            self.stage.at = Instant::now();
            return;
        }
        if bg::begin(&spec) {
            let task = cx.background_executor().spawn(async move { bg::make(&spec) });
            cx.spawn(async move |this, cx| {
                let _ = task.await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }
}
