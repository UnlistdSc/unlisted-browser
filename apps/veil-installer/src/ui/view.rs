//! The installer window: one #161616 pane, a caption line ("Unlisted Setup 0.3.0  1 / 3") and
//! the current screen. Flat, left-aligned, opacity-only transitions (redesign PRD).
//! Screens: Welcome -> (Blocked) -> Working -> Done, or Error.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    Animation, AnimationExt, AnyElement, ClickEvent, Context, Div, ElementId, FocusHandle, FontWeight, IntoElement,
    MouseButton, Render, SharedString, Stateful, Task, TextRun, Window, WindowControlArea, actions, div, font, prelude::*, px,
    relative,
};

use super::{
    assets::{FONT, TITLE_FONT, icon},
    theme::*,
};
use crate::{
    ops::{self, Event, Failure, FailureKind, InstallPlan, Outcome, Phase},
    paths::{self, Env, Existing},
    payload::Package,
    platform,
    update_mode::UpdateArgs,
};

actions!(installer, [FocusNext, FocusPrev, Dismiss]);

pub enum Mode {
    Install { package: Result<Arc<Package>, String>, existing: Option<Existing> },
    Uninstall { dir: PathBuf, version: String },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Screen {
    Welcome,
    /// Unlisted is running from the target folder.
    Blocked,
    Working,
    Done,
    Error,
}

/// Focusable controls, in tab order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Ctl {
    Change,
    Desktop,
    LaunchAfter,
    DeleteData,
    Secondary,
    Primary,
}

impl Ctl {
    const ALL: [Ctl; 6] = [Ctl::Change, Ctl::Desktop, Ctl::LaunchAfter, Ctl::DeleteData, Ctl::Secondary, Ctl::Primary];

    fn id(self) -> &'static str {
        match self {
            Ctl::Change => "change",
            Ctl::Desktop => "desktop",
            Ctl::LaunchAfter => "launch-after",
            Ctl::DeleteData => "delete-data",
            Ctl::Secondary => "secondary",
            Ctl::Primary => "primary",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    Install,
    Uninstall,
    Quit,
    Cancel,
    Retry,
    Back,
    Launch,
}

struct Btn {
    label: &'static str,
    act: Act,
    enabled: bool,
}

const CHANGE_W: f32 = 96.0;

pub struct Installer {
    env: Env,
    mode: Mode,
    screen: Screen,
    /// Bumped on every screen change; keys the enter animation.
    epoch: u64,
    dir: PathBuf,
    desktop: bool,
    launch_after: bool,
    delete_data: bool,
    /// One-line notice on the Welcome screen (e.g. after a cancel).
    notice: Option<&'static str>,
    phase: Phase,
    done: u64,
    total: u64,
    item: String,
    /// Displayed progress (0..1), eased toward the real value every frame.
    shown: f32,
    last_frame: Instant,
    cancel: Arc<AtomicBool>,
    cancelling: bool,
    close_after_cancel: bool,
    outcome: Option<Outcome>,
    failure: Option<Failure>,
    launched: Option<Result<(), String>>,
    focus: HashMap<Ctl, FocusHandle>,
    root_focus: FocusHandle,
    /// Focus rings only after keyboard navigation (focus-visible).
    kbd: bool,
    pending_focus: bool,
    free: Option<u64>,
    fit_cache: RefCell<HashMap<(String, u32), SharedString>>,
    _worker: Option<Task<()>>,
    _picker: Option<Task<()>>,
    /// Update mode (`--update`): no Welcome step, waits for Unlisted to close first.
    update: Option<UpdateArgs>,
    /// True until the worker reports its first install phase (Unlisted still open).
    waiting: bool,
}

impl Installer {
    pub fn new(env: Env, mode: Mode, update: Option<UpdateArgs>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = Ctl::ALL
            .iter()
            .enumerate()
            .map(|(i, &c)| (c, cx.focus_handle().tab_index(i as isize + 1).tab_stop(true)))
            .collect();
        let (dir, desktop) = match &mode {
            Mode::Install { existing: Some(e), .. } => {
                // Keep a desktop shortcut the user had (Unlisted's, or VEIL's when replacing it).
                let mut names = vec![env.shortcut_name()];
                if e.legacy.is_some() {
                    names.push(env.legacy_shortcut_name());
                }
                let desktop = env.desktop_dir().is_some_and(|d| names.iter().any(|n| d.join(n).exists()));
                (e.dir.clone(), desktop)
            }
            Mode::Install { existing: None, .. } => (env.default_install_dir(), true),
            Mode::Uninstall { dir, .. } => (dir.clone(), false),
        };
        let screen = match &mode {
            Mode::Install { package: Err(_), .. } => Screen::Error,
            Mode::Uninstall { dir, .. } if !paths::is_veil_install(dir) => Screen::Error,
            _ => Screen::Welcome,
        };
        let failure = match (&mode, screen) {
            (Mode::Install { package: Err(e), .. }, Screen::Error) => Some(Failure { kind: FailureKind::Damaged, detail: e.clone(), rolled_back: true }),
            (Mode::Uninstall { dir, .. }, Screen::Error) => {
                Some(Failure { kind: FailureKind::InvalidFolder, detail: dir.display().to_string(), rolled_back: true })
            }
            _ => None,
        };

        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| this.update(cx, |this, cx| this.should_close(cx)).unwrap_or(true));

