//! Popovers of the spaces UI: the context / list menu, the editor (create and edit) and the
//! delete confirmation. They share one slot per window ([`super::SpacesState::pop`]), render
//! next to whichever switcher is on screen and use the popup occluder, so the page below is
//! clipped and takes no input while one is open.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Corner, Entity, FocusHandle, Point, Subscription, anchored, deferred, point};
use veil_core::settings::{FrameTint, SpaceDef};

use super::super::*;
use super::{BTN, with_state};
use crate::browser_window::overlays::{self, Surface, TRIG_SPACES};
use crate::browser_window::shell::overlay::{Geometry, Kind as OverlayKind, OpenSpec, Rect};
use crate::onboarding::{TintPicker, TintTarget};
use crate::settings_window::settings::controls::{ButtonKind, Pal, button, interactive, toggle};
use crate::text_input::{TextInput, TextInputEvent};

const WIDTH: f32 = 316.0;
const MENU_W: f32 = 216.0;

/// Which switcher shows the popover.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::browser_window) enum HostKind {
    Sidebar,
    Rail,
    Toolbar,
}

#[derive(Clone)]
pub(in super::super) struct Entry {
    glyph: String,
    label: String,
    hint: String,
    cmd: Cmd,
    enabled: bool,
    sep_before: bool,
    current: bool,
    /// A space with its own theme or tint: its frame colour and accent, shown in the list
    /// (redesign PRD phase 4: the per-space theme is visible in the selector).
    swatch: Option<(gpui::Hsla, gpui::Hsla)>,
}

pub(in super::super) struct Editor {
    id: Option<u32>,
    draft: Rc<RefCell<SpaceDef>>,
    name: Entity<TextInput>,
    picker: Entity<TintPicker>,
    themes: Vec<String>,
    theme_open: bool,
    _subs: Vec<Subscription>,
}

pub(in super::super) enum Kind {
    Menu { items: Vec<Entry>, selected: Option<usize> },
    Editor(Editor),
    Confirm(u32),
}

pub(in super::super) struct Pop {
    kind: Kind,
    host: HostKind,
    /// Window position for a context menu; `None` = anchored to the switcher.
    at: Option<Point<Pixels>>,
    focus: FocusHandle,
    needs_focus: bool,
    generation: u64,
    frames: u32,
    rendered: bool,
}

impl Pop {
    pub(super) fn is_editor(&self) -> bool {
        matches!(self.kind, Kind::Editor(_))
    }
}

/// What the window previews while the editor is open: (edited space or `None` when creating,
/// draft tint, draft theme).
pub(super) fn preview(eid: gpui::EntityId) -> Option<(Option<u32>, Option<FrameTint>, Option<String>)> {
    with_state(eid, |s| match s.pop.as_ref().map(|p| &p.kind) {
        Some(Kind::Editor(e)) => {
            let d = e.draft.borrow();
            Some((e.id, d.tint.clone(), d.theme.clone()))
        }
        _ => None,
    })
}

enum View {
    Menu { items: Vec<Entry>, selected: Option<usize> },
    Editor { id: Option<u32>, draft: SpaceDef, name: Entity<TextInput>, picker: Entity<TintPicker>, themes: Vec<String>, theme_open: bool },
    Confirm(u32),
}

impl BrowserWindow {
    fn space_host(&self, cx: &App) -> Option<HostKind> {
        // The Renaissance shell hosts the popover under its header button (the top of the window).
        if crate::browser_window::shell::enabled() {
            return Some(HostKind::Toolbar);
        }
        match app::settings(cx).layout.classic() {
            Layout::Vertical | Layout::Single => Some(if self.rail_shown { HostKind::Rail } else { HostKind::Sidebar }),
            Layout::Horizontal => Some(HostKind::Toolbar),
            Layout::Zen => None,
        }
    }

