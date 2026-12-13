//! Spaces UI (D-022, PRD SPC-01): the switcher at the bottom of the sidebar, the compact space
//! button of the horizontal layout, the switch animation, swipe gestures and the per-space
//! look (tint and theme). Popovers (menu, editor, delete confirmation) live in `popover`.
//!
//! State is kept per window in a thread-local keyed by the window entity, so `BrowserWindow`
//! itself needs no new fields.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{DispatchPhase, EntityId, ScrollHandle, ScrollWheelEvent};
use veil_core::settings::{FrameTint, SpaceDef};
use veil_core::tabs::unix_now_ms;
use veil_design::nero::motion as nm;
use veil_design::{Color, Theme};

use super::*;

pub(in crate::browser_window) mod popover;

use popover::HostKind;

/// Travel of the tab list while a space switch plays.
const SLIDE_PX: f32 = 14.0;
/// Share of the switch spent fading the old content out; the model switches at its end.
const OUT_FRAC: f32 = 0.35;
/// Page turn (PRD phase 4, touch 7): the colour wipe after a space switch.
const PAGE_TURN: Duration = Duration::from_millis(220);

/// The shell's page turn replaces the colour crossfade of a space switch.
fn page_turn_on(cx: &App) -> bool {
    super::super::shell::enabled() && app::settings(cx).appearance.signature.page_turn
}

/// Horizontal travel (px) that counts as one swipe.
const SWIPE_THRESHOLD: f32 = 48.0;
/// A gesture ends after this long without horizontal scroll events (momentum included).
const SWIPE_QUIET: Duration = Duration::from_millis(240);
const BTN: f32 = 28.0;

/// Colours a window shows for one space.
#[derive(Clone)]
pub(super) struct Look {
    tint: FrameTint,
    theme: Theme,
}

enum Step {
    Steady,
    /// Fading the old content out; `due` = the model switch is due and not yet queued.
    Out { due: bool },
    In,
    Done,
}

struct Anim {
    /// What the window looked like when the switch began (the colour crossfade starts here).
    from: Look,
    to: u32,
    /// +1 when the target comes later in the space order, -1 earlier.
    dir: f32,
    start: Instant,
    out: Duration,
    inn: Duration,
    /// How long the new tabs take to come in (the shell staggers them; at least `inn`).
    list_in: Duration,
    committed: Option<Instant>,
    commit_queued: bool,
}

/// Accumulates horizontal scroll deltas into one switch per gesture.
#[derive(Default)]
struct Swipe {
    acc: f32,
    last: Option<Instant>,
    locked: bool,
}

impl Swipe {
    /// Feeds a horizontal scroll delta; `Some(+1)` / `Some(-1)` = next / previous space, once
    /// per gesture.
    fn feed(&mut self, dx: f32, now: Instant) -> Option<i32> {
        if self.last.is_none_or(|t| now.duration_since(t) > SWIPE_QUIET) {
            self.acc = 0.0;
            self.locked = false;
        }
        self.last = Some(now);
        if self.locked {
            return None;
        }
        self.acc += dx;
        if self.acc.abs() >= SWIPE_THRESHOLD {
            self.locked = true;
            // GPUI reports a scroll to the right (fingers moving left) as a negative delta.
            return Some(if self.acc < 0.0 { 1 } else { -1 });
        }
        None
    }
}

pub(super) struct SpacesState {
    anim: Option<Anim>,
    swipe: Swipe,
    pub(super) pop: Option<popover::Pop>,
    strip: ScrollHandle,
    themes: HashMap<String, Theme>,
    /// Space last shown in the strip (scrolls the active icon into view on change).
    shown: u32,
    /// Window height in DIP (popover size limit).
    win_h: f32,
}

thread_local! {
    static STATES: RefCell<HashMap<EntityId, SpacesState>> = RefCell::new(HashMap::new());
}

pub(super) fn with_state<R>(id: EntityId, f: impl FnOnce(&mut SpacesState) -> R) -> R {
    STATES.with(|s| {
        let mut s = s.borrow_mut();
        let st = s.entry(id).or_insert_with(|| SpacesState {
            anim: None,
            swipe: Swipe::default(),
            pop: None,
            strip: ScrollHandle::new(),
            themes: HashMap::new(),
            shown: 0,
            win_h: 600.0,
        });
        f(st)
    })
}

