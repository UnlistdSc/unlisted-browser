//! Task manager view: process table, totals, tab list and actions.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Task, Window, WindowControlArea, WindowId, div, prelude::*,
    px,
};
use veil_core::tabs::{Lifecycle, TabId};

use super::model::{
    ProcRow, ProcessKind, SortKey, Totals, cpu_percent, descendants, format_cpu, format_mb, parse_kind, sort_rows, totals,
};
use super::sys;
use crate::app::AppState;
use crate::platform;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, error_text, heading, interactive, note, tnum};
use crate::theme::{ThemeExt, font_family};

const SAMPLE_EVERY: Duration = Duration::from_secs(2);

struct TabRow {
    window: WindowId,
    tab: TabId,
    title: String,
    state: &'static str,
    can_suspend: bool,
}

struct WindowTabs {
    label: String,
    tabs: Vec<TabRow>,
}

fn lifecycle_text(l: Lifecycle) -> &'static str {
    match l {
        Lifecycle::Unloaded => "Not loaded",
        Lifecycle::Loading => "Loading",
        Lifecycle::Active => "Active",
        Lifecycle::Background => "In background",
        Lifecycle::Frozen => "Frozen",
        Lifecycle::Discarded => "Suspended",
        Lifecycle::Crashed => "Crashed",
        Lifecycle::Closed => "Closing",
    }
}

pub(super) struct TaskManagerView {
    focus: FocusHandle,
    own_pid: u32,
    logical_cpus: usize,
    prev: HashMap<u32, (u64, u64)>,
    kinds: HashMap<(u32, u64), ProcessKind>,
    last_sample: Option<Instant>,
    rows: Vec<ProcRow>,
    windows: Vec<WindowTabs>,
    sort: SortKey,
    descending: bool,
    confirm_end: Option<(u32, u64)>,
    message: Option<(String, bool)>,
    _sampler: Task<()>,
}

