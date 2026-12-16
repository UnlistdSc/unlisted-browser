//! Unlisted desktop entry point (internal crate name `veil-desktop`, D-040).
//!
//! `Unlisted.exe` is CEF's `bootstrap.exe`: it creates the Windows sandbox and calls
//! [`RunWinMain`] in this DLL (`Unlisted.dll`) for the browser process *and* every subprocess.

mod paths;
#[cfg(feature = "alloc-stats")]
mod alloc_stats;

/// Diagnostics builds only: counts live Rust heap bytes (docs/PERFORMANCE.md).
#[cfg(feature = "alloc-stats")]
#[global_allocator]
static ALLOC: alloc_stats::Counting = alloc_stats::Counting;

use std::sync::Arc;

use veil_cef::{CefEngine, RunOptions};
use veil_core::profiles;
use veil_core::settings::Settings;
use veil_engine::EventReceiver;
use veil_storage::{ProfileStore, StorageWorker};
use veil_privacy::ContentBlocker;
use veil_ui::Services;

/// Process-wide content blocker, shared by the engine's IO threads (filter) and
/// the UI (settings hook). Starts empty; lists load on a background thread.
static BLOCKER: std::sync::OnceLock<Arc<ContentBlocker>> = std::sync::OnceLock::new();

fn blocker() -> Arc<ContentBlocker> {
    BLOCKER.get_or_init(|| Arc::new(ContentBlocker::empty())).clone()
}

/// CEF `background_color`, 0xAARRGGBB: the canvas of every page that declares no background
/// of its own (and the view before the first paint). It must be the web default, white, as in
/// Chrome: the dark window colour made unstyled pages unreadable (black text on #101113).
/// VEIL's own surfaces never show it: the new-tab and internal pages are native.
///
/// It also fills the page area between the commit of a cross-origin navigation in a new
/// renderer and that page's first frame, when the old page had no user activation (typed
/// address, bookmark, back/forward, script redirect): Chromium holds the old page only for
/// same-origin navigations or after a click or key press in it (anti-spoofing; no switch turns
/// this off since the feature flag was removed, as in Chrome). Measured 2026-12-14.
const BACKGROUND: u32 = 0xFFFF_FFFF;

/// Called by CEF's bootstrap executable.
///
/// # Safety
/// Called exactly once per process by the bootstrap with a valid module handle
/// and the bootstrap's sandbox information pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn RunWinMain(
    instance: cef::sys::HINSTANCE,
    _command_line: *const u16,
    _show_command: i32,
    sandbox_info: *mut u8,
) -> i32 {
    // SAFETY: forwarded verbatim from the bootstrap (see function docs).
    unsafe {
        veil_cef::run(
            instance,
            sandbox_info,
            || {
                let base = paths::user_data_root();
                let chosen = choose_profile(&base);
                // A refused profile still logs, to the base folder.
                init_logging(chosen.as_ref().map_or(&base, |(_, root)| root));
                paths::log_data_folder();
                let (id, root) = chosen.inspect_err(|e| tracing::error!("{e}"))?;
                tracing::info!(profile = %id, "profile chosen");
                // Read before the engine starts: it decides whether Chromium's component
                // updater runs at all (D-038). The UI loads the same file again later.
                let protected = Settings::load(&profiles::veil_dir(&base, &id).join("settings.toml")).privacy.protected_content;
                tracing::info!(protected_content = protected, "component updater {}", if protected { "on" } else { "off" });
                let _ = PROFILE.set(id);
                let opts = RunOptions::new(root, "Default", BACKGROUND)
                    .with_request_filter(blocker())
                    .with_protected_content(protected);
                Ok(match paths::translation() {
                    Some((engine, models)) => opts.with_translation(engine, models),
                    None => opts,
                })
            },
            run_ui,
        )
    }
}