fn ease(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    1.0 - (1.0 - p).powi(3)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    lerp(f32::from(a), f32::from(b), t).round().clamp(0.0, 255.0) as u8
}

fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    Color { r: lerp_u8(a.r, b.r, t), g: lerp_u8(a.g, b.g, t), b: lerp_u8(a.b, b.b, t), a: lerp_u8(a.a, b.a, t) }
}

fn lerp_opt(a: Option<Color>, b: Option<Color>, t: f32) -> Option<Color> {
    match (a, b) {
        (Some(x), Some(y)) => Some(lerp_color(x, y, t)),
        (x, y) => {
            if t < 0.5 {
                x
            } else {
                y
            }
        }
    }
}

/// Crossfade between two themes: every palette colour interpolates, everything else (metrics,
/// fonts, motion) switches at the midpoint.
fn lerp_theme(a: &Theme, b: &Theme, t: f32) -> Theme {
    if t <= 0.0 {
        return a.clone();
    }
    if t >= 1.0 {
        return b.clone();
    }
    let mut out = if t < 0.5 { a.clone() } else { b.clone() };
    let (pa, pb) = (&a.palette, &b.palette);
    let p = &mut out.palette;
    p.window_bg = lerp_color(pa.window_bg, pb.window_bg, t);
    p.sidebar = lerp_color(pa.sidebar, pb.sidebar, t);
    p.surface = lerp_color(pa.surface, pb.surface, t);
    p.elevated = lerp_color(pa.elevated, pb.elevated, t);
    p.border = lerp_color(pa.border, pb.border, t);
    p.text = lerp_color(pa.text, pb.text, t);
    p.text_secondary = lerp_color(pa.text_secondary, pb.text_secondary, t);
    p.text_muted = lerp_color(pa.text_muted, pb.text_muted, t);
    p.accent = lerp_color(pa.accent, pb.accent, t);
    p.accent_text = lerp_color(pa.accent_text, pb.accent_text, t);
    p.danger = lerp_color(pa.danger, pb.danger, t);
    p.focus_ring = lerp_color(pa.focus_ring, pb.focus_ring, t);
    p.selection = lerp_color(pa.selection, pb.selection, t);
    p.hover = lerp_opt(pa.hover, pb.hover, t);
    p.pressed = lerp_opt(pa.pressed, pb.pressed, t);
    p.selected = lerp_opt(pa.selected, pb.selected, t);
    p.border_strong = lerp_opt(pa.border_strong, pb.border_strong, t);
    p.success = lerp_opt(pa.success, pb.success, t);
    p.toolbar = lerp_opt(pa.toolbar, pb.toolbar, t);
    p.field = lerp_opt(pa.field, pb.field, t);
    out
}

fn hex(c: (u8, u8, u8)) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// Crossfade between two frame tints. A tint appearing or vanishing fades its intensity; two
/// tints interpolate colour by colour (the shorter palette repeats its last colour).
fn lerp_tint(a: &FrameTint, b: &FrameTint, t: f32) -> FrameTint {
    if t <= 0.0 {
        return a.clone();
    }
    if t >= 1.0 {
        return b.clone();
    }
    let (ra, rb) = (a.rgb(), b.rgb());
    match (ra.is_empty(), rb.is_empty()) {
        (true, true) => b.clone(),
        (true, false) => FrameTint { intensity: lerp(0.0, f32::from(b.intensity), t).round() as u8, ..b.clone() },
        (false, true) => FrameTint { intensity: lerp(f32::from(a.intensity), 0.0, t).round() as u8, ..a.clone() },
        (false, false) => {
            let n = ra.len().max(rb.len());
            let pick = |v: &[(u8, u8, u8)], i: usize| v[i.min(v.len() - 1)];
            let colors = (0..n)
                .map(|i| {
                    let (x, y) = (pick(&ra, i), pick(&rb, i));
                    hex((lerp_u8(x.0, y.0, t), lerp_u8(x.1, y.1, t), lerp_u8(x.2, y.2, t)))
                })
                .collect();
            let da = (f32::from(b.angle) - f32::from(a.angle) + 540.0).rem_euclid(360.0) - 180.0;
            FrameTint {
                colors,
                angle: (f32::from(a.angle) + da * t).rem_euclid(360.0).round() as u16 % 360,
                intensity: lerp(f32::from(a.intensity), f32::from(b.intensity), t).round() as u8,
            }
        }
    }
}