    fn set_space_pop(&mut self, kind: Kind, host: HostKind, at: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popup(window, cx, false);
        let focus = cx.focus_handle();
        with_state(cx.entity_id(), |s| {
            s.pop = Some(Pop {
                kind,
                host,
                at,
                focus,
                needs_focus: true,
                generation: chrome::next_anim_id(),
                frames: 0,
                rendered: false,
            });
        });
        // One entry for the slot: switching list -> editor keeps it, opening it fresh creates it.
        if !self.overlay_is_open(Surface::Spaces) {
            let (x, y) = at.map_or((0.0, 0.0), |p| (f32::from(p.x), f32::from(p.y)));
            let spec = OpenSpec::new(OverlayKind::Popover, Geometry::Fixed(Rect::new(x, y, 0.0, 0.0))).trigger(TRIG_SPACES, None);
            self.open_overlay(Surface::Spaces, spec, window, cx);
        }
        cx.notify();
    }

    /// Drop the popover payload (called by the overlay stack's teardown).
    pub(in crate::browser_window) fn space_pop_clear(&self, cx: &Context<Self>) {
        with_state(cx.entity_id(), |s| s.pop = None);
    }

    /// Closes the popover (a cancelled editor reverts its preview).
    pub(super) fn close_space_pop(&mut self, window: &mut Window, cx: &mut Context<Self>, refocus: bool) {
        let had = with_state(cx.entity_id(), |s| s.pop.take()).is_some();
        if !had {
            return;
        }
        // The stack closes the entry (and restores focus when asked); the slot is already empty.
        self.close_surface(Surface::Spaces, refocus, window, cx);
        if !refocus {
            window.focus(&self.focus_handle);
        }
        cx.notify();
    }

    // ---- openers ---------------------------------------------------------------------------

    /// The list of spaces as a menu (rail and toolbar buttons). A second click closes it.
    pub(in crate::browser_window) fn open_space_list(&mut self, host: HostKind, window: &mut Window, cx: &mut Context<Self>) {
        if with_state(cx.entity_id(), |s| s.pop.is_some()) {
            self.close_space_pop(window, cx, false);
            return;
        }
        let spaces = app::settings(cx).spaces.clone();
        let active = self.indicated_space(cx);
        let global = cx.theme().clone();
        let mut items: Vec<Entry> = Vec::with_capacity(spaces.len() + 2);
        for (i, sp) in spaces.iter().enumerate() {
            let swatch = (sp.theme.is_some() || sp.tint.is_some()).then(|| {
                let look = self.steady_look(sp.id, &global, cx);
                let base = crate::theme::hsla(look.theme.palette.window_bg);
                let text = crate::theme::hsla(look.theme.palette.text);
                let frame = crate::tint::TintSpec::new(&look.tint, base, text).map_or(base, |s| s.average());
                (frame, crate::theme::hsla(look.theme.palette.accent))
            });
            items.push(Entry {
                glyph: crate::space_ops::glyph(sp),
                label: sp.name.clone(),
                hint: if i < 9 { format!("Alt+{}", i + 1) } else { String::new() },
                cmd: Cmd::SelectSpace(i),
                enabled: true,
                sep_before: false,
                current: sp.id == active,
                swatch,
            });
        }
        items.push(Entry { glyph: String::new(), label: "New space".into(), hint: String::new(), cmd: Cmd::NewSpace, enabled: true, sep_before: true, current: false, swatch: None });
        items.push(Entry { glyph: String::new(), label: "Edit this space".into(), hint: String::new(), cmd: Cmd::EditSpace(active), enabled: true, sep_before: false, current: false, swatch: None });
        let selected = items.iter().position(|i| i.current);
        self.set_space_pop(Kind::Menu { items, selected }, host, None, window, cx);
    }

