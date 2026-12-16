//! Application level: event routing across windows, session persistence, startup and quit.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, Application, Bounds, Global, TitlebarOptions, WindowBounds, WindowHandle, WindowId, WindowOptions, point,
    prelude::*, px, size,
};
use veil_core::settings::{Settings, Startup};
use veil_engine::{EngineCommand, EngineEvent, EngineHandle, EventReceiver, ViewId};
use veil_storage::{SessionSnapshot, StorageHandle, WindowSnapshot};

use crate::browser_window::{BrowserWindow, WindowInit};
use crate::shortcuts;
use crate::theme::set_theme;

const SESSION_SAVE_DELAY: Duration = Duration::from_millis(1500);

/// Host callback run with the validated settings at startup and after each change.
pub type SettingsHook = Arc<dyn Fn(&Settings) + Send + Sync>;

/// One filter list of the content blocker (Settings > Privacy > Filter lists, D-034).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterListInfo {
    /// File name (what `disabled_lists` stores).
    pub name: String,
    /// Shipped with VEIL (next to veil.exe) rather than added by the user.
    pub bundled: bool,
    /// Rules in the file (comments and blank lines not counted).
    pub rules: usize,
}

/// The host's filter lists: what is installed and where the user's own lists go.
#[derive(Clone)]
pub struct FilterLists {
    pub list: Arc<dyn Fn() -> Vec<FilterListInfo> + Send + Sync>,
    pub user_dir: PathBuf,
}

/// Everything the UI needs from the host application.
pub struct Services {
    pub settings: Settings,
    pub settings_path: PathBuf,
    pub storage: Option<StorageHandle>,
    pub restored_session: Option<SessionSnapshot>,
    /// The engine storage context of normal windows (`StorageContext::Profile`).
    pub profile: String,
    /// The VEIL profile this process runs (D-032) and the user-data base holding `profiles.toml`.
    pub profile_id: String,
    pub profiles_base: PathBuf,
    /// Engine version string for About (e.g. "Chromium 158.0.8127.108").
    pub engine_version: String,
    /// Called with the validated settings at startup and after every change
    /// (host-side policy outside the engine contract, e.g. the content blocker).
    pub on_settings: Option<SettingsHook>,
    /// The content blocker's filter lists (`None`: no blocker in this host).
    pub filters: Option<FilterLists>,
    /// Where page translation keeps its language packs (`None`: translation on this computer
    /// is not available in this host, D-036).
    pub translate_models: Option<PathBuf>,
}

pub(crate) struct AppState {
    pub engine: Arc<dyn EngineHandle>,
    pub settings: Settings,
    pub settings_path: PathBuf,
    pub storage: Option<StorageHandle>,
    pub profile: String,
    pub engine_version: String,
    pub on_settings: Option<SettingsHook>,
    pub filters: Option<FilterLists>,
    pub view_ids: Arc<AtomicU64>,
    pub windows: Vec<WindowHandle<BrowserWindow>>,
    /// The last window started closing: waiting for `AllViewsClosed`, then quit.
    pub quitting: bool,
    save_pending: bool,
}

impl Global for AppState {}

