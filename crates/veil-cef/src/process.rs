//! Process entry: subprocess dispatch, CEF initialization and shutdown.

use std::path::PathBuf;

use cef::*;
use std::sync::Arc;

use veil_engine::{EventReceiver, PrivacyConfig, RequestFilter};

use crate::engine::{CefEngine, Shared};

/// Startup options for the browser process.
pub struct RunOptions {
    /// Root of all persistent browser data (profiles live in subdirectories).
    pub user_data_root: PathBuf,
    /// Directory name of the default profile under `user_data_root`.
    pub default_profile: String,
    /// Opaque background colour (0xAARRGGBB) painted by Chromium before content.
    pub background_color: u32,
    /// Filter consulted for every sub-resource request (None = no filtering).
    pub request_filter: Option<Arc<dyn RequestFilter>>,
    /// Privacy prefs applied to every storage context at creation.
    pub privacy: PrivacyConfig,
    /// Page translation (D-036): the bundled engine folder and the downloaded models folder.
    /// None = translation is not available.
    pub translate: Option<(PathBuf, PathBuf)>,
    /// Protected content (DRM, D-038): runs Chromium's component updater (Widevine). Read once at
    /// start; off = no component downloads at all.
    pub protected_content: bool,
}

impl RunOptions {
    /// Options without content blocking and with default privacy prefs.
    pub fn new(user_data_root: PathBuf, default_profile: impl Into<String>, background_color: u32) -> Self {
        Self {
            user_data_root,
            default_profile: default_profile.into(),
            background_color,
            request_filter: None,
            privacy: PrivacyConfig::default(),
            translate: None,
            protected_content: false,
        }
    }

    pub fn with_translation(mut self, engine_dir: PathBuf, models_dir: PathBuf) -> Self {
        self.translate = Some((engine_dir, models_dir));
        self
    }

    pub fn with_request_filter(mut self, filter: Arc<dyn RequestFilter>) -> Self {
        self.request_filter = Some(filter);
        self
    }

    pub fn with_privacy(mut self, privacy: PrivacyConfig) -> Self {
        self.privacy = privacy;
        self
    }

    pub fn with_protected_content(mut self, on: bool) -> Self {
        self.protected_content = on;
        self
    }
}

/// Command-line switches that weaken isolation or security. VEIL refuses to start
/// a normal browsing session when any of them is present. See docs/SECURITY.md.
const FORBIDDEN_SWITCHES: &[&str] = &[
    "--no-sandbox",
    "--single-process",
    "--disable-web-security",
    "--disable-site-isolation-trials",
    "--ignore-certificate-errors",
    "--ignore-certificate-errors-spki-list",
    "--allow-running-insecure-content",
    "--disable-gpu-sandbox",
    "--allow-file-access-from-files",
    "--remote-debugging-port",
    "--remote-debugging-pipe",
    "--enable-logging=stderr",
    "--user-data-dir",
    "--load-extension",
];