    /// Right click on a space icon: edit, delete, move.
    pub(super) fn open_space_context(&mut self, id: u32, pos: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.space_host(cx) else { return };
        let spaces = app::settings(cx).spaces.clone();
        let Some(i) = spaces.iter().position(|s| s.id == id) else { return };
        let e = |label: &str, cmd: Cmd, enabled: bool, sep_before: bool| Entry {
            glyph: String::new(),
            label: label.into(),
            hint: String::new(),
            cmd,
            enabled,
            sep_before,
            current: false,
            swatch: None,
        };
        let items = vec![
            e("Edit", Cmd::EditSpace(id), true, false),
            e("Move left", Cmd::MoveSpace(id, false), i > 0, false),
            e("Move right", Cmd::MoveSpace(id, true), i + 1 < spaces.len(), false),
            e("Delete", Cmd::DeleteSpace(id), spaces.len() > 1, true),
        ];
        self.set_space_pop(Kind::Menu { items, selected: None }, host, Some(pos), window, cx);
    }

    pub(super) fn open_space_confirm(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.space_host(cx) else { return };
        if app::settings(cx).spaces.len() < 2 || self.space_index(id, cx).is_none() {
            return;
        }
        self.set_space_pop(Kind::Confirm(id), host, None, window, cx);
    }