/// Where a window shows its spaces switcher.
impl BrowserWindow {
    // ---- look ------------------------------------------------------------------------------

    /// The theme with the user's font size and reduced-motion applied, like the global one.
    fn resolve_space_theme(&self, name: &str, cx: &mut Context<Self>) -> Option<Theme> {
        let eid = cx.entity_id();
        if let Some(t) = with_state(eid, |s| s.themes.get(name).cloned()) {
            return Some(t);
        }
        let mut theme = veil_design::presets()
            .into_iter()
            .find(|t| t.name.eq_ignore_ascii_case(name))
            .or_else(|| app::list_custom_themes(cx).into_iter().find(|t| t.name.eq_ignore_ascii_case(name)))?;
        let s = app::settings(cx);
        theme.typography.ui_font_size = s.appearance.ui_font_size as f32;
        if s.appearance.reduce_motion {
            theme.motion.enabled = false;
        }
        let theme = theme.validate();
        with_state(eid, |s| s.themes.insert(name.to_owned(), theme.clone()));
        Some(theme)
    }

    /// The look of `space` once settled, including the editor's live preview.
    fn steady_look(&self, space: u32, global: &Theme, cx: &mut Context<Self>) -> Look {
        let (def, global_tint) = {
            let s = app::settings(cx);
            (s.space(space).clone(), s.appearance.tint.clone())
        };
        let (mut tint, mut theme) = (def.tint, def.theme);
        if let Some((editing, t, th)) = popover::preview(cx.entity_id())
            && (editing.is_none() || editing == Some(def.id))
        {
            tint = t;
            theme = th;
        }
        Look {
            tint: tint.unwrap_or(global_tint),
            theme: theme.and_then(|n| self.resolve_space_theme(&n, cx)).unwrap_or_else(|| global.clone()),
        }
    }

    /// The look on screen at `now` and where the switch animation stands.
    fn compute_look(&self, theme: &Theme, now: Instant, cx: &mut Context<Self>) -> (Look, Step) {
        let eid = cx.entity_id();
        let active = self.model.active_space();
        let anim = with_state(eid, |s| s.anim.as_ref().map(|a| (a.committed, a.start, a.out, a.inn, a.list_in, a.from.clone(), a.commit_queued)));
        match anim {
            None => (self.steady_look(active, theme, cx), Step::Steady),
            Some((None, start, out, _, _, from, queued)) => (from, Step::Out { due: now >= start + out && !queued }),
            Some((Some(at), _, _, inn, list_in, from, _)) => {
                let since = now.duration_since(at);
                let p = if inn.is_zero() { 1.0 } else { since.as_secs_f32() / inn.as_secs_f32() };
                let to = self.steady_look(active, theme, cx);
                if since >= inn.max(list_in) {
                    (to, Step::Done)
                } else if p >= 1.0 {
                    // The colours have arrived; the new tabs are still coming in.
                    (to, Step::In)
                } else if page_turn_on(cx) {
                    // Page turn: the new colours at once; the shell wipes the old ones away.
                    (to, Step::In)
                } else {
                    let t = ease(p);
                    (Look { tint: lerp_tint(&from.tint, &to.tint, t), theme: lerp_theme(&from.theme, &to.theme, t) }, Step::In)
                }
            }
        }
    }