impl TaskManagerView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        // Samples only while this view exists; the task is dropped with the window.
        let sampler = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(SAMPLE_EVERY).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if sys::is_visible(platform::hwnd_of(window)) {
                        this.refresh(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            focus,
            own_pid: std::process::id(),
            logical_cpus: std::thread::available_parallelism().map_or(1, usize::from),
            prev: HashMap::new(),
            kinds: HashMap::new(),
            last_sample: None,
            rows: Vec::new(),
            windows: Vec::new(),
            sort: SortKey::Private,
            descending: true,
            confirm_end: None,
            message: None,
            _sampler: sampler,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.sample_processes();
        self.collect_tabs(cx);
        cx.notify();
    }

    fn sample_processes(&mut self) {
        let procs = sys::processes();
        let ids = descendants(self.own_pid, &procs);
        let now = Instant::now();
        let elapsed = self.last_sample.map(|t| now.duration_since(t));
        let mut next_prev = HashMap::new();
        let mut rows = Vec::with_capacity(ids.len());
        for pid in ids {
            let Some(info) = sys::query(pid, false) else { continue };
            let kind = self
                .kinds
                .entry((pid, info.start))
                .or_insert_with(|| {
                    if pid == self.own_pid {
                        ProcessKind::Browser
                    } else {
                        parse_kind(sys::query(pid, true).and_then(|i| i.command_line).as_deref())
                    }
                })
                .clone();
            let cpu = self
                .prev
                .get(&pid)
                .filter(|(start, _)| *start == info.start)
                .and_then(|(_, before)| elapsed.and_then(|e| cpu_percent(*before, info.cpu_100ns, e, self.logical_cpus)));
            next_prev.insert(pid, (info.start, info.cpu_100ns));
            rows.push(ProcRow { pid, start: info.start, kind, private_bytes: info.private_bytes, working_set: info.working_set, cpu });
        }
        self.kinds.retain(|(pid, start), _| rows.iter().any(|r| r.pid == *pid && r.start == *start));
        self.prev = next_prev;
        self.last_sample = Some(now);
        sort_rows(&mut rows, self.sort, self.descending);
        self.rows = rows;
    }

    fn collect_tabs(&mut self, cx: &App) {
        let handles = cx.global::<AppState>().windows.clone();
        let mut out = Vec::new();
        let (mut normal, mut private) = (0, 0);
        for h in handles {
            let Ok(bw) = h.read(cx) else { continue };
            if bw.is_closing() {
                continue;
            }
            let is_private = bw.is_private();
            let label = if is_private {
                private += 1;
                format!("Private window {private}")
            } else {
                normal += 1;
                format!("Window {normal}")
            };
            let model = bw.tab_model();
            let tabs = model
                .tabs()
                .iter()
                .map(|t| TabRow {
                    window: h.window_id(),
                    tab: t.id,
                    title: if is_private {
                        "Private tab".into()
                    } else if t.title.trim().is_empty() {
                        if t.is_new_tab_page() { "New Tab".into() } else { t.url.clone() }
                    } else {
                        t.title.clone()
                    },
                    state: lifecycle_text(t.lifecycle),
                    can_suspend: model.can_discard(t.id),
                })
                .collect();
            out.push(WindowTabs { label, tabs });
        }
        self.windows = out;
    }

    // ---- actions ---------------------------------------------------------------

    fn suspend(&mut self, window: WindowId, tab: TabId, cx: &mut Context<Self>) {
        suspend_tab(cx, window, tab);
        self.refresh(cx);
    }

    fn suspend_all(&mut self, cx: &mut Context<Self>) {
        let todo: Vec<(WindowId, TabId)> =
            self.windows.iter().flat_map(|w| w.tabs.iter().filter(|t| t.can_suspend).map(|t| (t.window, t.tab))).collect();
        let n = todo.len();
        for (w, t) in todo {
            suspend_tab(cx, w, t);
        }
        self.message = Some((if n == 0 { "No tabs can be suspended right now.".into() } else { format!("Suspended {n} tab(s).") }, false));
        self.refresh(cx);
    }

    /// Ends a renderer process after re-checking that it is still the same
    /// renderer in our own process tree.
    fn end_process(&mut self, pid: u32, start: u64, cx: &mut Context<Self>) {
        self.confirm_end = None;
        let in_tree = descendants(self.own_pid, &sys::processes()).contains(&pid);
        let is_renderer = in_tree
            && sys::query(pid, true).is_some_and(|i| i.start == start && parse_kind(i.command_line.as_deref()).can_end());
        self.message = Some(if !is_renderer {
            ("That process is no longer an Unlisted renderer.".into(), true)
        } else {
            match sys::terminate(pid, start) {
                Ok(()) => ("Process ended.".into(), false),
                Err(e) => (e, true),
            }
        });
        self.refresh(cx);
    }

    fn act(cx: &Context<Self>, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> Act {
        let this = cx.entity().downgrade();
        Rc::new(move |_window, app| {
            this.update(app, |s, cx| f(s, cx)).ok();
        })
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "w" if m.control && !m.alt && !m.shift => window.remove_window(),
            "tab" if !m.control && !m.alt => {
                if m.shift {
                    window.focus_prev();
                } else {
                    window.focus_next();
                }
            }
            "escape" if self.confirm_end.is_some() => {
                self.confirm_end = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---- rendering -------------------------------------------------------------

    fn caption(id: &'static str, glyph: &'static str, area: WindowControlArea, p: &Pal) -> impl IntoElement {
        let close = area == WindowControlArea::Close;
        let (elevated, danger, text) = (p.st.hover, p.danger, p.text);
        div()
            .id(id)
            .w(px(46.))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .group(id)
            .hover(move |s| if close { s.bg(danger) } else { s.bg(elevated) })
            .occlude()
            .window_control_area(area)
            .child(crate::assets::icon(glyph, 14., p.text2).group_hover(id, move |s| s.text_color(text)))
    }

    fn titlebar(window: &Window, p: &Pal) -> impl IntoElement {
        div()
            .h(px(32.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .bg(p.sidebar)
            .child(div().pl(px(12.)).pr(px(8.)).text_color(p.text2).child("Task Manager"))
            .child(div().id("drag").h_full().flex_1().occlude().window_control_area(WindowControlArea::Drag))
            .child(Self::caption("min", "win-min", WindowControlArea::Min, p))
            .child(Self::caption("max", if window.is_maximized() { "win-restore" } else { "win-max" }, WindowControlArea::Max, p))
            .child(Self::caption("close", "win-close", WindowControlArea::Close, p))
    }

    fn header_cell(&self, id: &'static str, label: &str, key: SortKey, width: Option<f32>, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let active = self.sort == key;
        let arrow = if !active { "" } else if self.descending { " \u{25BE}" } else { " \u{25B4}" };
        let mut el = div()
            .id(id)
            .h(px(24.))
            .px(px(6.))
            .flex()
            .items_center()
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active { p.text } else { p.text3 })
            .child(SharedString::from(format!("{label}{arrow}")));
        el = match width {
            Some(w) => el.w(px(w)).flex_none().justify_end(),
            None => el.flex_1(),
        };
        let act = Self::act(cx, move |this, cx| {
            if this.sort == key {
                this.descending = !this.descending;
            } else {
                this.sort = key;
                this.descending = key.default_descending();
            }
            sort_rows(&mut this.rows, this.sort, this.descending);
            cx.notify();
        });
        interactive(el, true, p, act).into_any_element()
    }

    fn process_row(&self, r: &ProcRow, p: &Pal, cx: &mut Context<Self>) -> Div {
        let (pid, start) = (r.pid, r.start);
        let hover = p.st.hover;
        let end = r.kind.can_end().then(|| {
            let act = Self::act(cx, move |this, cx| {
                this.confirm_end = Some((pid, start));
                this.message = None;
                cx.notify();
            });
            button(("end-process", pid as usize), "End process", ButtonKind::Normal, true, p, act)
        });
        div()
            .flex()
            .items_center()
            .min_h(px(36.))
            .px(px(10.))
            .border_t_1()
            .border_color(p.border)
            .hover(move |s| s.bg(hover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(8.))
                    .child(div().truncate().text_color(p.text).child(SharedString::from(r.kind.label())))
                    .child(tnum(div().text_color(p.text3).child(SharedString::from(format!("PID {}", r.pid))))),
            )
            .child(num_cell(format_mb(r.private_bytes), 110., p))
            .child(num_cell(format_mb(r.working_set), 110., p))
            .child(num_cell(format_cpu(r.cpu), 80., p))
            .child(div().w(px(104.)).flex_none().flex().justify_end().children(end))
    }

    fn processes_section(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let t: Totals = totals(&self.rows);
        let rows: Vec<Div> = self.rows.iter().map(|r| self.process_row(r, p, cx)).collect();
        let mut col = div().flex().flex_col().gap(px(8.)).child(heading("Processes", p));
        if let Some((pid, start)) = self.confirm_end {
            let run = Self::act(cx, move |this, cx| this.end_process(pid, start, cx));
            let cancel = Self::act(cx, |this, cx| {
                this.confirm_end = None;
                cx.notify();
            });
            col = col.child(bar(
                p,
                "End this renderer process? Tabs that use it will show a crash page, and other tabs may share it.",
                "End process",
                run,
                cancel,
            ));
        }
        col.child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(10.))
                        .py(px(6.))
                        .child(self.header_cell("h-name", "Process", SortKey::Name, None, p, cx))
                        .child(self.header_cell("h-private", "Private memory", SortKey::Private, Some(110.), p, cx))
                        .child(self.header_cell("h-ws", "Working set", SortKey::WorkingSet, Some(110.), p, cx))
                        .child(self.header_cell("h-cpu", "CPU (est.)", SortKey::Cpu, Some(80.), p, cx))
                        .child(div().w(px(104.)).flex_none()),
                )
                .children(rows)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .min_h(px(38.))
                        .px(px(10.))
                        .border_t_1()
                        .border_color(p.border)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tnum(div().flex_1().text_color(p.text).child(SharedString::from(format!("Total ({} processes)", t.processes)))))
                        .child(num_cell(format_mb(t.private_bytes), 110., p))
                        .child(num_cell(format_mb(t.working_set), 110., p))
                        .child(num_cell(format_cpu(Some(t.cpu)), 80., p))
                        .child(div().w(px(104.)).flex_none()),
                ),
        )
        .child(note(
            "Private memory is memory only that process uses (same measure as scripts/measure.ps1). Working set is physical memory currently resident and includes shared pages, so it overlaps between processes. CPU is an estimate: the share of total CPU capacity over the last 2 seconds. Only renderer processes can be ended.",
            p,
        ))
    }

    fn tabs_section(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let suspend_all = Self::act(cx, |this, cx| this.suspend_all(cx));
        let any = self.windows.iter().any(|w| w.tabs.iter().any(|t| t.can_suspend));
        let mut col = div().flex().flex_col().gap(px(8.)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(heading("Tabs", p))
                .child(button("suspend-all", "Suspend inactive tabs", ButtonKind::Normal, any, p, suspend_all)),
        );
        let mut n = 0usize;
        let hover = p.st.hover;
        for w in &self.windows {
            let rows: Vec<Div> = w
                .tabs
                .iter()
                .map(|t| {
                    n += 1;
                    let (win, tab) = (t.window, t.tab);
                    let act = Self::act(cx, move |this, cx| this.suspend(win, tab, cx));
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .min_h(px(32.))
                        .px(px(6.))
                        .hover(move |s| s.bg(hover))
                        .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(SharedString::from(t.title.clone())))
                        .child(div().w(px(110.)).flex_none().text_color(p.text2).child(t.state))
                        .child(div().w(px(150.)).flex_none().text_color(p.text3).child("Shared renderer process"))
                        .child(div().w(px(80.)).flex_none().flex().justify_end().child(button(
                            ("suspend", n),
                            "Suspend",
                            ButtonKind::Normal,
                            t.can_suspend,
                            p,
                            act,
                        )))
                })
                .collect();
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().px(px(6.)).py(px(6.)).child(heading(SharedString::from(w.label.clone()), p)))
                    .children(rows),
            );
        }
        col.child(note(
            "Memory is not shown per tab: the engine does not report which renderer process hosts a tab, and tabs can share a process. The active and loading tabs cannot be suspended.",
            p,
        ))
    }
}