        let free = platform::free_space(&dir);
        let launch_after = update.as_ref().is_none_or(|u| u.launch);
        let mut this = Installer {
            update,
            waiting: false,
            env,
            mode,
            screen,
            epoch: 0,
            dir,
            desktop,
            launch_after,
            delete_data: false,
            notice: None,
            phase: Phase::Verifying,
            done: 0,
            total: 0,
            item: String::new(),
            shown: 0.0,
            last_frame: Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            cancelling: false,
            close_after_cancel: false,
            outcome: None,
            failure,
            launched: None,
            focus,
            root_focus: cx.focus_handle(),
            kbd: false,
            pending_focus: true,
            free,
            fit_cache: RefCell::new(HashMap::new()),
            _worker: None,
            _picker: None,
        };
        // Update mode skips the Welcome step: start at once.
        if this.update.is_some() && this.screen == Screen::Welcome {
            this.start_update(window, cx);
        }
        this
    }

    fn is_install(&self) -> bool {
        matches!(self.mode, Mode::Install { .. })
    }

    fn plan(&self) -> InstallPlan {
        InstallPlan { dir: self.dir.clone(), desktop_shortcut: self.desktop, legacy: self.existing().and_then(|e| e.legacy.clone()) }
    }

    /// Only VEIL (the browser's old name) is installed: this setup moves it to Unlisted.
    fn replaces_veil(&self) -> bool {
        self.existing().is_some_and(Existing::replaces_veil)
    }

    fn package(&self) -> Option<Arc<Package>> {
        match &self.mode {
            Mode::Install { package: Ok(p), .. } => Some(p.clone()),
            _ => None,
        }
    }

    fn existing(&self) -> Option<&Existing> {
        match &self.mode {
            Mode::Install { existing, .. } => existing.as_ref(),
            Mode::Uninstall { .. } => None,
        }
    }

    fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        if self.screen != screen {
            self.screen = screen;
            self.epoch += 1;
            self.pending_focus = true;
        }
        cx.notify();
    }

    // ---- actions -------------------------------------------------------------------------

    fn run(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        match act {
            Act::Install => self.start_install(window, cx),
            Act::Uninstall => self.start_uninstall(window, cx),
            Act::Quit => cx.quit(),
            Act::Cancel => self.request_cancel(cx),
            Act::Retry => match self.screen {
                Screen::Blocked if self.is_install() => self.start_install(window, cx),
                Screen::Blocked => self.start_uninstall(window, cx),
                _ => {
                    self.failure = None;
                    self.go(Screen::Welcome, cx);
                }
            },
            Act::Back => self.go(Screen::Welcome, cx),
            Act::Launch => {
                let r = ops::launch(&self.env, &self.dir).map_err(|e| e.to_string());
                let ok = r.is_ok();
                self.launched = Some(r);
                if ok {
                    cx.quit();
                } else {
                    cx.notify();
                }
            }
        }
    }

    fn start_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pkg) = self.package() else { return };
        let plan = self.plan();
        if let Err(f) = ops::precheck_install(&self.env, &plan, pkg.index.total) {
            self.fail(f, cx);
            return;
        }
        self.notice = None;
        self.begin_work(Phase::Verifying, pkg.footer.len, cx);
        let (tx, rx) = async_channel::unbounded();
        let (env, cancel) = (self.env.clone(), self.cancel.clone());
        let spawned = std::thread::Builder::new()
            .name("veil-setup".into())
            .spawn(move || ops::install(env, pkg, plan, tx, cancel));
        if let Err(e) = spawned {
            self.fail(Failure { kind: FailureKind::Other, detail: e.to_string(), rolled_back: true }, cx);
            return;
        }
        self.listen(rx, window, cx);
    }

    fn start_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(pkg), Some(update)) = (self.package(), self.update.clone()) else { return };
        let plan = self.plan();
        self.notice = None;
        self.begin_work(Phase::Verifying, pkg.footer.len, cx);
        self.waiting = true;
        let (tx, rx) = async_channel::unbounded();
        let (env, cancel) = (self.env.clone(), self.cancel.clone());
        let spawned = std::thread::Builder::new()
            .name("veil-update".into())
            .spawn(move || crate::update_mode::run(env, pkg, plan, update, tx, cancel));
        if let Err(e) = spawned {
            self.waiting = false;
            self.fail(Failure { kind: FailureKind::Other, detail: e.to_string(), rolled_back: true }, cx);
            return;
        }
        self.listen(rx, window, cx);
    }

    fn start_uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(f) = ops::precheck_uninstall(&self.dir) {
            self.fail(f, cx);
            return;
        }
        self.begin_work(Phase::Removing, 1, cx);
        let (tx, rx) = async_channel::unbounded();
        let (env, dir, data) = (self.env.clone(), self.dir.clone(), self.delete_data);
        let spawned = std::thread::Builder::new().name("veil-uninstall".into()).spawn(move || ops::uninstall(env, dir, data, tx));
        if let Err(e) = spawned {
            self.fail(Failure { kind: FailureKind::Other, detail: e.to_string(), rolled_back: true }, cx);
            return;
        }
        self.listen(rx, window, cx);
    }

    fn begin_work(&mut self, phase: Phase, total: u64, cx: &mut Context<Self>) {
        self.cancel = Arc::new(AtomicBool::new(false));
        self.cancelling = false;
        self.phase = phase;
        self.done = 0;
        self.total = total;
        self.item.clear();
        self.shown = 0.0;
        self.last_frame = Instant::now();
        self.go(Screen::Working, cx);
    }

    fn listen(&mut self, rx: async_channel::Receiver<Event>, window: &mut Window, cx: &mut Context<Self>) {
        self._worker = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_event(ev, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    fn fail(&mut self, f: Failure, cx: &mut Context<Self>) {
        let blocked = f.kind == FailureKind::Running;
        self.failure = Some(f);
        self.go(if blocked { Screen::Blocked } else { Screen::Error }, cx);
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Phase(p) => {
                self.waiting = false;
                self.phase = p;
            }
            Event::Progress { done, total, item } => {
                self.done = done;
                self.total = total.max(1);
                self.item = item;
            }
            Event::Finished(o) => {
                self.dir = o.dir.clone();
                self.outcome = Some(o);
                if self.is_install() && self.launch_after {
                    self.launched = Some(ops::launch(&self.env, &self.dir).map_err(|e| e.to_string()));
                    // Update mode: the new Unlisted is up, setup's job is done.
                    if self.update.is_some() && matches!(self.launched, Some(Ok(()))) {
                        cx.quit();
                        return;
                    }
                }
                self.go(Screen::Done, cx);
            }
            Event::Failed(f) => self.fail(f, cx),
            Event::Cancelled => {
                self.waiting = false;
                if self.close_after_cancel || self.update.is_some() {
                    cx.quit();
                    return;
                }
                self.notice = Some("Cancelled. Nothing was changed.");
                self.go(Screen::Welcome, cx);
            }
        }
        cx.notify();
    }

    fn can_cancel(&self) -> bool {
        self.screen == Screen::Working
            && self.is_install()
            && (self.waiting || matches!(self.phase, Phase::Verifying | Phase::Copying))
            && !self.cancelling
    }

    fn request_cancel(&mut self, cx: &mut Context<Self>) {
        if self.can_cancel() {
            self.cancelling = true;
            self.cancel.store(true, Ordering::Relaxed);
            cx.notify();
        }
    }

    /// Window close button / Alt+F4. Never abandons a running install half-way: during the
    /// copy it cancels (rolls back) and closes afterwards; the short final step is waited out.
    fn should_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.screen != Screen::Working {
            cx.defer(|cx| cx.quit());
            return true;
        }
        if self.can_cancel() || self.cancelling {
            self.close_after_cancel = true;
            self.request_cancel(cx);
        }
        false
    }

    fn change_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._picker.is_some() {
            return;
        }
        let owner = platform::hwnd_of(window);
        let initial = self.dir.parent().map(Path::to_path_buf).unwrap_or_else(|| self.dir.clone());
        // The dialog runs its own modal loop; run it from a task so GPUI is not borrowed.
        self._picker = Some(cx.spawn(async move |this, cx| {
            let picked = platform::pick_folder(owner, &initial, "Choose where to install Unlisted");
            let _ = this.update(cx, |this, cx| {
                this._picker = None;
                if let Some(p) = picked {
                    this.dir = paths::with_product_folder(&p);
                    this.free = platform::free_space(&this.dir);
                    this.notice = None;
                }
                cx.notify();
            });
        }));
    }

    fn toggle(&mut self, ctl: Ctl, cx: &mut Context<Self>) {
        match ctl {
            Ctl::Desktop => self.desktop = !self.desktop,
            Ctl::LaunchAfter => self.launch_after = !self.launch_after,
            Ctl::DeleteData => self.delete_data = !self.delete_data,
            _ => return,
        }
        cx.notify();
    }

    // Enter and Space need no bindings here: GPUI turns them (on key-up) into a click on the
    // focused clickable element, and every screen focuses its default button on entry.

    fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        match self.screen {
            Screen::Working => self.request_cancel(cx),
            Screen::Blocked => self.run(Act::Back, window, cx),
            _ => cx.quit(),
        }
    }

    fn on_focus_next(&mut self, _: &FocusNext, window: &mut Window, cx: &mut Context<Self>) {
        self.kbd = true;
        window.focus_next();
        cx.notify();
    }

    fn on_focus_prev(&mut self, _: &FocusPrev, window: &mut Window, cx: &mut Context<Self>) {
        self.kbd = true;
        window.focus_prev();
        cx.notify();
    }

    // ---- screen content ------------------------------------------------------------------

    fn change_available(&self) -> bool {
        self.is_install() && self.existing().is_none() && self.screen == Screen::Welcome
    }

    /// (secondary, primary) footer buttons of the current screen.
    fn buttons(&self) -> (Option<Btn>, Option<Btn>) {
        let b = |label, act, enabled| Some(Btn { label, act, enabled });
        match self.screen {
            Screen::Welcome if self.is_install() => {
                let label = match self.existing() {
                    None => "Install",
                    Some(e) if e.replaces_veil() => "Update",
                    Some(e) => match paths::compare_versions(&e.version, &self.version()) {
                        std::cmp::Ordering::Less => "Update",
                        std::cmp::Ordering::Equal => "Reinstall",
                        std::cmp::Ordering::Greater => "Install",
                    },
                };
                (b("Cancel", Act::Quit, true), b(label, Act::Install, true))
            }
            Screen::Welcome => (b("Cancel", Act::Quit, true), b("Uninstall", Act::Uninstall, true)),
            Screen::Blocked => (b("Back", Act::Back, true), b("Try again", Act::Retry, true)),
            Screen::Working if self.is_install() => {
                (b(if self.cancelling { "Cancelling…" } else { "Cancel" }, Act::Cancel, self.can_cancel()), None)
            }
            Screen::Working => (None, None),
            Screen::Done if self.is_install() && self.launched.is_none() => (b("Close", Act::Quit, true), b("Launch Unlisted", Act::Launch, true)),
            Screen::Done => (None, b("Close", Act::Quit, true)),
            Screen::Error => {
                let retry = self.failure.as_ref().is_some_and(|f| f.kind != FailureKind::Damaged)
                    && !(matches!(self.mode, Mode::Uninstall { .. }) && self.failure.as_ref().is_some_and(|f| f.kind == FailureKind::InvalidFolder));
                if retry { (b("Close", Act::Quit, true), b("Try again", Act::Retry, true)) } else { (None, b("Close", Act::Quit, true)) }
            }
        }
    }

    fn version(&self) -> String {
        match &self.mode {
            Mode::Install { package: Ok(p), .. } => p.index.version.clone(),
            Mode::Install { .. } => env!("CARGO_PKG_VERSION").to_string(),
            Mode::Uninstall { version, .. } => version.clone(),
        }
    }

    /// Current step (0..3) for the caption counter, and whether it ended in an error.
    fn step(&self) -> (usize, bool) {
        match self.screen {
            Screen::Welcome | Screen::Blocked => (0, false),
            Screen::Working => (1, false),
            Screen::Done => (3, false),
            Screen::Error => (if self.outcome.is_none() && self.total > 0 { 1 } else { 0 }, true),
        }
    }

    fn progress_target(&self) -> f32 {
        let f = if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32 };
        match (self.screen, self.phase) {
            (Screen::Done, _) => 1.0,
            (_, Phase::Verifying) => 0.06 * f,
            (_, Phase::Copying) => 0.06 + 0.92 * f,
            (_, Phase::Finishing) => 0.99,
            (_, Phase::Removing) => f,
        }
    }

    /// Middle-ellipsis for paths ("C:\Users\…\Programs\Unlisted") measured with the real font.
    fn fit(&self, text: &str, size: f32, max_w: f32, window: &Window) -> SharedString {
        let key = (format!("{size}|{text}"), max_w as u32);
        if let Some(s) = self.fit_cache.borrow().get(&key) {
            return s.clone();
        }
        let width = |s: &str| {
            let run = TextRun { len: s.len(), font: font(FONT), color: c(TEXT), background_color: None, underline: None, strikethrough: None };
            f32::from(window.text_system().shape_line(SharedString::from(s.to_string()), px(size), &[run], None).width)
        };
        let chars: Vec<char> = text.chars().collect();
        let mut out: SharedString = text.to_string().into();
        if width(text) > max_w {
            // Keep ~40 % of the kept characters at the start, the rest (the folder name) at the end.
            let mut keep = chars.len().saturating_sub(1);
            loop {
                let head = keep * 2 / 5;
                let tail = keep - head;
                let s: String = chars[..head].iter().chain(['…'].iter()).chain(chars[chars.len() - tail..].iter()).collect();
                if width(&s) <= max_w || keep <= 4 {
                    out = s.into();
                    break;
                }
                keep -= 1;
            }
        }
        self.fit_cache.borrow_mut().insert(key, out.clone());
        out
    }
}