    /// Page turn (PRD phase 4, touch 7) while it plays: eased progress 0..1, direction (+1 = the
    /// target is later in the space order) and the frame colour being wiped away.
    pub(in crate::browser_window) fn page_turn(&self, cx: &Context<Self>) -> Option<(f32, f32, gpui::Hsla)> {
        if !page_turn_on(cx) {
            return None;
        }
        let (at, inn, dir, from) =
            with_state(cx.entity_id(), |s| s.anim.as_ref().and_then(|a| a.committed.map(|at| (at, a.inn, a.dir, a.from.clone()))))?;
        let p = if inn.is_zero() { 1.0 } else { Instant::now().duration_since(at).as_secs_f32() / inn.as_secs_f32() };
        if p >= 1.0 {
            return None;
        }
        let base = crate::theme::hsla(from.theme.palette.window_bg);
        let text = crate::theme::hsla(from.theme.palette.text);
        let colour = crate::tint::TintSpec::new(&from.tint, base, text).map_or(base, |s| s.average());
        Some((ease(p), dir, colour))
    }

    /// Render hook (chrome.rs): the theme and frame tint this window shows right now. Also runs
    /// the per-frame housekeeping of the spaces UI. `None` tint = use the global one.
    pub(super) fn space_look(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> (Theme, Option<FrameTint>) {
        let eid = cx.entity_id();
        self.space_housekeeping(window, cx);
        let (animating, editing) = with_state(eid, |s| (s.anim.is_some(), s.pop.as_ref().is_some_and(popover::Pop::is_editor)));
        let styled = app::settings(cx).spaces.iter().any(|x| x.tint.is_some() || x.theme.is_some());
        if !animating && !editing && !styled {
            return (theme, None);
        }
        let (look, step) = self.compute_look(&theme, Instant::now(), cx);
        match step {
            Step::Steady => {}
            Step::Out { due } => {
                if due {
                    with_state(eid, |s| {
                        if let Some(a) = s.anim.as_mut() {
                            a.commit_queued = true;
                        }
                    });
                    cx.defer_in(window, |this, window, cx| this.commit_space_switch(window, cx));
                }
                crate::motion::keep_animating(window);
            }
            Step::In => crate::motion::keep_animating(window),
            Step::Done => with_state(eid, |s| s.anim = None),
        }
        (look.theme, Some(look.tint))
    }

    /// Per-frame work that needs the window: focus for a freshly opened popover and scrolling
    /// the active icon into view.
    fn space_housekeeping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let eid = cx.entity_id();
        let active = self.model.active_space();
        let win_h = f32::from(window.viewport_size().height);
        let changed = with_state(eid, |s| {
            s.win_h = win_h;
            let c = s.shown != active;
            s.shown = active;
            c
        });
        if changed {
            let ix = app::settings(cx).spaces.iter().position(|x| x.id == active).unwrap_or(0);
            with_state(eid, |s| s.strip.scroll_to_item(ix));
        }
        self.popover_housekeeping(window, cx);
    }

    // ---- switching -------------------------------------------------------------------------

    /// Position of `id` in the space order.
    fn space_index(&self, id: u32, cx: &App) -> Option<usize> {
        let _ = self;
        app::settings(cx).spaces.iter().position(|s| s.id == id)
    }

    /// The space shown by the switcher indicator: the target while a switch is playing.
    fn indicated_space(&self, cx: &Context<Self>) -> u32 {
        with_state(cx.entity_id(), |s| s.anim.as_ref().map(|a| a.to)).unwrap_or_else(|| self.model.active_space())
    }

