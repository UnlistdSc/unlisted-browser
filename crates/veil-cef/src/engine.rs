//! Engine handle (any thread) and the CEF App / browser-process handler.

use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use cef::*;
use parking_lot::Mutex;
use veil_engine::{
    EngineCommand, EngineEvent, EngineHandle, EventSender, KeyChord, PrivacyConfig, RequestFilter,
};

/// State shared between the UI thread (producer) and the CEF UI thread (consumer).
/// Contains no CEF objects, so it is `Send + Sync`.
pub(crate) struct Shared {
    queue: Mutex<VecDeque<EngineCommand>>,
    drain_scheduled: AtomicBool,
    context_ready: AtomicBool,
    events: EventSender,
    pub(crate) user_data_root: PathBuf,
    pub(crate) default_profile: String,
    /// Chords the UI wants delivered as [`EngineEvent::Shortcut`] when web content is focused.
    pub(crate) shortcuts: Mutex<HashSet<KeyChord>>,
    /// Consulted on the IO thread for sub-resource requests.
    pub(crate) request_filter: Option<Arc<dyn RequestFilter>>,
    /// Current privacy configuration; applied to every context at creation.
    pub(crate) privacy: Mutex<PrivacyConfig>,
    /// Shields configuration and session state (D-033).
    pub(crate) shields: crate::shields::Shields,
    /// Protected content (DRM) for this process (D-038); fixed at start.
    pub(crate) protected_content: bool,
}

impl Shared {
    pub(crate) fn new(
        events: EventSender,
        user_data_root: PathBuf,
        default_profile: String,
        request_filter: Option<Arc<dyn RequestFilter>>,
        privacy: PrivacyConfig,
        protected_content: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::new(VecDeque::new()),
            drain_scheduled: AtomicBool::new(false),
            context_ready: AtomicBool::new(false),
            events,
            user_data_root,
            default_profile,
            shortcuts: Mutex::new(HashSet::new()),
            request_filter,
            privacy: Mutex::new(privacy),
            shields: crate::shields::Shields::new(),
            protected_content,
        })
    }

    pub(crate) fn emit(&self, event: EngineEvent) {
        // Unbounded channel: only fails if the UI has dropped the receiver (shutting down).
        let _ = self.events.try_send(event);
    }

    fn schedule_drain(self: &Arc<Self>) {
        if !self.context_ready.load(Ordering::Acquire) {
            return; // on_context_initialized drains everything queued so far.
        }
        if !self.drain_scheduled.swap(true, Ordering::AcqRel) {
            let mut task = DrainTask::new(self.clone());
            post_task(ThreadId::UI, Some(&mut task));
        }
    }

    /// Runs on the CEF UI thread.
    fn drain(self: &Arc<Self>) {
        debug_assert_ne!(currently_on(ThreadId::UI), 0);
        self.drain_scheduled.store(false, Ordering::Release);
        loop {
            // Pop one at a time: applying a command may re-enter `send` (never holds the lock).
            let Some(cmd) = self.queue.lock().pop_front() else { break };
            crate::state::apply(self, cmd);
        }
    }
}

/// Cloneable, thread-safe handle the UI uses to drive the engine.
#[derive(Clone)]
pub struct CefEngine {
    shared: Arc<Shared>,
}

impl CefEngine {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// Replace the set of browser shortcuts intercepted while web content is focused.
    pub fn set_shortcuts(&self, chords: impl IntoIterator<Item = KeyChord>) {
        *self.shared.shortcuts.lock() = chords.into_iter().collect();
    }
}

impl EngineHandle for CefEngine {
    fn send(&self, command: EngineCommand) {
        // Shortcut set is read by the keyboard handler; no CEF call needed.
        if let EngineCommand::SetShortcuts(chords) = command {
            *self.shared.shortcuts.lock() = chords.into_iter().collect();
            return;
        }
        self.shared.queue.lock().push_back(command);
        self.shared.schedule_drain();
    }
}