// ---- elements --------------------------------------------------------------------------------

fn text(s: impl Into<SharedString>, size: f32, line: f32, color: gpui::Hsla) -> Div {
    div().text_size(px(size)).line_height(px(line)).text_color(color).child(s.into())
}

fn heading(s: impl Into<SharedString>) -> Div {
    text(s, 20.0, 26.0, c(TEXT)).font_family(TITLE_FONT).font_weight(FontWeight::SEMIBOLD)
}

fn body(s: impl Into<SharedString>) -> Div {
    text(s, 13.0, 20.0, c(TEXT_2)).mt(px(8.0))
}

fn label(s: &'static str) -> Div {
    text(s, 12.0, 16.0, c(TEXT_2)).font_weight(FontWeight::MEDIUM).mb(px(8.0))
}

/// 2 px focus ring with a 2 px gap that does not move the layout.
fn ring(focused: bool, radius: f32, child: impl IntoElement) -> Div {
    div()
        .flex_none()
        .m(px(-4.0))
        .p(px(2.0))
        .border_2()
        .rounded(px(radius + 4.0))
        .border_color(if focused { c(TEXT).opacity(0.9) } else { gpui::transparent_black() })
        .child(child)
}

impl Installer {
    fn is_kbd_focused(&self, ctl: Ctl, window: &Window) -> bool {
        self.kbd && self.focus[&ctl].is_focused(window)
    }