    /// Switches to `target` with the slide / fade (instant under reduced motion or when no
    /// sidebar list is on screen). The tab model changes at the end of the fade-out.
    pub(super) fn switch_space(&mut self, target: u32, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing || self.space_index(target, cx).is_none() {
            return;
        }
        let eid = cx.entity_id();
        let shown = self.indicated_space(cx);
        if shown == target {
            return;
        }
        self.close_space_pop(window, cx, false);
        let cfg = crate::motion::config(cx);
        let total = cfg.duration(Category::Sidebar);
        let motion = !(cfg.reduced || total.is_zero());
        // The classic chrome slides only the vertical layout's tab list; elsewhere just the
        // colours fade. The shell slides its tabs in every layout (the sidebar and the strip).
        let shell = super::super::shell::enabled();
        let animate = motion && (shell || app::settings(cx).layout.has_sidebar());
        let order = |id| self.space_index(id, cx).unwrap_or(0) as f32;
        let dir = if order(target) >= order(self.model.active_space()) { 1.0 } else { -1.0 };
        let now = Instant::now();
        if !animate {
            let global = cx.theme().clone();
            let (from, _) = self.compute_look(&global, now, cx);
            with_state(eid, |s| s.anim = None);
            self.apply_space_switch(target, window, cx);
            if motion {
                with_state(eid, |s| {
                    s.anim = Some(Anim {
                        from,
                        to: target,
                        dir,
                        start: now,
                        out: Duration::ZERO,
                        inn: total,
                        list_in: total,
                        committed: Some(now),
                        commit_queued: true,
                    });
                });
            }
            cx.notify();
            return;
        }
        // A switch already fading out only changes its target; one fading in restarts from the
        // colours on screen.
        let retarget = with_state(eid, |s| match s.anim.as_mut() {
            Some(a) if a.committed.is_none() => {
                a.to = target;
                a.dir = dir;
                true
            }
            _ => false,
        });
        if retarget {
            cx.notify();
            return;
        }
        let global = cx.theme().clone();
        let (from, _) = self.compute_look(&global, now, cx);
        // The shell (Nero): the old tabs leave in SPACE_OUT, the new ones come in over SPACE_IN,
        // one after the other.
        let (out, list_in) = if shell {
            let speed = crate::motion::nero_speed(cx).max(0.05);
            let ms = |v: u64| Duration::from_secs_f32(v as f32 / speed / 1000.0);
            (ms(nm::SPACE_OUT), ms(nm::SPACE_IN + nm::SPACE_STAGGER_IN * nm::SPACE_STAGGER_MAX))
        } else {
            (total.mul_f32(OUT_FRAC), Duration::ZERO)
        };
        let inn = if page_turn_on(cx) { PAGE_TURN } else { total.saturating_sub(out) };
        with_state(eid, |s| {
            s.anim = Some(Anim { from, to: target, dir, start: now, out, inn, list_in, committed: None, commit_queued: false });
        });
        cx.notify();
    }