/// The profile this browser process runs (D-032), set once before CEF starts.
static PROFILE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The profile named on the command line (the first profile without the switch) and its
/// Chromium root folder. An invalid or unknown id is refused: VEIL never opens a guessed folder.
fn choose_profile(base: &std::path::Path) -> Result<(String, std::path::PathBuf), String> {
    let args: Vec<String> = std::env::args().collect();
    let id = match profiles::id_from_args(&args) {
        None => profiles::DEFAULT_ID.to_owned(),
        Some(Ok(id)) => id,
        Some(Err(raw)) => return Err(format!("Unlisted cannot open the profile \"{raw}\": that is not a valid profile id.")),
    };
    if profiles::Registry::load(base).get(&id).is_none() {
        return Err(format!("The Unlisted profile \"{id}\" does not exist. It may have been deleted."));
    }
    Ok((id.clone(), profiles::data_root(base, &id)))
}

/// The lists turned off and the custom rules the blocker was last loaded with.
type ListChoice = (Vec<String>, Vec<String>);
static APPLIED_LISTS: std::sync::Mutex<Option<ListChoice>> = std::sync::Mutex::new(None);
/// Every list found by the last load (turned off ones included), for Settings.
static FILTER_LISTS: std::sync::Mutex<Vec<veil_ui::FilterListInfo>> = std::sync::Mutex::new(Vec::new());
/// Load generation: a load that a newer one overtook does not install its result.
static FILTER_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The user's own lists (`*.txt`).
fn user_filters_dir() -> std::path::PathBuf {
    paths::user_data_root().join("filters")
}

/// Rules of a list: lines that are not blank or comments.
fn rule_count(text: &str) -> usize {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('!') && !l.starts_with('[')).count()
}

/// Loads the bundled lists (next to Unlisted.exe) and the user's lists (`<user data>/filters`)
/// except `disabled`, plus `custom` rules, on a background thread. Parsing takes a moment: until
/// the first load finishes nothing is blocked (documented limitation).
fn load_filters(disabled: Vec<String>, custom: Vec<String>) {
    let generation = FILTER_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::Builder::new()
        .name("veil-filter-load".into())
        .spawn(move || {
            let mut found = Vec::new();
            let mut lists = Vec::new();
            let bundled = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("filters")));
            for (dir, is_bundled) in bundled.into_iter().map(|d| (d, true)).chain([(user_filters_dir(), false)]) {
                for (name, text) in veil_privacy::load_lists(&dir) {
                    found.push(veil_ui::FilterListInfo { name: name.clone(), bundled: is_bundled, rules: rule_count(&text) });
                    if !disabled.contains(&name) {
                        lists.push((name, text));
                    }
                }
            }
            if !custom.is_empty() {
                lists.push(("custom filters".to_owned(), custom.join("\n")));
            }
            let count = lists.len();
            let started = std::time::Instant::now();
            if FILTER_GEN.load(std::sync::atomic::Ordering::SeqCst) != generation {
                return;
            }
            // By value: the texts are not copied again while parsing (lower peak memory).
            blocker().reload_owned(lists);
            *FILTER_LISTS.lock().unwrap_or_else(|e| e.into_inner()) = found;
            tracing::info!(lists = count, ms = started.elapsed().as_millis() as u64, "content blocker loaded");
        })
        .ok();
}