wrap_task! {
    struct DrainTask {
        shared: Arc<Shared>,
    }

    impl Task {
        fn execute(&self) {
            self.shared.drain();
        }
    }
}

wrap_app! {
    pub(crate) struct VeilApp {
        shared: Option<Arc<Shared>>,
    }

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Browser process only (empty process type).
            let is_browser = process_type.map(|t| t.to_string().is_empty()).unwrap_or(true);
            let (true, Some(cl)) = (is_browser, command_line) else { return };
            // Component updater and optional components (D-038). `new_app(None)` (child
            // processes) never gets here with a browser command line.
            let protected = self.shared.as_ref().is_some_and(|s| s.protected_content);
            let dynamic = crate::protected::browser_switches(protected);
            for (switch, value) in crate::state::BROWSER_SWITCHES.iter().copied().chain(dynamic) {
                match value {
                    Some(v) => cl.append_switch_with_value(Some(&CefString::from(switch)), Some(&CefString::from(v))),
                    None => cl.append_switch(Some(&CefString::from(switch))),
                }
            }
        }

        // Every process registers VEIL's own schemes the same way (page translation, D-036).
        fn on_register_custom_schemes(&self, registrar: Option<&mut SchemeRegistrar>) {
            if let Some(r) = registrar {
                crate::translate::register_scheme(r);
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            self.shared.clone().map(VeilBrowserProcessHandler::new)
        }

        // Only renderer processes ask for it (fingerprinting protection, D-033).
        fn render_process_handler(&self) -> Option<RenderProcessHandler> {
            Some(crate::farble::new_handler())
        }
    }
}

pub(crate) fn new_app(shared: Option<Arc<Shared>>) -> App {
    VeilApp::new(shared)
}

wrap_browser_process_handler! {
    struct VeilBrowserProcessHandler {
        shared: Arc<Shared>,
    }

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            tracing::debug!("CEF context initialized");
            self.shared.context_ready.store(true, Ordering::Release);
            self.shared.drain();
        }

        /// A second `Unlisted.exe` was started with the same profile: CEF's process singleton
        /// hands its command line to this (the running) instance and the second process exits.
        /// Runs on the CEF UI thread; only plain strings leave it, as an engine event.
        fn on_already_running_app_relaunch(
            &self,
            command_line: Option<&mut CommandLine>,
            current_directory: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            let args = command_line.map(|cl| command_line_args(cl)).unwrap_or_default();
            let cwd = current_directory.map(|d| PathBuf::from(d.to_string()));
            let urls = crate::launch::urls_from_args(&args, cwd.as_deref());
            tracing::info!(count = urls.len(), "second launch relayed to the running instance");
            // No addresses: the UI just brings a window to the front.
            self.shared.emit(EngineEvent::ExternalOpen { urls });
            1
        }

        /// Renderers start with the Shields fingerprinting configuration (seed and per-site
        /// levels; changes follow as process messages).
        fn on_before_child_process_launch(&self, command_line: Option<&mut CommandLine>) {
            let Some(cl) = command_line else { return };
            let kind = crate::filter::userfree(cl.switch_value(Some(&CefString::from("type"))));
            if kind == "renderer" {
                let fp = self.shared.shields.fp_encoded();
                cl.append_switch_with_value(Some(&CefString::from(crate::shields::FP_SWITCH)), Some(&CefString::from(fp.as_str())));
                if !self.shared.protected_content {
                    cl.append_switch(Some(&CefString::from(crate::protected::DRM_OFF_SWITCH)));
                }
            }
        }
    }
}

/// The arguments of a CEF command line (program first), as plain strings. Read from the
/// command-line string: the string-list accessors of the bindings crash in libcef.
fn command_line_args(cl: &CommandLine) -> Vec<String> {
    // The string comes with a trailing NUL.
    let line = crate::filter::userfree(cl.command_line_string());
    crate::launch::split_command_line(line.trim_end_matches('\0'))
}