    fn button(&self, ctl: Ctl, btn: Btn, primary: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let (bg, fg, hover, press) = match (primary, btn.enabled) {
            (true, true) => (TEXT, BLACK, PRIMARY_HOVER, PRIMARY_PRESS),
            (false, true) => (RAISED, TEXT, RAISED_HOVER, HAIRLINE),
            (_, false) => (RAISED, TEXT_2, RAISED, RAISED),
        };
        let act = btn.act;
        let el = div()
            .id(ctl.id())
            .h(px(CONTROL_H))
            .min_w(px(96.0))
            .px(px(20.0))
            .rounded(px(RADIUS))
            .bg(c(bg))
            .text_color(c(fg))
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .child(btn.label)
            .when(btn.enabled, |d| {
                d.track_focus(&self.focus[&ctl])
                    .cursor_pointer()
                    .hover(move |s| s.bg(c(hover)))
                    .active(move |s| s.bg(c(press)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.run(act, window, cx)))
            });
        ring(btn.enabled && self.is_kbd_focused(ctl, window), RADIUS, el)
    }

    fn checkbox(
        &self,
        ctl: Ctl,
        checked: bool,
        title: &'static str,
        detail: Option<SharedString>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let group: SharedString = format!("cb-{}", ctl.id()).into();
        let mark = div()
            .size(px(16.0))
            .rounded(px(veil_design::radius::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .when(checked, |d| d.bg(c(TEXT)).child(icon("check-bold", 12.0, c(BLACK))))
            .when(!checked, |d| d.border_1().border_color(c(MUTED_LINE)).group_hover(group.clone(), |s| s.border_color(c(TEXT_2))));
        div()
            .id(ctl.id())
            .group(group)
            .track_focus(&self.focus[&ctl])
            .flex()
            .items_start()
            .gap(px(12.0))
            .py(px(6.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.toggle(ctl, cx)))
            .child(div().pt(px(2.0)).child(ring(self.is_kbd_focused(ctl, window), 2.0, mark)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(text(title, 13.0, 20.0, c(TEXT)))
                    .when_some(detail, |d, s| d.child(text(s, 12.0, 16.0, c(TEXT_2)).mt(px(2.0)))),
            )
    }

    fn path_field(&self, max_text_w: f32, window: &Window) -> Div {
        let shown = self.fit(&self.dir.display().to_string(), 13.0, max_text_w, window);
        div()
            .flex_1()
            .min_w(px(0.0))
            .h(px(CONTROL_H))
            .rounded(px(RADIUS))
            .bg(c(BLACK))
            .border_1()
            .border_color(c(HAIRLINE))
            .px(px(12.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(icon("folder", 16.0, c(TEXT_2)))
            .child(div().min_w(px(0.0)).overflow_hidden().whitespace_nowrap().text_size(px(13.0)).text_color(c(TEXT)).child(shown))
    }

    fn welcome(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let content_w = WIN_W - 2.0 * PANE_PAD_X;
        if !self.is_install() {
            let data = self.env.user_data_dir().map(|p| p.display().to_string()).unwrap_or_default();
            return div()
                .flex()
                .flex_col()
                .child(heading("Uninstall Unlisted"))
                .child(body(format!(
                    "This removes Unlisted {} from this PC: its program files, the Start menu shortcut and the Installed apps entry.",
                    self.version()
                )))
                .child(label("Installed in").mt(px(28.0)))
                .child(div().flex().child(self.path_field(content_w - 2.0 - 12.0 - 16.0 - 8.0 - 12.0, window)))
                .child(div().mt(px(20.0)).child(self.checkbox(
                    Ctl::DeleteData,
                    self.delete_data,
                    "Also delete my browsing data",
                    Some("History, bookmarks, cookies and settings. This can't be undone.".into()),
                    window,
                    cx,
                )))
                // Where that data lives, aligned with the checkbox label.
                .child(text(self.fit(&data, 12.0, content_w - 28.0, window), 12.0, 16.0, c(TEXT_2)).ml(px(28.0)).mt(px(2.0)));
        }
        let version = self.version();
        let (title, sub) = match self.existing() {
            None => (
                "Install Unlisted".to_string(),
                "A private browser for your Windows account. Setup needs no administrator rights and works fully offline."
                    .to_string(),
            ),
            Some(e) if e.replaces_veil() => (
                "Update VEIL to Unlisted".to_string(),
                format!(
                    "VEIL {} is installed. VEIL is now called Unlisted: setup installs Unlisted {version} in its place and removes VEIL's program files. Your browsing data comes along.",
                    e.version
                ),
            ),
            Some(e) => match paths::compare_versions(&e.version, &version) {
                std::cmp::Ordering::Less => (
                    "Update Unlisted".to_string(),
                    format!("Unlisted {} is installed. Setup updates it to {version}; your browsing data stays as it is.", e.version),
                ),
                std::cmp::Ordering::Equal => (
                    "Reinstall Unlisted".to_string(),
                    format!("Unlisted {version} is already installed. Setup replaces its program files; your browsing data stays as it is."),
                ),
                std::cmp::Ordering::Greater => (
                    format!("Install Unlisted {version}"),
                    format!("A newer Unlisted ({}) is installed. Setup replaces it with {version}; your browsing data stays as it is.", e.version),
                ),
            },
        };
        let needed = self.package().map(|p| p.index.total).unwrap_or(0);
        let mut meta = format!("{} required", paths::human_bytes(needed));
        if let Some(free) = self.free {
            meta.push_str(&format!(" · {} available", paths::human_bytes(free)));
        }
        let change = self.change_available();
        let field_text_w = if change { content_w - 8.0 - CHANGE_W } else { content_w } - 2.0 - 12.0 - 16.0 - 8.0 - 12.0;
        div()
            .flex()
            .flex_col()
            .child(heading(title))
            .child(body(sub))
            .child(label("Install location").mt(px(28.0)))
            .child(
                div().flex().items_center().gap(px(8.0)).child(self.path_field(field_text_w, window)).when(change, |d| {
                    let focused = self.is_kbd_focused(Ctl::Change, window);
                    d.child(ring(
                        focused,
                        RADIUS,
                        div()
                            .id("change")
                            .track_focus(&self.focus[&Ctl::Change])
                            .w(px(CHANGE_W))
                            .h(px(CONTROL_H))
                            .rounded(px(RADIUS))
                            .bg(c(RAISED))
                            .hover(|s| s.bg(c(RAISED_HOVER)))
                            .active(|s| s.bg(c(HAIRLINE)))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT))
                            .child("Change…")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.change_folder(window, cx))),
                    ))
                }),
            )
            .child(text(meta, 12.0, 16.0, c(TEXT_2)).mt(px(8.0)))
            .child(
                div()
                    .mt(px(20.0))
                    .flex()
                    .flex_col()
                    .child(self.checkbox(Ctl::Desktop, self.desktop, "Create a desktop shortcut", None, window, cx))
                    .child(self.checkbox(Ctl::LaunchAfter, self.launch_after, "Start Unlisted when setup finishes", None, window, cx)),
            )
    }

    fn blocked(&self, window: &Window) -> Div {
        let content_w = WIN_W - 2.0 * PANE_PAD_X;
        let (name, folder) = self.busy();
        div()
            .flex()
            .flex_col()
            .child(heading(format!("Close {name} to continue")))
            .child(body(format!(
                "{name} is running from the folder setup needs to change. Close every {name} window, then choose Try again. Setup never closes apps for you."
            )))
            .child(text(self.fit(&folder, 12.0, content_w, window), 12.0, 16.0, c(TEXT_2)).mt(px(16.0)))
    }

    /// The browser keeping a folder busy and that folder: VEIL in its own folder when this
    /// setup replaces it (the failure names the busy folder), else Unlisted in the install folder.
    fn busy(&self) -> (&'static str, String) {
        let detail = self.failure.as_ref().map(|f| f.detail.clone()).filter(|d| !d.is_empty());
        let legacy = self.existing().and_then(|e| e.legacy.as_deref());
        match (detail, legacy) {
            (Some(d), Some(l)) if paths::normalize_for_compare(Path::new(&d)) == paths::normalize_for_compare(l) => ("VEIL", d),
            (Some(d), _) if self.is_install() && Path::new(&d).is_absolute() => ("Unlisted", d),
            _ => ("Unlisted", self.dir.display().to_string()),
        }
    }

    fn working(&mut self, window: &mut Window) -> Div {
        let content_w = WIN_W - 2.0 * PANE_PAD_X;
        // Ease the bar toward the real value (time based, so it is frame-rate independent).
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;
        let target = self.progress_target();
        self.shown += (target - self.shown) * (1.0 - (-dt / 0.09).exp());
        if (target - self.shown).abs() > 0.0005 {
            window.request_animation_frame();
        } else {
            self.shown = target;
        }
        let (title, sub) = match (&self.mode, self.existing()) {
            (Mode::Uninstall { .. }, _) => ("Removing Unlisted", "Removing files from"),
            (_, Some(e)) if e.replaces_veil() => ("Updating VEIL to Unlisted", "Installing into"),
            (_, Some(e)) if paths::compare_versions(&e.version, &self.version()).is_lt() => ("Updating Unlisted", "Installing into"),
            (_, Some(_)) => ("Reinstalling Unlisted", "Installing into"),
            _ => ("Installing Unlisted", "Installing into"),
        };
        // The browser that has to close: VEIL itself when this replaces it.
        let running = if self.replaces_veil() { "VEIL" } else { "Unlisted" };
        let phase: SharedString = match (self.phase, self.cancelling) {
            (_, true) => "Cancelling and restoring".into(),
            _ if self.waiting => format!("Waiting for {running} to close…").into(),
            (Phase::Verifying, _) => "Verifying package".into(),
            (Phase::Copying, _) => "Copying files".into(),
            (Phase::Finishing, _) => "Creating shortcuts".into(),
            (Phase::Removing, _) => "Removing files".into(),
        };
        let (left, right) = match self.phase {
            _ if self.waiting => (format!("Close {running} if it does not close on its own"), String::new()),
            Phase::Verifying => ("Checking the package's SHA-256 checksum".to_string(), String::new()),
            Phase::Copying => (
                self.item.clone(),
                format!("{} of {}", paths::human_bytes(self.done), paths::human_bytes(self.total)),
            ),
            Phase::Finishing => ("Start menu, Installed apps entry".to_string(), String::new()),
            Phase::Removing => (self.item.clone(), format!("{} of {} files", self.done, self.total)),
        };
        let pct = format!("{}%", (self.shown * 100.0).floor() as u32);
        let right_w = 120.0;
        let left_fit = self.fit(&left, 12.0, content_w - right_w - 16.0, window);
        let dir_fit = self.fit(&self.dir.display().to_string(), 13.0, content_w, window);
        div()
            .flex()
            .flex_col()
            .child(heading(title))
            .child(body(sub))
            .child(text(dir_fit, 13.0, 20.0, c(TEXT)))
            .child(
                div()
                    .mt(px(48.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(text(phase, 13.0, 20.0, c(TEXT)).font_weight(FontWeight::MEDIUM))
                    .child(text(pct, 13.0, 20.0, c(TEXT_2))),
            )
            .child(
                div()
                    .mt(px(12.0))
                    .h(px(4.0))
                    .w_full()
                    .rounded_full()
                    .bg(c(HAIRLINE))
                    .child(div().h_full().w(relative(self.shown.clamp(0.0, 1.0))).rounded_full().bg(c(TEXT))),
            )
            .child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(div().min_w(px(0.0)).overflow_hidden().whitespace_nowrap().child(text(left_fit, 12.0, 16.0, c(TEXT_2))))
                    .child(text(right, 12.0, 16.0, c(TEXT_2)).flex_none().whitespace_nowrap()),
            )
    }

    fn done(&self, window: &Window) -> Div {
        let content_w = WIN_W - 2.0 * PANE_PAD_X;
        let o = self.outcome.as_ref();
        let warnings: Vec<String> = o.map(|o| o.warnings.clone()).unwrap_or_default();
        let mut d = div().flex().flex_col();
        if self.is_install() {
            let title = match self.existing() {
                None => "Unlisted is ready",
                Some(e) if e.replaces_veil() => "VEIL is now Unlisted",
                Some(e) if paths::compare_versions(&e.version, &self.version()).is_lt() => "Unlisted is updated",
                Some(_) => "Unlisted is reinstalled",
            };
            let where_ = if self.desktop { "the Start menu or your desktop" } else { "the Start menu" };
            d = d.child(heading(title));
            d = d.child(body(match &self.launched {
                Some(Ok(())) => format!("Unlisted is starting. Next time, open it from {where_}."),
                _ => format!("Open Unlisted any time from {where_}."),
            }));
            d = d.child(text(self.fit(&self.dir.display().to_string(), 12.0, content_w, window), 12.0, 16.0, c(TEXT_2)).mt(px(16.0)));
            if let Some(Err(e)) = &self.launched {
                d = d.child(warning_line(format!("Unlisted could not be started: {e}")));
            }
        } else {
            let data = self.env.user_data_dir();
            let kept = data.as_ref().is_some_and(|p| p.exists());
            d = d.child(heading("Unlisted has been removed"));
            d = d.child(body(match (o.is_some_and(|o| o.data_deleted), kept) {
                (true, _) => "Your browsing data was deleted as well. Thank you for trying Unlisted.".to_string(),
                (false, true) => "Your browsing data was kept, so a future install picks up where you left off.".to_string(),
                (false, false) => "Thank you for trying Unlisted.".to_string(),
            }));
            if kept && let Some(p) = data {
                d = d.child(text(self.fit(&p.display().to_string(), 12.0, content_w, window), 12.0, 16.0, c(TEXT_2)).mt(px(16.0)));
            }
        }
        d.children(warnings.into_iter().take(3).map(warning_line))
    }

    fn error(&self, window: &Window) -> Div {
        let content_w = WIN_W - 2.0 * PANE_PAD_X;
        let f = self.failure.clone().unwrap_or(Failure { kind: FailureKind::Other, detail: String::new(), rolled_back: true });
        let dir = self.dir.display().to_string();
        let uninstall = !self.is_install();
        let (title, msg): (&str, String) = match f.kind {
            FailureKind::NotEmpty => ("Choose an empty folder", "This folder already contains other files. Unlisted needs a folder of its own.".into()),
            FailureKind::NoSpace => ("Not enough disk space", format!("Free up space or choose a folder on another drive. {}.", f.detail)),
            FailureKind::NoAccess => (
                "Setup can't write here",
                "Your account can't change this folder. Choose one in your user profile; the default location needs no administrator rights.".into(),
            ),
            FailureKind::InvalidFolder if uninstall => ("Unlisted isn't installed here", "There is no Unlisted installation in this folder, so nothing was removed.".into()),
            FailureKind::InvalidFolder => ("Choose another folder", "Unlisted can't be installed into this location.".into()),
            FailureKind::Damaged => ("This setup file is damaged", "It is incomplete or was altered after it was built. Download Unlisted Setup again.".into()),
            FailureKind::Running => ("Close Unlisted to continue", "Unlisted is running from this folder.".into()),
            FailureKind::Other if uninstall => ("Unlisted couldn't be removed", "Something went wrong while removing Unlisted.".into()),
            FailureKind::Other => ("Setup couldn't finish", "Something went wrong while installing Unlisted.".into()),
        };
        let restored = match (f.rolled_back, uninstall) {
            (true, false) => "Nothing was changed on this PC.",
            (true, true) => "Unlisted is still installed.",
            (false, _) => "Setup could not undo every change. Running setup again repairs the installation.",
        };
        let detail = match f.kind {
            FailureKind::NotEmpty | FailureKind::NoAccess | FailureKind::InvalidFolder => dir,
            FailureKind::NoSpace => String::new(),
            _ => f.detail.clone(),
        };
        div()
            .flex()
            .flex_col()
            .child(heading(title))
            .child(body(format!("{msg} {restored}")))
            .when(!detail.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(16.0))
                        .max_h(px(48.0))
                        .overflow_hidden()
                        .child(text(self.fit(&detail, 12.0, content_w * 2.6, window), 12.0, 16.0, c(TEXT_2))),
                )
            })
    }

    /// The caption line: what this is and how far along, as plain text ("Unlisted Setup 0.3.0",
    /// "1 / 3"). Replaces the old rail of step circles.
    fn caption_label(&self) -> Div {
        let (current, _) = self.step();
        let what = if self.is_install() { format!("Unlisted Setup {}", self.version()) } else { "Uninstall Unlisted".to_string() };
        div()
            .h_full()
            .pl(px(PANE_PAD_X))
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(text(what, 12.0, 16.0, c(TEXT_2)).font_weight(FontWeight::MEDIUM))
            .child(text(format!("{} / 3", current.min(2) + 1), 12.0, 16.0, c(TEXT_2)))
    }

    fn caption_button(&self, id: &'static str, glyph: &'static str, area: WindowControlArea) -> Stateful<Div> {
        div()
            .id(id)
            .w(px(CAPTION_W))
            .h(px(TITLE_H))
            .flex()
            .items_center()
            .justify_center()
            .text_color(c(TEXT_2))
            .hover(|s| s.bg(c(RAISED)))
            .group(id)
            // `occlude` keeps the root from swallowing the click (GPUI then skips the native
            // close/minimize handling).
            .occlude()
            .window_control_area(area)
            .child(icon(glyph, 16.0, c(TEXT_2)).group_hover(id, |s| s.text_color(c(TEXT))))
    }

    fn footer(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (secondary, primary) = self.buttons();
        let left: Option<SharedString> = match self.screen {
            Screen::Welcome => self.notice.map(Into::into).or_else(|| {
                self.is_install().then(|| "Offline \u{b7} no telemetry \u{b7} MPL-2.0".into())
            }),
            _ => None,
        };
        div()
            .absolute()
            .left(px(PANE_PAD_X))
            .right(px(PANE_PAD_X))
            .bottom(px(FOOTER_PAD))
            .h(px(CONTROL_H))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().min_w(px(0.0)).children(left.map(|s| {
                let strong = self.notice.is_some();
                text(s, 12.0, 16.0, c(if strong { TEXT } else { TEXT_2 }))
            })))
            .children(secondary.map(|b| self.button(Ctl::Secondary, b, false, window, cx)))
            .children(primary.map(|b| self.button(Ctl::Primary, b, true, window, cx)))
    }
}