/// Exceptions currently installed in the blocker (to remove stale ones on change).
static EXCEPTIONS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn init_logging(root: &std::path::Path) {
    use tracing_subscriber::{EnvFilter, fmt};
    let _ = std::fs::create_dir_all(root);
    // A second launch (relayed to the running instance, D-020) also runs this before it
    // exits: never truncate a log the running instance is writing (append; restart only
    // when the file has grown large).
    let path = root.join("veil.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    let filter = EnvFilter::try_from_env("VEIL_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    // Local file only. Never logs URLs at info level (privacy): see docs/SECURITY.md.
    let _ = fmt().with_env_filter(filter).with_ansi(false).with_writer(std::sync::Mutex::new(file)).try_init();
}

/// Builds the UI services (settings + storage under `<profile root>/Default/veil/`), runs the
/// UI until quit, then drains and stops the storage worker.
fn run_ui(engine: CefEngine, events: EventReceiver) {
    #[cfg(feature = "alloc-stats")]
    alloc_stats::start_logging();
    let profile = "Default".to_string();
    let base = paths::user_data_root();
    let profile_id = PROFILE.get().cloned().unwrap_or_else(|| profiles::DEFAULT_ID.to_owned());
    // Held until the process ends: other profiles see this one is open (and never delete it).
    let _instance = profiles::lock(&profiles::data_root(&base, &profile_id))
        .inspect_err(|e| tracing::warn!("cannot take the profile lock: {e}"))
        .ok();
    {
        let base = base.clone();
        std::thread::Builder::new().name("veil-profile-sweep".into()).spawn(move || profiles::sweep_deleted(&base)).ok();
    }
    let dir = profiles::veil_dir(&base, &profile_id);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("cannot create {}: {e}", dir.display());
    }
    let settings_path = dir.join("settings.toml");
    // Opened before the store creates veil.db: its presence means a profile from an earlier run.
    let existing_profile = dir.join("veil.db").exists();
    let settings = Settings::load_for_profile(&settings_path, existing_profile);

    let (worker, restored_session) = match ProfileStore::open(&dir) {
        Ok(store) => {
            let restored = store.load_session().unwrap_or_else(|e| {
                tracing::warn!("cannot load the last session: {e}");
                None
            });
            (Some(StorageWorker::spawn(store)), restored)
        }
        Err(e) => {
            tracing::error!("cannot open the profile store; history and sessions are disabled: {e}");
            (None, None)
        }
    };

    let on_settings: Arc<dyn Fn(&Settings) + Send + Sync> = Arc::new(|s: &Settings| {
        // The filter lists: loaded at startup and again when the lists turned off or the
        // custom rules change (D-034).
        let sh = &s.privacy.shields;
        let wanted = (sh.disabled_lists.clone(), sh.custom_filters.clone());
        let changed = {
            let mut applied = APPLIED_LISTS.lock().unwrap_or_else(|e| e.into_inner());
            let changed = applied.as_ref() != Some(&wanted);
            if changed {
                *applied = Some(wanted.clone());
            }
            changed
        };
        if changed {
            load_filters(wanted.0, wanted.1);
        }
        let b = blocker();
        // Which sites are filtered, and how strictly, is the engine's Shields configuration
        // (D-033): with blocking off by default a site can still turn it on.
        b.set_enabled(true);
        // Re-sync exceptions: remove stale ones, add current ones.
        let current: std::collections::HashSet<&str> = s.privacy.blocking_exceptions.iter().map(String::as_str).collect();
        for host in EXCEPTIONS.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            if !current.contains(host.as_str()) {
                b.remove_exception(&host);
            }
        }
        let mut known = EXCEPTIONS.lock().unwrap_or_else(|e| e.into_inner());
        for host in &s.privacy.blocking_exceptions {
            b.add_exception(host);
            known.push(host.clone());
        }
    });

    let services = Services {
        settings,
        settings_path,
        storage: worker.as_ref().map(StorageWorker::handle),
        restored_session,
        profile,
        profile_id,
        profiles_base: base,
        on_settings: Some(on_settings),
        filters: Some(veil_ui::FilterLists {
            list: Arc::new(|| FILTER_LISTS.lock().unwrap_or_else(|e| e.into_inner()).clone()),
            user_dir: user_filters_dir(),
        }),
        engine_version: format!("Chromium {}", veil_cef::chromium_version()),
        translate_models: paths::translation().map(|(_, models)| models),
    };
    #[cfg(feature = "ui-test-hooks")]
    veil_ui::test_hooks::set_engine_probe(veil_cef::pending_context_menus);
    veil_ui::run(Arc::new(engine), events, services);
    if let Some(w) = worker {
        w.shutdown();
    }
}