/// Entry point for every VEIL process.
///
/// * Subprocesses: runs the subprocess and returns its exit code.
/// * Browser process: initializes CEF, calls `ui` on the current (main) thread
///   with the engine handle, and shuts CEF down once `ui` returns.
///
/// `sandbox_info` is the pointer provided by CEF's bootstrap executable.
///
/// # Safety
/// `instance` must be this process's module instance and `sandbox_info` the
/// value received from the bootstrap (or null when unsandboxed, which is only
/// valid for development builds that are never used for browsing).
pub unsafe fn run(
    instance: sys::HINSTANCE,
    sandbox_info: *mut u8,
    options: impl FnOnce() -> Result<RunOptions, String>,
    ui: impl FnOnce(CefEngine, EventReceiver),
) -> i32 {
    // Must precede any other CEF call: selects the CEF C API version we were built against.
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    let main_args = MainArgs { instance };
    let mut app = crate::engine::new_app(None);

    // Subprocesses (renderer, gpu, utility...) return here with their exit code.
    let code = execute_process(Some(&main_args), Some(&mut app), sandbox_info);
    if code >= 0 {
        return code;
    }

    // ---- Browser process from here on. ----
    if let Some(bad) = forbidden_switch() {
        crate::win::fatal_message(&format!(
            "Unlisted refused to start because the command line contains \"{bad}\", which \
             disables a security protection.\n\nRemove the switch and start Unlisted again."
        ));
        return 2;
    }
    if sandbox_info.is_null() {
        // A null sandbox_info means we were not launched through the bootstrap
        // executable. Never browse without the sandbox.
        crate::win::fatal_message(
            "Unlisted must be started through Unlisted.exe so that the Chromium sandbox is active.",
        );
        return 3;
    }

    // A restart (D-038): the previous instance must be gone before CEF starts here.
    if let Some(pid) = wait_pid_arg() {
        crate::win::wait_for_exit(pid, 30_000);
    }

    let opts = match options() {
        Ok(o) => o,
        Err(message) => {
            crate::win::fatal_message(&message);
            return 6;
        }
    };
    if let Some((engine, models)) = opts.translate.clone() {
        crate::translate::set_paths(engine, models);
    }
    let default_cache = opts.user_data_root.join(&opts.default_profile);
    if let Err(e) = std::fs::create_dir_all(&default_cache) {
        crate::win::fatal_message(&format!("Cannot create the profile directory: {e}"));
        return 4;
    }

    let (events_tx, events_rx) = veil_engine::event_channel();
    let shared = Shared::new(
        events_tx,
        opts.user_data_root.clone(),
        opts.default_profile.clone(),
        opts.request_filter.clone(),
        opts.privacy.clone(),
        opts.protected_content,
    );
    let mut app = crate::engine::new_app(Some(shared.clone()));

    let settings = Settings {
        no_sandbox: 0,
        multi_threaded_message_loop: 1,
        root_cache_path: CefString::from(opts.user_data_root.to_string_lossy().as_ref()),
        cache_path: CefString::from(default_cache.to_string_lossy().as_ref()),
        persist_session_cookies: 0,
        log_file: CefString::from(
            opts.user_data_root.join("engine.log").to_string_lossy().as_ref(),
        ),
        log_severity: LogSeverity::WARNING,
        // Never expose a remote debugging port.
        remote_debugging_port: 0,
        background_color: opts.background_color,
        ..Default::default()
    };

    if initialize(Some(&main_args), Some(&settings), Some(&mut app), sandbox_info) != 1 {
        // A second launch: the running instance received our command line through CEF's
        // process singleton (`on_already_running_app_relaunch`). Nothing to report.
        if get_exit_code() == sys::cef_resultcode_t::CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED as i32 {
            tracing::info!("handed the command line to the running instance");
            return 0;
        }
        crate::win::fatal_message(
            "The browser engine failed to initialize. Another Unlisted instance may be using \
             the same profile.",
        );
        return 5;
    }
    tracing::info!(chromium = %chromium_version(), "CEF initialized (sandboxed, multi-threaded loop)");

    // Addresses on our own command line open after the session is restored (the UI handles
    // the event once its first window exists). Only validated http/https/file/veil addresses.
    let args: Vec<String> = std::env::args().collect();
    let urls = crate::launch::urls_from_args(&args, None);
    if !urls.is_empty() {
        shared.emit(veil_engine::EngineEvent::ExternalOpen { urls });
    }

    ui(CefEngine::new(shared), events_rx);

    // All views must be closed before shutdown; the UI guarantees this by waiting
    // for EngineEvent::AllViewsClosed before quitting.
    shutdown();
    tracing::info!("CEF shut down");
    0
}

/// `--veil-wait-pid=<pid>` on our command line.
fn wait_pid_arg() -> Option<u32> {
    let prefix = format!("{}=", veil_engine::WAIT_PID_SWITCH);
    std::env::args().skip(1).find_map(|a| a.strip_prefix(&prefix).and_then(|v| v.parse().ok()))
}

fn forbidden_switch() -> Option<String> {
    std::env::args().skip(1).find_map(|arg| {
        let lower = arg.to_ascii_lowercase();
        FORBIDDEN_SWITCHES
            .iter()
            .find(|s| lower == **s || lower.starts_with(&format!("{s}=")))
            .map(|s| s.to_string())
    })
}

/// "major.minor.build.patch" of the embedded Chromium.
pub fn chromium_version() -> String {
    format!(
        "{}.{}.{}.{}",
        sys::CHROME_VERSION_MAJOR,
        sys::CHROME_VERSION_MINOR,
        sys::CHROME_VERSION_BUILD,
        sys::CHROME_VERSION_PATCH
    )
}

#[cfg(test)]
mod tests {
    use super::FORBIDDEN_SWITCHES;

    /// The switches VEIL adds itself never include one it refuses on the command line.
    #[test]
    fn own_switches_are_not_forbidden() {
        let mut own: Vec<&str> = crate::state::BROWSER_SWITCHES.iter().map(|(s, _)| *s).collect();
        for drm in [false, true] {
            own.extend(crate::protected::browser_switches(drm).into_iter().map(|(s, _)| s));
        }
        for name in own {
            let flag = format!("--{name}");
            assert!(!FORBIDDEN_SWITCHES.contains(&flag.as_str()), "{flag} is forbidden");
        }
        // Gemini in Chrome's service worker (an extension renderer at every start) stays off.
        assert!(
            crate::state::BROWSER_SWITCHES
                .contains(&("disable-component-extensions-with-background-pages", None))
        );
    }
}
