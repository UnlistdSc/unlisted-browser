//! Profiles (D-032), UI side: which profile this process runs, the list of profiles, and the
//! actions the toolbar avatar menu, the command bar and Settings → Profiles share.
//!
//! One profile per process: opening another profile starts `veil.exe --veil-profile=<id>`. A
//! profile that is already open receives that launch through its own process singleton and
//! brings a window to the front.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{App, Div, FontWeight, Global, Hsla, ParentElement, SharedString, Styled, div, px};
use veil_core::profiles::{self, DEFAULT_ID, Profile, ProfileColor, Registry};

pub(crate) struct ProfilesState {
    base: PathBuf,
    current: String,
    list: Registry,
    /// Profiles whose process was running at the last refresh (this one included).
    open: HashSet<String>,
}

impl Global for ProfilesState {}

pub(crate) fn init(cx: &mut App, base: PathBuf, current: String) {
    cx.set_global(ProfilesState { base, current, list: Registry::default(), open: HashSet::new() });
    let _ = refresh(cx);
}

fn state(cx: &App) -> Option<&ProfilesState> {
    cx.try_global::<ProfilesState>()
}

/// Re-reads the list and which profiles are open (another profile may have changed them).
/// `true` when something changed.
pub(crate) fn refresh(cx: &mut App) -> bool {
    let Some(s) = cx.try_global::<ProfilesState>() else { return false };
    let list = Registry::load(&s.base);
    let mut open: HashSet<String> = list
        .profiles()
        .iter()
        .filter(|p| profiles::in_use(&profiles::data_root(&s.base, &p.id)))
        .map(|p| p.id.clone())
        .collect();
    open.insert(s.current.clone());
    let s = cx.global_mut::<ProfilesState>();
    let changed = s.list != list || s.open != open;
    s.list = list;
    s.open = open;
    changed
}

/// The profile of this process (the first profile when the list does not name it).
pub(crate) fn current(cx: &App) -> Profile {
    state(cx)
        .and_then(|s| s.list.get(&s.current).cloned())
        .or_else(|| Registry::default().profiles().first().cloned())
        .unwrap_or_else(|| Profile { id: DEFAULT_ID.into(), name: "Main".into(), color: ProfileColor::Slate })
}

pub(crate) fn current_id(cx: &App) -> String {
    state(cx).map_or_else(|| DEFAULT_ID.to_owned(), |s| s.current.clone())
}

pub(crate) fn list(cx: &App) -> Vec<Profile> {
    state(cx).map_or_else(|| Registry::default().profiles().to_vec(), |s| s.list.profiles().to_vec())
}

pub(crate) fn is_open(cx: &App, id: &str) -> bool {
    state(cx).is_some_and(|s| s.open.contains(id))
}

pub(crate) fn color(c: ProfileColor) -> Hsla {
    gpui::rgb(c.rgb()).into()
}

/// A round avatar: the profile's initial, white on its colour. `text` is the caller's type size.
pub(crate) fn avatar(p: &Profile, size: f32, text: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color(p.color))
        .text_color(gpui::white())
        .text_size(px(text))
        .line_height(px(size))
        .font_weight(FontWeight::SEMIBOLD)
        .child(SharedString::from(p.initial()))
}

/// Opens a profile in its own process (a running one brings its window to the front).
pub(crate) fn open(cx: &mut App, id: &str) -> Result<(), String> {
    let Some(s) = state(cx) else { return Err("Profiles are not available.".into()) };
    if id == s.current {
        return Ok(());
    }
    if s.list.get(id).is_none() {
        return Err(profiles::ProfileError::NotFound.to_string());
    }
    let exe = std::env::current_exe().map_err(|e| format!("Unlisted could not find its program file: {e}"))?;
    let mut cmd = std::process::Command::new(exe);
    if id != DEFAULT_ID {
        cmd.arg(format!("{}={id}", profiles::SWITCH));
    }
    // Test-run variables are this process's own: the other profile restores its own session,
    // and a test dump (debug builds) goes to a file of its own.
    cmd.env_remove("VEIL_START_URLS");
    if let Some(state) = std::env::var_os("VEIL_TEST_STATE") {
        cmd.env("VEIL_TEST_STATE", PathBuf::from(state).with_file_name(format!("ui-state-{id}.json")));
    }
    cmd.spawn().map_err(|e| format!("The profile could not be opened: {e}"))?;
    tracing::info!(profile = %id, "opened another profile");
    Ok(())
}

fn base(cx: &App) -> Result<PathBuf, String> {
    state(cx).map(|s| s.base.clone()).ok_or_else(|| "Profiles are not available.".to_owned())
}

pub(crate) fn create(cx: &mut App, name: &str, color: ProfileColor) -> Result<Profile, String> {
    let p = profiles::create(&base(cx)?, name, color).map_err(|e| e.to_string())?;
    tracing::info!(profile = %p.id, "profile created");
    let _ = refresh(cx);
    Ok(p)
}

pub(crate) fn rename(cx: &mut App, id: &str, name: &str) -> Result<(), String> {
    let r = profiles::rename(&base(cx)?, id, name).map_err(|e| e.to_string());
    let _ = refresh(cx);
    r
}

pub(crate) fn set_color(cx: &mut App, id: &str, color: ProfileColor) -> Result<(), String> {
    let r = profiles::set_color(&base(cx)?, id, color).map_err(|e| e.to_string());
    let _ = refresh(cx);
    r
}

/// Deletes a profile and its data; the folder is removed on a background thread.
pub(crate) fn delete(cx: &mut App, id: &str) -> Result<(), String> {
    let current = current_id(cx);
    let r = profiles::delete(&base(cx)?, id, &current).map_err(|e| e.to_string());
    let _ = refresh(cx);
    let trash = r?;
    tracing::info!(profile = %id, "profile deleted");
    if let Some(dir) = trash {
        std::thread::Builder::new()
            .name("veil-profile-delete".into())
            .spawn(move || {
                if let Err(e) = std::fs::remove_dir_all(&dir) {
                    tracing::warn!("a deleted profile's folder is left for the next start: {e}");
                }
            })
            .ok();
    }
    Ok(())
}

/// The colour a new profile gets by default.
pub(crate) fn next_color(cx: &App) -> ProfileColor {
    let used: Vec<ProfileColor> = list(cx).iter().map(|p| p.color).collect();
    ProfileColor::next_free(&used)
}