    /// Editor for a new space (`None`) or an existing one.
    pub(super) fn open_space_editor(&mut self, id: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let (existing, count) = {
            let s = app::settings(cx);
            (id.and_then(|i| s.spaces.iter().find(|x| x.id == i).cloned()), s.spaces.len())
        };
        if id.is_some() && existing.is_none() {
            return;
        }
        let Some(host) = self.space_host(cx) else {
            // No switcher on screen (Zen layout): a new space is created with defaults.
            if id.is_none() {
                let new = crate::space_ops::create_space(cx, &format!("Space {}", count + 1), "", None, None);
                self.switch_space(new, window, cx);
            }
            return;
        };
        let draft = existing.unwrap_or_else(|| SpaceDef {
            id: 0,
            name: format!("Space {}", count + 1),
            icon: String::new(),
            tint: None,
            theme: None,
        });
        let mut themes: Vec<String> = veil_design::presets().into_iter().map(|t| t.name).collect();
        for t in app::list_custom_themes(cx) {
            if !themes.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) {
                themes.push(t.name);
            }
        }
        let name_text = draft.name.clone();
        let name = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_placeholder("Name", cx);
            i.set_text(&name_text, cx);
            i.set_select_all_on_focus(true);
            i
        });
        let draft = Rc::new(RefCell::new(draft));
        let target = {
            let d = draft.clone();
            let d2 = draft.clone();
            TintTarget::new(
                Rc::new(move |_| d.borrow().tint.clone().unwrap_or_default()),
                Rc::new(move |cx: &mut App, f: &dyn Fn(&mut FrameTint)| {
                    f(d2.borrow_mut().tint.get_or_insert_with(FrameTint::default));
                    cx.refresh_windows();
                }),
            )
        };
        let picker = cx.new(|cx| TintPicker::with_target(false, target, cx));
        let d = draft.clone();
        let subs = vec![cx.subscribe_in(&name, window, move |this, _, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Changed(t) => {
                d.borrow_mut().name = t.clone();
                cx.notify();
            }
            TextInputEvent::Submitted(_) => this.save_space_editor(window, cx),
            TextInputEvent::Cancelled => this.close_space_pop(window, cx, true),
            _ => {}
        })];
        let editor = Editor { id, draft, name, picker, themes, theme_open: false, _subs: subs };
        self.set_space_pop(Kind::Editor(editor), host, None, window, cx);
    }

    fn save_space_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, mut def, name)) = with_state(cx.entity_id(), |s| match s.pop.as_ref().map(|p| &p.kind) {
            Some(Kind::Editor(e)) => Some((e.id, e.draft.borrow().clone(), e.name.clone())),
            _ => None,
        }) else {
            return;
        };
        let text: String = name.read(cx).text().trim().chars().take(SpaceDef::MAX_NAME).collect();
        if text.is_empty() {
            return;
        }
        def.name = text;
        self.close_space_pop(window, cx, true);
        match id {
            Some(id) => {
                def.id = id;
                crate::space_ops::update_space(cx, def);
            }
            None => {
                let new = crate::space_ops::create_space(cx, &def.name, &def.icon, def.tint, def.theme);
                self.switch_space(new, window, cx);
            }
        }
        with_state(cx.entity_id(), |s| s.themes.clear());
    }

    fn with_editor<R>(&self, cx: &Context<Self>, f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
        with_state(cx.entity_id(), |s| match s.pop.as_mut().map(|p| &mut p.kind) {
            Some(Kind::Editor(e)) => Some(f(e)),
            _ => None,
        })
    }

    fn activate_space_entry(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let entry = with_state(cx.entity_id(), |s| match s.pop.as_ref().map(|p| &p.kind) {
            Some(Kind::Menu { items, .. }) => items.get(index).cloned(),
            _ => None,
        });
        let Some(entry) = entry.filter(|e| e.enabled) else { return };
        self.close_space_pop(window, cx, false);
        self.run(entry.cmd, window, cx);
    }

    fn move_space_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        with_state(cx.entity_id(), |s| {
            if let Some(Pop { kind: Kind::Menu { items, selected }, .. }) = s.pop.as_mut() {
                let n = items.len() as isize;
                let mut i = selected.map_or(if delta > 0 { -1 } else { n }, |i| i as isize);
                for _ in 0..n {
                    i = (i + delta).rem_euclid(n);
                    if items[i as usize].enabled {
                        *selected = Some(i as usize);
                        break;
                    }
                }
            }
        });
        cx.notify();
    }

    /// Per-frame: focus a fresh popover and drop one whose switcher is no longer on screen.
    pub(super) fn popover_housekeeping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let eid = cx.entity_id();
        let (stale, focus) = with_state(eid, |s| match s.pop.as_mut() {
            None => (false, None),
            Some(p) => {
                let stale = p.frames >= 2 && !p.rendered;
                p.rendered = false;
                p.frames += 1;
                let focus = p.needs_focus.then(|| {
                    p.needs_focus = false;
                    match &p.kind {
                        Kind::Editor(e) => Err(e.name.clone()),
                        _ => Ok(p.focus.clone()),
                    }
                });
                (stale, focus)
            }
        });
        if stale {
            // The switcher was hidden (compact mode, layout change): nothing to show it on.
            with_state(eid, |s| s.pop = None);
            self.close_surface(Surface::Spaces, false, window, cx);
            return;
        }
        match focus {
            Some(Ok(h)) => window.focus(&h),
            Some(Err(input)) => input.read(cx).focus(window),
            None => {}
        }
    }

    // ---- rendering -------------------------------------------------------------------------

    /// The popover when it belongs to this switcher; mounted inside the switcher element.
    pub(in crate::browser_window) fn space_popover(&self, host: HostKind, c: &Colors, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snap = with_state(cx.entity_id(), |s| {
            let p = s.pop.as_mut().filter(|p| p.host == host)?;
            p.rendered = true;
            let view = match &p.kind {
                Kind::Menu { items, selected } => View::Menu { items: items.clone(), selected: *selected },
                Kind::Editor(e) => View::Editor {
                    id: e.id,
                    draft: e.draft.borrow().clone(),
                    name: e.name.clone(),
                    picker: e.picker.clone(),
                    themes: e.themes.clone(),
                    theme_open: e.theme_open,
                },
                Kind::Confirm(id) => View::Confirm(*id),
            };
            Some((view, p.at, p.focus.clone(), p.generation))
        })?;
        let (view, at, focus, _generation) = snap;
        let weak = cx.entity().downgrade();
        let measure = canvas(move |bounds, _, cx| overlays::report_overlay(&weak, Surface::Spaces, bounds, cx), |_, _, _, _| {})
        .absolute()
        .size_full()
        .top_0()
        .left_0();
        let width = match view {
            View::Menu { .. } => MENU_W,
            _ => WIDTH,
        };
        let max_h = (with_state(cx.entity_id(), |s| s.win_h) - 32.0).max(160.0);
        let body = match view {
            View::Menu { items, selected } => self.menu_view(items, selected, c, cx).into_any_element(),
            View::Editor { id, draft, name, picker, themes, theme_open } => {
                self.editor_view(id, draft, name, picker, themes, theme_open, c, cx).into_any_element()
            }
            View::Confirm(id) => self.confirm_view(id, c, cx).into_any_element(),
        };
        let surface = div()
            .id("space-popover")
            .track_focus(&focus)
            .relative()
            .w(px(width))
            .max_h(px(max_h))
            .map(|d| chrome::float_frame(d, c, MENU_RADIUS + 2.0))
            .text_size(px(c.size))
            .text_color(c.text)
            .occlude()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let menu = with_state(cx.entity_id(), |s| matches!(s.pop.as_ref().map(|p| &p.kind), Some(Kind::Menu { .. })));
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_space_pop(window, cx, true);
                    }
                    "down" if menu => {
                        cx.stop_propagation();
                        this.move_space_selection(1, cx);
                    }
                    "up" if menu => {
                        cx.stop_propagation();
                        this.move_space_selection(-1, cx);
                    }
                    "enter" if menu => {
                        cx.stop_propagation();
                        let sel = with_state(cx.entity_id(), |s| match s.pop.as_ref().map(|p| &p.kind) {
                            Some(Kind::Menu { selected, .. }) => *selected,
                            _ => None,
                        });
                        if let Some(i) = sel {
                            this.activate_space_entry(i, window, cx);
                        }
                    }
                    "enter" if this.with_editor(cx, |_| ()).is_some() => {
                        cx.stop_propagation();
                        this.save_space_editor(window, cx);
                    }
                    _ => {}
                }
            }))
            .child(measure)
            .child(body);
        let corner = match (host, at) {
            (_, Some(_)) => Corner::TopLeft,
            (HostKind::Toolbar, None) => Corner::TopLeft,
            _ => Corner::BottomLeft,
        };
        let mut pop = anchored().anchor(corner).snap_to_window_with_margin(px(8.)).child(surface);
        pop = match (host, at) {
            (_, Some(pos)) => pop.position(pos),
            (HostKind::Toolbar, None) => pop.offset(point(px(0.), px(6.))),
            (HostKind::Rail, None) => pop.offset(point(px(4.), px(-6.))),
            (HostKind::Sidebar, None) => pop.offset(point(px(0.), px(-8.))),
        };
        let anchor_div = match host {
            HostKind::Toolbar => div().absolute().left_0().bottom_0().size_0(),
            _ => div().absolute().left_0().top_0().size_0(),
        };
        Some(anchor_div.child(deferred(pop).with_priority(20)).into_any_element())
    }

    fn menu_view(&self, items: Vec<Entry>, selected: Option<usize>, c: &Colors, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().p(px(MENU_PAD)).gap(px(1.));
        for (i, it) in items.into_iter().enumerate() {
            if it.sep_before {
                list = list.child(div().h(px(1.)).my(px(4.)).mx(px(6.)).bg(c.border));
            }
            let fg = if !it.enabled {
                c.text3
            } else if selected == Some(i) || it.current {
                c.text
            } else {
                c.text2
            };
            let row = div()
                .id(("space-entry", i))
                .h(px(MENU_ROW - 2.0))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(veil_design::radius::PANEL))
                .text_color(fg)
                .when(it.enabled && selected == Some(i), |d| d.bg(c.st.selected))
                .when(it.enabled, |d| {
                    d.cursor_pointer().on_hover(cx.listener(move |_, hovered: &bool, _, cx| {
                        if *hovered {
                            with_state(cx.entity_id(), |s| {
                                if let Some(Pop { kind: Kind::Menu { selected, .. }, .. }) = s.pop.as_mut() {
                                    *selected = Some(i);
                                }
                            });
                            cx.notify();
                        }
                    }))
                })
                .when(it.enabled, |d| d.on_click(cx.listener(move |this, _, window, cx| this.activate_space_entry(i, window, cx))))
                .when(!it.glyph.is_empty(), |d| {
                    d.child(
                        div()
                            .w(px(20.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .child(crate::space_ops::mark(&it.glyph, 16., fg)),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(it.current, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(SharedString::from(it.label.clone())),
                )
                .children(it.swatch.map(|(frame, accent)| {
                    // The space's frame with its accent along the edge.
                    div()
                        .w(px(16.))
                        .h(px(12.))
                        .flex_none()
                        .flex()
                        .justify_end()
                        .rounded(px(veil_design::radius::CONTROL))
                        .border_1()
                        .border_color(c.text3.opacity(0.4))
                        .bg(frame)
                        .overflow_hidden()
                        .child(div().w(px(4.)).h_full().bg(accent))
                }))
                .when(!it.hint.is_empty(), |d| d.child(div().text_color(c.text3).child(SharedString::from(it.hint.clone()))));
            list = list.child(row);
        }
        list
    }

    fn confirm_view(&self, id: u32, c: &Colors, cx: &mut Context<Self>) -> Div {
        let (name, fallback) = {
            let s = app::settings(cx);
            let name = s.spaces.iter().find(|x| x.id == id).map(|x| x.name.clone()).unwrap_or_default();
            let fb = crate::space_ops::fallback_for(&s.spaces, id).map(|f| s.space(f).name.clone()).unwrap_or_default();
            (name, fb)
        };
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let cancel = act(cx, |this, window, cx| this.close_space_pop(window, cx, true));
        let delete = act(cx, move |this, window, cx| {
            this.close_space_pop(window, cx, true);
            cx.defer(move |cx| crate::space_ops::delete_space(cx, id));
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(16.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(format!("Delete \u{201c}{name}\u{201d}?"))))
            .child(div().text_color(c.text2).child(SharedString::from(format!("Its tabs move to \u{201c}{fallback}\u{201d}. No tab is closed."))))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .h(px(32.))
                    .child(button("space-del-cancel", "Cancel", ButtonKind::Normal, true, &p, cancel))
                    .child(button("space-del-ok", "Delete", ButtonKind::Danger, true, &p, delete)),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn editor_view(
        &self,
        id: Option<u32>,
        draft: SpaceDef,
        name: Entity<TextInput>,
        picker: Entity<TintPicker>,
        themes: Vec<String>,
        theme_open: bool,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let _ = id;
        let label = |t: &'static str| div().text_size(px(12.)).text_color(c.text3).child(t);

        // Icon: the initial letter, or one of the space icons (`assets::SPACE_ICONS`).
        let initial = {
            let mut probe = draft.clone();
            probe.icon.clear();
            crate::space_ops::glyph(&probe)
        };
        let cell = |ix: usize, glyph: String, selected: bool, set: String, cx: &mut Context<Self>| {
            let fg = if selected { p.text } else { p.text2 };
            let el = div()
                .id(("space-icon", ix))
                .size(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(veil_design::radius::PANEL))
                .text_size(px(13.0))
                .text_color(fg)
                .when(selected, |d| d.bg(p.st.selected))
                .child(crate::space_ops::mark(&glyph, 16., fg));
            let a = act(cx, move |this, _, cx| {
                this.with_editor(cx, |e| e.draft.borrow_mut().icon = set.clone());
                cx.notify();
            });
            interactive(el, true, &p, a)
        };
        let mut icons = div().flex().flex_wrap().gap(px(2.));
        icons = icons.child(cell(0, initial, !crate::assets::is_space_icon(&draft.icon), String::new(), cx));
        for (i, (name, _)) in crate::assets::SPACE_ICONS.iter().enumerate() {
            icons = icons.child(cell(i + 1, (*name).to_owned(), draft.icon == *name, (*name).to_owned(), cx));
        }

        // Colour: the global one, or the space's own.
        let global_colour = draft.tint.is_none();
        let colour_toggle = act(cx, |this, _, cx| {
            this.with_editor(cx, |e| {
                let mut d = e.draft.borrow_mut();
                d.tint = if d.tint.is_some() { None } else { Some(FrameTint::default()) };
            });
            cx.notify();
            cx.refresh_windows();
        });
        let colour = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(c.text2).child("Use the global colour"))
                    .child(toggle("space-global-colour", global_colour, true, &p, colour_toggle)),
            )
            .when(!global_colour, |d| d.child(picker));

        // Theme override.
        let current = draft.theme.clone();
        let trigger_label = current.clone().unwrap_or_else(|| "Same as browser".to_owned());
        let toggle_list = act(cx, |this, _, cx| {
            this.with_editor(cx, |e| e.theme_open = !e.theme_open);
            cx.notify();
        });
        let trigger = interactive(
            div()
                .id("space-theme")
                .h(px(32.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .rounded(px(p.r_btn))
                .bg(p.elevated)
                .border_1()
                .border_color(p.border)
                .text_color(p.text)
                .child(SharedString::from(trigger_label))
                .child(crate::assets::icon(if theme_open { "up" } else { "down" }, 14.0, p.text3)),
            true,
            &p,
            toggle_list,
        );
        let mut options: Vec<(Option<String>, String)> = vec![(None, "Same as browser".to_owned())];
        options.extend(themes.into_iter().map(|t| (Some(t.clone()), t)));
        let list = div()
            .id("space-theme-list")
            .max_h(px(132.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(p.border)
            .children(options.into_iter().enumerate().map(|(i, (value, text))| {
                let selected = value == current;
                let a = act(cx, move |this, _, cx| {
                    this.with_editor(cx, |e| {
                        e.draft.borrow_mut().theme = value.clone();
                        e.theme_open = false;
                    });
                    cx.notify();
                    cx.refresh_windows();
                });
                interactive(
                    div()
                        .id(("space-theme-opt", i))
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(veil_design::radius::PANEL))
                        .text_color(if selected { p.text } else { p.text2 })
                        .when(selected, |d| d.bg(p.st.selected))
                        .child(SharedString::from(text)),
                    true,
                    &p,
                    a,
                )
            }));
        let theme_block = div().flex().flex_col().gap(px(6.)).child(trigger).when(theme_open, |d| d.child(list));

        let can_save = !draft.name.trim().is_empty();
        let cancel = act(cx, |this, window, cx| this.close_space_pop(window, cx, true));
        let save = act(cx, |this, window, cx| this.save_space_editor(window, cx));
        let _ = BTN;
        div()
            .id("space-editor-scroll")
            .overflow_y_scroll()
            .max_h(px((with_state(cx.entity_id(), |s| s.win_h) - 64.0).max(200.0)))
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(16.))
            .child(div().child(name))
            .child(div().flex().flex_col().gap(px(6.)).child(label("Icon")).child(icons))
            .child(div().flex().flex_col().gap(px(8.)).child(label("Colour")).child(colour))
            .child(div().flex().flex_col().gap(px(6.)).child(label("Theme")).child(theme_block))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .h(px(32.))
                    .flex_none()
                    .child(button("space-cancel", "Cancel", ButtonKind::Normal, true, &p, cancel))
                    .child(button("space-save", "Save", ButtonKind::Primary, can_save, &p, save)),
            )
    }
}