fn suspend_tab(cx: &mut App, window: WindowId, tab: TabId) {
    let handle = cx.global::<AppState>().windows.iter().copied().find(|h| h.window_id() == window);
    if let Some(h) = handle {
        let _ = h.update(cx, |bw, window, cx| bw.discard_tab(tab, window, cx));
    }
}

fn num_cell(text: String, width: f32, p: &Pal) -> Div {
    tnum(div().w(px(width)).flex_none().flex().justify_end().px(px(6.)).text_color(p.text).child(SharedString::from(text)))
}

fn bar(p: &Pal, message: &str, label: &str, run: Act, cancel: Act) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .py(px(8.))
        .border_y_1()
        .border_color(p.border)
        .child(div().min_w_0().text_color(p.text).child(SharedString::from(message.to_owned())))
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(8.))
                .child(button("bar-cancel", "Cancel", ButtonKind::Normal, true, p, cancel))
                .child(button("bar-run", label, ButtonKind::Danger, true, p, run)),
        )
}

impl Render for TaskManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = Pal::new(&theme);
        let processes = self.processes_section(&p, cx);
        let tabs = self.tabs_section(&p, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.surface)
            .text_color(p.text)
            .font_family(font_family(&theme.typography.ui_font, false))
            .text_size(px(p.size))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .child(Self::titlebar(window, &p))
            .child(
                div().id("tm-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(24.))
                        .w_full()
                        .max_w(px(840.))
                        .mx_auto()
                        .p(px(16.))
                        .when_some(self.message.clone(), |d, (text, is_err)| {
                            d.child(if is_err { error_text(text, &p) } else { note(text, &p) })
                        })
                        .child(processes)
                        .child(tabs),
                ),
            )
    }
}