/// Run the browser UI until the application quits.
pub fn run(engine: Arc<dyn EngineHandle>, events: EventReceiver, services: Services) {
    Application::new().with_assets(crate::assets::Assets).run(move |cx: &mut App| {
        tracing::info!(target: "veil_startup", "ui run started");
        crate::assets::load_fonts(cx);
        tracing::info!(target: "veil_startup", "fonts registered");
        crate::init(cx);
        shortcuts::bind_keys(cx);
        crate::palette::bind_keys(cx);
        tracing::info!(target: "veil_startup", "init and key bindings done");
        engine.send(EngineCommand::SetShortcuts(shortcuts::engine_chords()));
        engine.send(EngineCommand::SetPrivacy(services.settings.privacy_config()));
        engine.send(EngineCommand::SetShields(services.settings.shields_config()));

        let Services {
            settings,
            settings_path,
            storage,
            restored_session,
            profile,
            profile_id,
            profiles_base,
            engine_version,
            on_settings,
            filters,
            translate_models,
        } = services;
        crate::profiles::init(cx, profiles_base, profile_id);
        crate::translate::init(cx, translate_models);
        if let Some(hook) = &on_settings {
            hook(&settings);
        }
        let restore = settings.startup == Startup::RestoreSession;
        cx.set_global(AppState {
            engine,
            settings,
            settings_path,
            storage,
            profile,
            engine_version,
            on_settings,
            filters,
            view_ids: Arc::new(AtomicU64::new(1)),
            windows: Vec::new(),
            quitting: false,
            save_pending: false,
        });
        // After AppState: a custom theme is read from the profile folder it names.
        let startup_settings = cx.global::<AppState>().settings.clone();
        crate::protected_content::init(cx, startup_settings.privacy.protected_content);
        crate::online_photos::init(cx);
        apply_theme_full(cx, &startup_settings, false);
        tracing::info!(target: "veil_startup", "theme applied");
        crate::browser_window::prewarm_light(cx);
        crate::motion::watch_system(cx);
        // Settings are written by a background thread: the last snapshot must be on disk at exit.
        cx.on_app_quit(|_| {
            settings_writer::flush();
            std::future::ready(())
        })
        .detach();

        cx.spawn(async move |cx| {
            while let Ok(event) = events.recv().await {
                if cx.update(|cx| route_event(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // VEIL_START_URLS (comma-separated) overrides session restore; tests rely on it.
        let start: Vec<String> = std::env::var("VEIL_START_URLS")
            .map(|v| v.split(',').map(str::trim).filter(|u| !u.is_empty()).map(String::from).collect())
            .unwrap_or_default();
        if !start.is_empty() {
            open_browser_window(cx, WindowInit::Urls(start));
        } else {
            let windows: Vec<WindowSnapshot> = restored_session
                .filter(|_| restore)
                .map(|s| s.windows.into_iter().filter(|w| !w.tabs.is_empty()).collect())
                .unwrap_or_default();
            if windows.is_empty() {
                open_browser_window(cx, WindowInit::NewTab);
            } else {
                for w in windows {
                    open_browser_window(cx, WindowInit::Restore(w));
                }
            }
        }
        if cfg!(debug_assertions) && std::env::var_os("VEIL_DEBUG_PRIVATE").is_some() {
            open_browser_window(cx, WindowInit::Private);
        }
        // D-020: first-run welcome flow, on top of the first window (no-op once completed).
        crate::onboarding::open_if_needed(cx);
        if !no_activate() {
            cx.activate(true);
        }
        // Automatic updates (D-021): scheduled check after the first window exists.
        crate::updates::init(cx);
        // Optional account sync (D-042): reads the saved sign-in; no network when signed out.
        crate::account::init(cx);
        // Sleep and archive of idle tabs (D-022): one tick a minute.
        crate::organise::init(cx);
    });
}

/// The single way to change settings at runtime (shared contract).
/// Applies `f`, validates, persists atomically, and applies every live effect:
/// theme, privacy policy (engine), and a re-render of all windows (layout etc.).
/// Returns the validated settings.
pub(crate) fn update_settings(cx: &mut App, f: impl FnOnce(&mut Settings)) -> Settings {
    let (settings, before, path, engine, hook) = {
        let state = cx.global_mut::<AppState>();
        let before = state.settings.clone();
        f(&mut state.settings);
        state.settings = state.settings.clone().validated();
        if state.settings == before {
            return before;
        }
        (state.settings.clone(), before, state.settings_path.clone(), state.engine.clone(), state.on_settings.clone())
    };
    // The new value is live at once; only the disk write is handed to the writer thread, which
    // coalesces bursts (a slider drag) into the latest snapshot.
    settings_writer::queue(path, settings.clone());
    apply_theme(cx, &settings, &before); // refreshes all windows
    // The engine is told only what it cares about (an accent change is not its business).
    if settings.privacy_config() != before.privacy_config() {
        engine.send(EngineCommand::SetPrivacy(settings.privacy_config()));
    }
    if settings.shields_config() != before.shields_config() {
        engine.send(EngineCommand::SetShields(settings.shields_config()));
    }
    if let Some(hook) = hook {
        hook(&settings);
    }
    crate::online_photos::settings_changed(cx, &before);
    // Turning updates.auto_check on starts the first automatic check (D-021).
    crate::updates::settings_changed(cx);
    // Signed in to an account (D-042): the synced settings changed.
    crate::account::settings_changed(cx);
    settings
}

/// Theme named by `settings.theme`: a builtin preset, else a custom theme file
/// (see [`custom_themes_dir`]), else the default theme; then the user's appearance
/// overrides (font size, reduced motion) are applied.
fn apply_theme(cx: &mut App, settings: &Settings, before: &Settings) {
    // Everything the theme is made from. When none of it changed (a toggle, a search engine)
    // the theme, material and motion are left alone and the windows just re-render.
    let same_look = settings.theme == before.theme
        && settings.nero == before.nero
        && settings.appearance == before.appearance
        && settings.motion == before.motion
        && settings.new_tab.background == before.new_tab.background
        && settings.new_tab.photo == before.new_tab.photo
        && settings.new_tab.photo_colors == before.new_tab.photo_colors;
    if same_look && !veil_design::presets().iter().all(|t| !t.name.eq_ignore_ascii_case(&settings.theme)) {
        cx.refresh_windows();
        return;
    }
    // Another tone, accent or mode crosses into place; sliders and sizes answer at once.
    let fade = settings.theme == before.theme
        && settings.appearance == before.appearance
        && (settings.nero.black != before.nero.black
            || settings.nero.mode != before.nero.mode
            || settings.nero.accent_mode != before.nero.accent_mode
            || settings.nero.accent != before.nero.accent
            || settings.new_tab != before.new_tab);
    apply_theme_full(cx, settings, fade);
}

/// Another online photograph shows (D-045): the window takes its colours when it follows them.
pub(crate) fn photo_changed(cx: &mut App) {
    let s = settings(cx).clone();
    if s.photo_colors() {
        apply_theme_full(cx, &s, true);
    }
    cx.refresh_windows();
}

fn apply_theme_full(cx: &mut App, settings: &Settings, fade: bool) {
    let mut theme = veil_design::presets()
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(&settings.theme))
        .or_else(|| list_custom_themes(cx).into_iter().find(|t| t.name.eq_ignore_ascii_case(&settings.theme)))
        .unwrap_or_else(veil_design::nero);
    if veil_design::nero::is_nero(&theme) {
        // Nero takes its black and its accent from the `[nero]` settings.
        theme = crate::theme::nero_theme(settings);
    }
    theme.typography.ui_font_size = settings.appearance.ui_font_size as f32;
    if settings.appearance.reduce_motion {
        theme.motion.enabled = false;
    }
    crate::motion::refresh(cx, &settings.motion, settings.appearance.reduce_motion);
    if fade {
        crate::theme::fade_to(cx, theme);
    } else {
        set_theme(cx, theme);
    }
}

/// Maximum size of a theme file read from disk (themes are data only).
const MAX_THEME_FILE: u64 = 64 * 1024;

/// `<profile>/veil/themes/` — user themes, one validated TOML file each.
pub(crate) fn custom_themes_dir(cx: &App) -> PathBuf {
    // `try_global`: never panic if asked before startup has stored the state.
    cx.try_global::<AppState>()
        .and_then(|s| s.settings_path.parent().map(|d| d.join("themes")))
        .unwrap_or_else(|| PathBuf::from("themes"))
}

/// All valid custom themes (invalid or oversized files are skipped with a warning).
/// Themes are declarative data, parsed and clamped by `veil_design::Theme::from_toml`.
pub(crate) fn list_custom_themes(cx: &App) -> Vec<veil_design::Theme> {
    let Ok(entries) = std::fs::read_dir(custom_themes_dir(cx)) else { return Vec::new() };
    let mut out: Vec<veil_design::Theme> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .filter(|e| e.metadata().is_ok_and(|m| m.is_file() && m.len() <= MAX_THEME_FILE))
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path()).ok()?;
            veil_design::Theme::from_toml(&text)
                .inspect_err(|err| tracing::warn!("skipping theme {}: {err}", e.path().display()))
                .ok()
        })
        .filter(|t| !veil_design::presets().iter().any(|p| p.name.eq_ignore_ascii_case(&t.name)))
        .collect();
    out.sort_by_key(|t| t.name.to_lowercase());
    out
}

/// Saves (creates or replaces) a custom theme. The name must be 1–40 chars of
/// letters, digits, space, '-' or '_' and must not shadow a builtin preset.
pub(crate) fn save_custom_theme(cx: &App, theme: &veil_design::Theme) -> Result<(), String> {
    let name = theme.name.trim();
    if name.is_empty()
        || name.chars().count() > 40
        || !name.chars().all(|c| c.is_alphanumeric() || c == ' ' || c == '-' || c == '_')
    {
        return Err("Use 1–40 letters, digits, spaces, '-' or '_'.".into());
    }
    if veil_design::presets().iter().any(|p| p.name.eq_ignore_ascii_case(name)) {
        return Err("That name belongs to a built-in theme.".into());
    }
    let text = theme.to_toml().map_err(|e| e.to_string())?;
    let dir = custom_themes_dir(cx);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.toml", name.to_lowercase().replace(' ', "-")));
    let tmp = file.with_extension("toml.tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| e.to_string())
}

/// Deletes a custom theme file (no-op for presets).
pub(crate) fn delete_custom_theme(cx: &App, name: &str) -> Result<(), String> {
    let file = custom_themes_dir(cx).join(format!("{}.toml", name.trim().to_lowercase().replace(' ', "-")));
    match std::fs::remove_file(&file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Current settings (read-only snapshot).
pub(crate) fn settings(cx: &App) -> &Settings {
    &cx.global::<AppState>().settings
}

/// Where this profile's settings file lives (its folder holds the profile's own data).
pub(crate) fn settings_path(cx: &App) -> PathBuf {
    cx.try_global::<AppState>().map(|s| s.settings_path.clone()).unwrap_or_default()
}

/// Debug-only: `VEIL_DEBUG_NO_ACTIVATE=1` keeps test windows from taking focus.
pub(crate) fn no_activate() -> bool {
    cfg!(debug_assertions) && std::env::var_os("VEIL_DEBUG_NO_ACTIVATE").is_some()
}

/// Display for new windows. Debug builds honour `VEIL_DISPLAY` (`secondary` = first
/// non-primary monitor, or a 0-based index) so test windows never open on the
/// user's main screen. Release builds always use the OS default (`None`).
pub(crate) fn window_display(cx: &App) -> Option<gpui::DisplayId> {
    if !cfg!(debug_assertions) {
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

/// Room the taskbar (or a docked bar) may take at the bottom of a display, in DIP. GPUI exposes the
/// full monitor rect only, so new windows keep clear of it.
const TASKBAR_ALLOWANCE: f32 = 56.0;
/// Gap kept between a new window and the display edges.
const EDGE_MARGIN: f32 = 16.0;

/// Window bounds of at most `want`, centred on `display` and always inside it (taskbar allowance
/// included). The flag is true when `want` did not fit: the caller opens such windows maximised,
/// so small screens (1366×768, 1920×1080 at 150 %) get the whole work area instead of a window
/// whose top (the toolbar) sits above the screen.
pub(crate) fn fit_bounds(display: Option<gpui::DisplayId>, want: gpui::Size<gpui::Pixels>, cx: &App) -> (Bounds<gpui::Pixels>, bool) {
    let Some(d) = display.and_then(|id| cx.find_display(id)).or_else(|| cx.primary_display()) else {
        return (Bounds { origin: point(px(0.0), px(0.0)), size: want }, false);
    };
    fit_rect(d.bounds(), want)
}

/// The geometry of `fit_bounds` for a display rect `area` (DIP).
fn fit_rect(area: Bounds<gpui::Pixels>, want: gpui::Size<gpui::Pixels>) -> (Bounds<gpui::Pixels>, bool) {
    let (aw, ah) = (f32::from(area.size.width), f32::from(area.size.height) - TASKBAR_ALLOWANCE);
    let (ww, wh) = (f32::from(want.width), f32::from(want.height));
    let (w, h) = (ww.min(aw - 2.0 * EDGE_MARGIN).max(320.0), wh.min(ah - 2.0 * EDGE_MARGIN).max(240.0));
    let x = f32::from(area.origin.x) + ((aw - w) / 2.0).max(0.0);
    let y = f32::from(area.origin.y) + ((ah - h) / 2.0).max(0.0);
    (Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }, w < ww || h < wh)
}

#[cfg(test)]
mod fit_tests {
    use super::*;

    fn area(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    /// Every result lies inside the display, above the taskbar allowance.
    fn inside(b: Bounds<gpui::Pixels>, a: Bounds<gpui::Pixels>) -> bool {
        let (bx, by, bw, bh) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
        let (ax, ay, aw, ah) = (f32::from(a.origin.x), f32::from(a.origin.y), f32::from(a.size.width), f32::from(a.size.height));
        bx >= ax && by >= ay && bx + bw <= ax + aw && by + bh <= ay + ah - TASKBAR_ALLOWANCE
    }

    #[test]
    fn browser_window_fits_small_screens() {
        let want = size(px(1280.0), px(820.0));
        // 1920×1080 at 100 %: fits, windowed.
        let big = area(0.0, 0.0, 1920.0, 1080.0);
        let (b, small) = fit_rect(big, want);
        assert!(!small && inside(b, big));
        assert_eq!(f32::from(b.size.height), 820.0);
        // 1366×768 at 100 %, 1366×768 at 125 % (1093×614), 1920×1080 at 150 % (1280×720),
        // a second monitor left of the primary: clamped inside and flagged (opened maximised).
        for a in [area(0.0, 0.0, 1366.0, 768.0), area(0.0, 0.0, 1092.8, 614.4), area(0.0, 0.0, 1280.0, 720.0), area(-1366.0, 0.0, 1366.0, 768.0)] {
            let (b, small) = fit_rect(a, want);
            assert!(small, "{a:?}");
            assert!(inside(b, a), "{b:?} outside {a:?}");
            assert!(f32::from(b.origin.y) >= f32::from(a.origin.y), "toolbar above the screen");
        }
        // The welcome window (960×640) fits a 1366×768 screen without being maximised.
        let (b, small) = fit_rect(area(0.0, 0.0, 1366.0, 768.0), size(px(960.0), px(640.0)));
        assert!(!small && inside(b, area(0.0, 0.0, 1366.0, 768.0)));
    }
}

pub(crate) fn open_browser_window(cx: &mut App, init: WindowInit) {
    let n = cx.global::<AppState>().windows.len() as f32;
    let (mut bounds, small) = fit_bounds(crate::app::window_display(cx), size(px(1280.0), px(820.0)), cx);
    if !small {
        bounds.origin += point(px(24.0 * n), px(24.0 * n));
    }
    let options = WindowOptions {
        window_bounds: Some(if small { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        // GPUI validates `bounds` against this display (primary when None).
        display_id: crate::app::window_display(cx),
        titlebar: Some(TitlebarOptions {
            title: Some("Unlisted".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_min_size: Some(size(px(480.0), px(320.0))),
        // Test launches must not steal keyboard focus from the user (debug builds only).
        focus: !no_activate(),
        ..Default::default()
    };
    tracing::info!(target: "veil_startup", "opening a window");
    let opened = cx.open_window(options, |window, cx| {
        tracing::info!(target: "veil_startup", "native window created");
        let view = cx.new(|cx| BrowserWindow::new(init, window, cx));
        tracing::info!(target: "veil_startup", "browser window state built");
        view
    });
    tracing::info!(target: "veil_startup", "window opened");
    match opened {
        Ok(handle) => {
            cx.global_mut::<AppState>().windows.push(handle);
            mark_session_dirty(cx);
        }
        Err(e) => tracing::error!("failed to open a window: {e}"),
    }
}

fn event_view(e: &EngineEvent) -> Option<ViewId> {
    use EngineEvent::*;
    match e {
        ViewCreated(id)
        | ContentFocused(id)
        | ViewClosed(id)
        | AddressChanged { id, .. }
        | TitleChanged { id, .. }
        | FaviconUrlChanged { id, .. }
        | FaviconImage { id, .. }
        | ContextMenuRequested { id, .. }
        | DevToolsClosed { id }
        | NavigationHistory { id, .. }
        | PageSource { id, .. }
        | LoadingStateChanged { id, .. }
        | LoadProgress { id, .. }
        | LoadError { id, .. }
        | StatusMessage { id, .. }
        | FullscreenChanged { id, .. }
        | FindResult { id, .. }
        | Shortcut { id, .. }
        | AudioStateChanged { id, .. }
        | MediaCaptureChanged { id, .. }
        | TypedInputChanged { id, .. }
        | PermissionBlocked { id, .. }
        | BlockedRequests { id, .. }
        | RequestsBlocked { id, .. }
        | PageLanguage { id, .. }
        | TranslateStatus { id, .. }
        | RendererTerminated { id, .. } => Some(*id),
        OpenUrl { opener, .. } => Some(*opener),
        // Routed to the app-level managers in `route_event`, not to a window.
        AllViewsClosed
        | DownloadRequested { .. }
        | DownloadUpdated { .. }
        | PermissionRequested { .. }
        | PermissionRequestDismissed { .. }
        | BrowsingDataCleared { .. }
        | ExternalOpen { .. }
        | ProtectedContentRequested { .. } => None,
    }
}

fn route_event(event: EngineEvent, cx: &mut App) {
    crate::organise::note_event(cx, &event);
    if matches!(event, EngineEvent::AllViewsClosed) {
        if cx.global::<AppState>().quitting {
            tracing::info!("all views closed; quitting");
            cx.quit();
        }
        return;
    }
    match event {
        EngineEvent::DownloadRequested { .. } | EngineEvent::DownloadUpdated { .. } => {
            return crate::downloads::handle_event(cx, event);
        }
        EngineEvent::PermissionRequested { .. } | EngineEvent::PermissionRequestDismissed { .. } => {
            return crate::permission_prompt::handle_event(cx, event);
        }
        EngineEvent::ExternalOpen { urls } => {
            return external_open(cx, urls);
        }
        EngineEvent::ProtectedContentRequested { host, .. } => {
            return crate::protected_content::requested(cx, host);
        }
        EngineEvent::BrowsingDataCleared { request, failed } => {
            let done = PENDING_CLEARS.with_borrow_mut(|m| m.remove(&request));
            if let Some(done) = done {
                done(failed, cx);
            }
            return;
        }
        _ => {}
    }
    let Some(view) = event_view(&event) else { return };
    let windows = cx.global::<AppState>().windows.clone();
    let owner = windows.into_iter().find(|w| w.read(cx).map(|bw| bw.owns(view)).unwrap_or(false));
    match owner {
        Some(w) => {
            let _ = w.update(cx, |bw, window, cx| bw.on_engine_event(event, window, cx));
        }
        None => tracing::trace!(?view, "event for an unknown view dropped"),
    }
}

/// URLs handed to VEIL by the system (launch command line, relayed second launch; D-020).
/// The engine already validated them (http/https/file/about:blank/veil). Each opens as a new
/// foreground tab of the most recent normal window (a new window when none exists) and the
/// window comes to the front. No URLs: just show a window, like a second launch of Chrome.
fn external_open(cx: &mut App, urls: Vec<String>) {
    let windows = cx.global::<AppState>().windows.clone();
    let active = cx.active_window();
    let normal: Vec<_> = windows
        .into_iter()
        .filter(|w| w.read(cx).map(|bw| !bw.is_closing() && !bw.is_private()).unwrap_or(false))
        .collect();
    let target = normal.iter().find(|w| active.is_some_and(|a| a == (**w).into())).or(normal.last()).copied();
    let Some(w) = target else {
        let init = if urls.is_empty() { WindowInit::NewTab } else { WindowInit::Urls(urls) };
        open_browser_window(cx, init);
        if !no_activate() {
            cx.activate(true);
        }
        return;
    };
    let _ = w.update(cx, |bw, window, cx| {
        for url in urls {
            match veil_core::routes::Route::parse(&url) {
                Some(route) => bw.open_internal(route, true, window, cx),
                None => bw.on_engine_event(
                    EngineEvent::OpenUrl {
                        opener: veil_engine::ViewId(0),
                        url,
                        disposition: veil_engine::OpenDisposition::ForegroundTab,
                    },
                    window,
                    cx,
                ),
            }
        }
        if !no_activate() {
            window.activate_window();
        }
    });
    if !no_activate() {
        cx.activate(true);
    }
}

/// Completion callback of `clear_engine_data`: receives the categories that failed.
pub(crate) type ClearDone = Box<dyn FnOnce(Vec<String>, &mut App)>;

thread_local! {
    // UI thread only: pending `ClearBrowsingData` requests by id.
    static PENDING_CLEARS: std::cell::RefCell<std::collections::HashMap<u64, ClearDone>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    static NEXT_CLEAR: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Clears engine-held browsing data (cookies/site data, cache, permissions) of `storage`;
/// `done` runs on the UI thread with the categories that failed (empty = success).
/// History and download records are cleared through veil-storage by the caller.
pub(crate) fn clear_engine_data(
    cx: &mut App,
    storage: veil_engine::StorageContext,
    spec: veil_engine::ClearDataSpec,
    done: ClearDone,
) {
    let request = NEXT_CLEAR.with(|n| {
        let v = n.get();
        n.set(v + 1);
        v
    });
    PENDING_CLEARS.with_borrow_mut(|m| m.insert(request, done));
    cx.global::<AppState>().engine.send(veil_engine::EngineCommand::ClearBrowsingData { storage, spec, request });
}

/// Opens an internal page in the active browser window (any live one when none is active).
/// Deferred: callers may already be inside an update of that window.
pub(crate) fn open_route_in_active_window(cx: &mut App, route: veil_core::routes::Route) {
    cx.defer(move |cx| {
        let windows = cx.global::<AppState>().windows.clone();
        let active = cx.active_window();
        let live: Vec<_> = windows
            .into_iter()
            .filter(|w| w.read(cx).map(|bw| !bw.is_closing()).unwrap_or(false))
            .collect();
        let target = live.iter().find(|w| active.is_some_and(|a| a == (**w).into())).or(live.last()).copied();
        match target {
            Some(w) => {
                let _ = w.update(cx, |bw, window, cx| {
                    bw.open_internal(route, true, window, cx);
                    window.activate_window();
                });
            }
            None => open_browser_window(cx, WindowInit::Urls(vec![route.url()])),
        }
    });
}

/// Runs a browser command (`Cmd::ClearData`, ...) in the active browser window, e.g. from a
/// button on an internal page. Deferred like [`open_route_in_active_window`]; no-op without a
/// live window.
pub(crate) fn run_in_active_window(cx: &mut App, cmd: crate::shortcuts::Cmd) {
    cx.defer(move |cx| {
        let windows = cx.global::<AppState>().windows.clone();
        let active = cx.active_window();
        let live: Vec<_> = windows
            .into_iter()
            .filter(|w| w.read(cx).map(|bw| !bw.is_closing()).unwrap_or(false))
            .collect();
        if let Some(w) = live.iter().find(|w| active.is_some_and(|a| a == (**w).into())).or(live.last()).copied() {
            let _ = w.update(cx, |bw, window, cx| bw.run(cmd, window, cx));
        }
    });
}

/// Snapshots of every window that should be part of the session.
pub(crate) fn collect_snapshots(cx: &App, include_closing: bool, exclude: Option<WindowId>) -> Vec<WindowSnapshot> {
    cx.global::<AppState>()
        .windows
        .iter()
        .filter(|w| Some(AnyWindowHandle::from(**w).window_id()) != exclude)
        .filter_map(|w| w.read(cx).ok())
        .filter_map(|bw| bw.session_snapshot(include_closing))
        .collect()
}

pub(crate) fn save_session(cx: &mut App, snapshots: Vec<WindowSnapshot>) {
    let state = cx.global::<AppState>();
    if snapshots.is_empty() {
        return;
    }
    if let Some(storage) = &state.storage {
        storage.save_session(SessionSnapshot::new(snapshots));
    }
}

/// Schedule a session save ~1.5 s from the first change (leading-edge debounce: a
/// stream of changes cannot postpone the save indefinitely). No polling.
pub(crate) fn mark_session_dirty(cx: &mut App) {
    // Every tab or window change: "Forget me" checks which sites are still open (D-034).
    crate::forget::schedule(cx);
    let state = cx.global_mut::<AppState>();
    if state.storage.is_none() || state.save_pending || state.quitting {
        return;
    }
    state.save_pending = true;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(SESSION_SAVE_DELAY).await;
        let _ = cx.update(|cx| {
            cx.global_mut::<AppState>().save_pending = false;
            if !cx.global::<AppState>().quitting {
                let snaps = collect_snapshots(cx, false, None);
                save_session(cx, snaps);
            }
        });
    })
    .detach();
}

/// Background persistence of the settings file. `update_settings` applies a change in memory at
/// once and queues the snapshot here; one thread writes it (temp file + rename, as
/// `Settings::save` does) and coalesces: while a write is in progress newer snapshots replace
/// older ones per file, so a slider drag costs a handful of writes, none on the UI thread.
/// `flush` blocks until everything queued is on disk (quit paths).
pub(crate) mod settings_writer {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};

    use veil_core::settings::Settings;

    enum Msg {
        Save(PathBuf, Box<Settings>),
        Flush(Sender<()>),
    }

    static TX: OnceLock<Sender<Msg>> = OnceLock::new();

    fn sender() -> &'static Sender<Msg> {
        TX.get_or_init(|| {
            let (tx, rx) = channel::<Msg>();
            let spawned = std::thread::Builder::new().name("settings-writer".into()).spawn(move || {
                while let Ok(first) = rx.recv() {
                    let mut latest: HashMap<PathBuf, Box<Settings>> = HashMap::new();
                    let mut acks = Vec::new();
                    let mut take = |m: Msg, latest: &mut HashMap<PathBuf, Box<Settings>>| match m {
                        Msg::Save(p, s) => {
                            latest.insert(p, s);
                        }
                        Msg::Flush(a) => acks.push(a),
                    };
                    take(first, &mut latest);
                    while let Ok(m) = rx.try_recv() {
                        take(m, &mut latest);
                    }
                    for (path, s) in latest {
                        if let Err(e) = s.save(&path) {
                            tracing::error!("saving settings failed: {e}");
                        }
                    }
                    for a in acks {
                        let _ = a.send(());
                    }
                }
            });
            if let Err(e) = spawned {
                tracing::error!("settings writer thread failed to start: {e}");
            }
            tx
        })
    }

    /// Queues `settings` to be written to `path` (the latest queued snapshot per file wins).
    pub(crate) fn queue(path: PathBuf, settings: Settings) {
        if sender().send(Msg::Save(path.clone(), Box::new(settings.clone()))).is_err() {
            // The writer is gone: write here rather than lose the change.
            if let Err(e) = settings.save(&path) {
                tracing::error!("saving settings failed: {e}");
            }
        }
    }

    /// Waits (up to 5 s) until everything queued so far is on disk.
    pub(crate) fn flush() {
        let (ack, done) = channel();
        if sender().send(Msg::Flush(ack)).is_ok() {
            let _ = done.recv_timeout(std::time::Duration::from_secs(5));
        }
    }
}