    /// End of the fade-out: the model switches while the old list is fully transparent.
    pub(super) fn commit_space_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let eid = cx.entity_id();
        let Some(to) = with_state(eid, |s| s.anim.as_ref().filter(|a| a.committed.is_none()).map(|a| a.to)) else { return };
        self.apply_space_switch(to, window, cx);
        with_state(eid, |s| {
            if let Some(a) = s.anim.as_mut() {
                a.committed = Some(Instant::now());
            }
        });
        cx.notify();
    }

    /// The actual model change, shared by the animated and the instant path.
    fn apply_space_switch(&mut self, target: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup(window, cx, false);
        if self.devtools.is_some() {
            self.close_devtools(cx);
        }
        let prev = self.active_view();
        let cmds = self.model.set_active_space(target, unix_now_ms());
        self.send(cmds);
        window.blur();
        self.model_changed(window, cx);
        self.focus_chrome_if_native(prev);
    }

    /// A space was deleted (in any window): its tabs already moved to `fallback` in the model.
    pub(crate) fn space_removed(&mut self, id: u32, fallback: u32, window: &mut Window, cx: &mut Context<Self>) {
        with_state(cx.entity_id(), |s| s.anim = None);
        self.close_space_pop(window, cx, false);
        self.model.remove_space(id, fallback);
        self.model_changed(window, cx);
    }

    /// Next / previous space (wraps around).
    fn step_space(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<u32> = app::settings(cx).spaces.iter().map(|s| s.id).collect();
        if ids.len() < 2 {
            return;
        }
        let cur = ids.iter().position(|&i| i == self.indicated_space(cx)).unwrap_or(0) as i32;
        let n = ids.len() as i32;
        let next = ids[(cur + delta).rem_euclid(n) as usize];
        self.switch_space(next, window, cx);
    }

    /// Space commands (Alt+1..9, palette, menus, settings buttons).
    pub(crate) fn run_space_cmd(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        match cmd {
            Cmd::SelectSpace(i) => {
                let id = app::settings(cx).spaces.get(i).map(|s| s.id);
                if let Some(id) = id {
                    self.switch_space(id, window, cx);
                }
            }
            Cmd::NextSpace => self.step_space(1, window, cx),
            Cmd::PrevSpace => self.step_space(-1, window, cx),
            Cmd::NewSpace => self.open_space_editor(None, window, cx),
            Cmd::EditSpace(id) => self.open_space_editor(Some(id), window, cx),
            Cmd::DeleteSpace(id) => self.open_space_confirm(id, window, cx),
            Cmd::MoveSpace(id, forward) => crate::space_ops::move_space(cx, id, forward),
            _ => {}
        }
    }

    // ---- sidebar switcher ------------------------------------------------------------------

    fn space_button(&self, i: usize, sp: &SpaceDef, active: bool, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = format!("space:{}", sp.id);
        let hv = anim::value(&format!("{key}:h"), f32::from(anim::is_hovered(&key)), 0.0, Category::Hover);
        let on = anim::value(&format!("{key}:a"), f32::from(active), f32::from(active), Category::Tab);
        let glyph = crate::space_ops::glyph(sp);
        let tip = if i < 9 { format!("{}  Alt+{}", sp.name, i + 1) } else { sp.name.clone() };
        let fg = c.text2.blend(c.text.opacity(on.max(hv)));
        let id = sp.id;
        let hover_key = key.clone();
        let el = div()
            .id(("space-btn", id as usize))
            .relative()
            .w(px(BTN))
            .h(px(BTN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(BTN_RADIUS))
            .bg(c.row_hover.opacity(hv * (1.0 - on)).blend(c.row_selected.opacity(on)))
            .text_color(fg)
            .text_size(px(c.size))
            .font_weight(FontWeight::MEDIUM)
            .tooltip(crate::tooltip::tooltip(tip))
            .child(crate::space_ops::mark(&glyph, 16.0, fg))
            .child(
                div()
                    .absolute()
                    .bottom(px(2.))
                    .left(px((BTN - 10.0) / 2.0))
                    .w(px(10.))
                    .h(px(2.))
                    .rounded_full()
                    .bg(c.text.opacity(0.85 * on)),
            );
        focusable(el, c, act(cx, move |this, window, cx| this.switch_space(id, window, cx)))
            .on_hover(move |h: &bool, window, _| {
                anim::set_hover(&hover_key, *h);
                window.refresh();
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_space_context(id, ev.position, window, cx);
                }),
            )
    }

    fn plus_button(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let key = "space:new";
        let hv = anim::value("space:new:h", f32::from(anim::is_hovered(key)), 0.0, Category::Hover);
        let el = div()
            .id("space-new")
            .w(px(BTN))
            .h(px(BTN))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(BTN_RADIUS))
            .bg(c.row_hover.opacity(hv))
            .tooltip(crate::tooltip::tooltip("New space"))
            .child(crate::assets::icon("plus", 14.0, c.text3.blend(c.text.opacity(hv))));
        focusable(el, c, act(cx, |this, window, cx| this.run(Cmd::NewSpace, window, cx))).on_hover(move |h: &bool, window, _| {
            anim::set_hover(key, *h);
            window.refresh();
        })
    }

    /// Invisible element that measures its parent and listens for horizontal swipes while the
    /// pointer is over the sidebar (x up to `right`).
    fn swipe_probe(&self, right: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let weak = weak.clone();
                window.on_mouse_event(move |ev: &ScrollWheelEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || f32::from(ev.position.x) > right {
                        return;
                    }
                    let d = ev.delta.pixel_delta(px(20.));
                    let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                    if dx == 0.0 || dx.abs() < dy.abs() * 1.2 {
                        return;
                    }
                    let weak = weak.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            let step = with_state(cx.entity_id(), |s| s.swipe.feed(dx, Instant::now()));
                            if let Some(step) = step {
                                this.step_space(step, window, cx);
                            }
                        });
                    });
                });
            },
        )
        .absolute()
        .size_full()
        .top_0()
        .left_0()
    }

    /// Footer switcher of the full sidebar (next to the settings gear). The rail uses
    /// [`Self::space_rail`], the horizontal layout [`Self::space_toolbar_button`].
    pub(super) fn space_switcher(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.rail_shown {
            return None;
        }
        let spaces = app::settings(cx).spaces.clone();
        let active = self.indicated_space(cx);
        let strip_handle = with_state(cx.entity_id(), |s| s.strip.clone());
        let buttons: Vec<Stateful<Div>> =
            spaces.iter().enumerate().map(|(i, sp)| self.space_button(i, sp, sp.id == active, c, cx)).collect();
        let right = self.sidebar_swipe_right(cx);
        let strip = div()
            .id("space-strip")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .overflow_x_scroll()
            .track_scroll(&strip_handle)
            .children(buttons);
        Some(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(2.))
                .pl(px(4.))
                .child(self.swipe_probe(right, cx))
                .child(strip)
                .child(self.plus_button(c, cx))
                .children(self.space_popover(HostKind::Sidebar, c, cx))
                .into_any_element(),
        )
    }

    /// Right edge (px) of the sidebar for the swipe gesture.
    fn sidebar_swipe_right(&self, cx: &Context<Self>) -> f32 {
        if self.sidebar_collapsed {
            RAIL_W
        } else {
            f32::from(app::settings(cx).appearance.sidebar_width).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
        }
    }

    /// Collapsed rail: one button showing the active space; it opens the list of spaces.
    pub(super) fn space_rail(&mut self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let spaces = app::settings(cx).spaces.clone();
        let active = self.indicated_space(cx);
        let i = spaces.iter().position(|s| s.id == active).unwrap_or(0);
        let sp = spaces.get(i)?;
        let glyph = crate::space_ops::glyph(sp);
        let key = "space:rail";
        let hv = anim::value("space:rail:h", f32::from(anim::is_hovered(key)), 0.0, Category::Hover);
        let fg = c.text2.blend(c.text.opacity(hv));
        let el = div()
            .id("space-rail")
            .w(px(36.))
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(BTN_RADIUS))
            .bg(c.row_hover.opacity(hv))
            .text_color(fg)
            .text_size(px(c.size))
            .font_weight(FontWeight::MEDIUM)
            .tooltip(crate::tooltip::tooltip(format!("{}  Spaces", sp.name)))
            .child(crate::space_ops::mark(&glyph, 16.0, fg));
        let button = focusable(el, c, act(cx, |this, window, cx| this.open_space_list(HostKind::Rail, window, cx)))
            .on_hover(move |h: &bool, window, _| {
                anim::set_hover(key, *h);
                window.refresh();
            });
        Some(
            div()
                .relative()
                .w(px(RAIL_W))
                .h(px(32.))
                .flex_none()
                .flex()
                .justify_center()
                .child(self.swipe_probe(RAIL_W, cx))
                .child(button)
                .children(self.space_popover(HostKind::Rail, c, cx))
                .into_any_element(),
        )
    }

    /// Horizontal layout: compact button (icon and name) in the toolbar; it opens the list.
    pub(super) fn space_toolbar_button(&self, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let spaces = app::settings(cx).spaces.clone();
        let active = self.indicated_space(cx);
        let sp = spaces.iter().find(|s| s.id == active).or(spaces.first())?;
        let glyph = crate::space_ops::glyph(sp);
        let key = "space:toolbar";
        let hv = anim::value("space:toolbar:h", f32::from(anim::is_hovered(key)), 0.0, Category::Hover);
        let fg = c.text2.blend(c.text.opacity(hv));
        let el = div()
            .id("space-toolbar")
            .h(px(BTN + 2.0))
            .max_w(px(140.))
            .flex_none()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(BTN_RADIUS))
            .bg(c.st.hover.opacity(hv))
            .text_color(fg)
            .text_size(px(c.size))
            .tooltip(crate::tooltip::tooltip("Spaces  Alt+1 to 9"))
            .child(div().font_weight(FontWeight::MEDIUM).child(crate::space_ops::mark(&glyph, 16.0, fg)))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(SharedString::from(sp.name.clone())));
        let button = focusable(el, c, act(cx, |this, window, cx| this.open_space_list(HostKind::Toolbar, window, cx)))
            .on_hover(move |h: &bool, window, _| {
                anim::set_hover(key, *h);
                window.refresh();
            });
        Some(div().relative().flex_none().child(button).children(self.space_popover(HostKind::Toolbar, c, cx)).into_any_element())
    }

    /// The shell's tabs while a space switch plays: `(leaving, ms into that leg, dir)`; the old
    /// tabs leave until the model switches, then the new ones come in.
    pub(in crate::browser_window) fn space_list_motion(&self, cx: &Context<Self>) -> Option<(bool, f32, f32)> {
        with_state(cx.entity_id(), |s| {
            let a = s.anim.as_ref()?;
            let now = Instant::now();
            Some(match a.committed {
                None => (true, now.saturating_duration_since(a.start).as_secs_f32() * 1000.0, a.dir),
                Some(at) => {
                    let ms = now.saturating_duration_since(at).as_secs_f32() * 1000.0;
                    if a.list_in.is_zero() || ms >= a.list_in.as_secs_f32() * 1000.0 {
                        return None;
                    }
                    (false, ms, a.dir)
                }
            })
        })
    }

    /// Render hook (chrome.rs): slide and fade of the tab list while a space switch plays.
    pub(super) fn space_slide<E: Styled>(&self, el: E, cx: &Context<Self>) -> E {
        let Some((dx, op)) = with_state(cx.entity_id(), |s| {
            let a = s.anim.as_ref()?;
            let now = Instant::now();
            Some(match a.committed {
                None => {
                    let p = if a.out.is_zero() { 1.0 } else { now.duration_since(a.start).as_secs_f32() / a.out.as_secs_f32() };
                    let p = ease(p);
                    (-a.dir * p, 1.0 - p)
                }
                Some(at) => {
                    let p = if a.inn.is_zero() { 1.0 } else { now.duration_since(at).as_secs_f32() / a.inn.as_secs_f32() };
                    let p = ease(p);
                    (a.dir * (1.0 - p), p)
                }
            })
        }) else {
            return el;
        };
        let travel = crate::motion::config(cx).travel(SLIDE_PX);
        el.relative().left(px(dx * travel)).opacity(op)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swipe_fires_once_per_gesture() {
        let mut s = Swipe::default();
        let t0 = Instant::now();
        let mut fired = Vec::new();
        for i in 0..20u64 {
            if let Some(d) = s.feed(-12.0, t0 + Duration::from_millis(i * 16)) {
                fired.push(d);
            }
        }
        assert_eq!(fired, vec![1]);
        // A new gesture after a pause fires again, in the other direction.
        let later = t0 + Duration::from_millis(2000);
        assert_eq!(s.feed(30.0, later), None);
        assert_eq!(s.feed(30.0, later + Duration::from_millis(16)), Some(-1));
    }

    #[test]
    fn tint_crossfade_endpoints_and_fade_in() {
        let none = FrameTint::default();
        let red = FrameTint { colors: vec!["#FF0000".into()], angle: 90, intensity: 80 };
        assert_eq!(lerp_tint(&none, &red, 1.0), red);
        assert_eq!(lerp_tint(&none, &red, 0.0), none);
        let mid = lerp_tint(&none, &red, 0.5);
        assert_eq!(mid.colors, red.colors);
        assert_eq!(mid.intensity, 40);
        // Shortest way round the dial (90 -> 180 passes 135).
        let blue = FrameTint { colors: vec!["#0000FF".into()], angle: 180, intensity: 80 };
        let m = lerp_tint(&red, &blue, 0.5);
        assert_eq!(m.colors, vec!["#800080".to_owned()]);
        assert_eq!(m.angle, 135);
    }

}

#[cfg(feature = "ui-test-hooks")]
impl BrowserWindow {
    /// Test dump: the space switch in flight, if any (`out` = fade-out leg, `in` = fade-in and
    /// page turn after the model switched), ms since it began, and the target space.
    pub(in crate::browser_window) fn space_anim_test_state(&self, eid: gpui::EntityId) -> serde_json::Value {
        with_state(eid, |s| match s.anim.as_ref() {
            None => serde_json::Value::Null,
            Some(a) => serde_json::json!({
                "to": a.to,
                "phase": if a.committed.is_some() { "in" } else { "out" },
                "elapsed_ms": a.start.elapsed().as_secs_f32() * 1000.0,
                "out_ms": a.out.as_secs_f32() * 1000.0,
                "in_ms": a.inn.as_secs_f32() * 1000.0,
                "list_in_ms": a.list_in.as_secs_f32() * 1000.0,
            }),
        })
    }
}