fn warning_line(s: String) -> AnyElement {
    div()
        .mt(px(12.0))
        .flex()
        .items_start()
        .gap(px(8.0))
        .child(div().pt(px(1.0)).child(icon("warning", 14.0, c(TEXT_2))))
        .child(text(s, 12.0, 16.0, c(TEXT_2)))
        .into_any_element()
}

impl Render for Installer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let (_, primary) = self.buttons();
            let target = if primary.is_some_and(|b| b.enabled) { Ctl::Primary } else { Ctl::Secondary };
            window.focus(&self.focus[&target]);
        }
        let content = match self.screen {
            Screen::Welcome => self.welcome(window, cx),
            Screen::Blocked => self.blocked(window),
            Screen::Working => self.working(window),
            Screen::Done => self.done(window),
            Screen::Error => self.error(window),
        };
        let content = div()
            .absolute()
            .top(px(PANE_TOP))
            .left(px(PANE_PAD_X))
            .right(px(PANE_PAD_X))
            .child(content)
            .with_animation(
                ElementId::NamedInteger("screen".into(), self.epoch),
                Animation::new(Duration::from_millis(SCREEN_MS)).with_easing(ease),
                |d, t| d.opacity(t),
            );
        let pane = div()
            .relative()
            .flex_1()
            .h_full()
            .bg(c(SURFACE))
            .child(content)
            .child(self.footer(window, cx))
            .child(
                div()
                    .id("drag")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right(px(2.0 * CAPTION_W))
                    .h(px(TITLE_H))
                    .occlude()
                    .window_control_area(WindowControlArea::Drag)
                    .child(self.caption_label()),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .flex()
                    .child(self.caption_button("minimize", "minimize", WindowControlArea::Min))
                    .child(self.caption_button("close", "close", WindowControlArea::Close)),
            );
        div()
            .id("root")
            .key_context("Installer")
            .track_focus(&self.root_focus)
            .on_action(cx.listener(Self::on_focus_next))
            .on_action(cx.listener(Self::on_focus_prev))
            .on_action(cx.listener(Self::on_dismiss))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                if this.kbd {
                    this.kbd = false;
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Right, |_, _, _| {})
            .size_full()
            .flex()
            .font_family(FONT)
            .text_color(c(TEXT))
            .bg(c(SURFACE))
            .child(pane)
    }
}
