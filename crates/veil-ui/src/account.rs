//! Optional Unlisted account (D-042): sign in with an unlisted mail address to keep this
//! profile's settings, bookmarks and history in the account, end-to-end encrypted
//! (`veil-account`). Nobody is asked to sign in; signed out, nothing here touches the network.
//!
//! ## API (UI thread, all cheap and non-blocking)
//! - [`status`] — snapshot for `render`.
//! - [`sign_in`] / [`submit_second_factor`] / [`cancel_sign_in`] / [`sign_out`] /
//!   [`sync_now`] / [`replace_server_copy`] — fire and forget; network, Argon2 and storage run on
//!   the `veil-account` thread and every change comes back through the UI thread.
//! - Observing: each status change updates the [`Account`] global, so
//!   `cx.observe_global::<crate::account::Account>(|this, cx| ..)` fires (also from a view's
//!   `Context`), and calls `cx.refresh_windows()`, so a view that reads [`status`] in `render`
//!   is already up to date without subscribing. [`observe`] is the App-level shorthand.
//!
//! ## Flow
//! - `sign_in` → `Busy` → `NeedsSecondFactor` (2FA accounts: [`submit_second_factor`] with the
//!   6-digit code or a recovery code) → `SignedIn`, or `Error(text)` (wrong password, rate
//!   limit, offline). A wrong code gives `Error` and [`submit_second_factor`] may be called
//!   again. While a second factor is awaited the password is held in memory only
//!   (zeroized on cancel/success, dropped after 10 minutes).
//! - Signed in: pull + merge at sign-in and ~10 s after startup; local changes (settings,
//!   bookmarks, history; checked once a minute) are sent at most once a minute; at exit a
//!   pending change is sent with a bounded wait of 2 s; [`sync_now`] any time.
//! - Problems stay signed in: `Offline` (retried with backoff 30 s → 15 min), `SessionExpired`
//!   (no more syncing until [`sign_in`] again — a failed re-sign-in shows `Error`, and
//!   [`cancel_sign_in`] returns to the signed-in state), `CannotDecrypt` (the account copy was
//!   written with another password: sign in again with the current password, or
//!   [`replace_server_copy`]), `Server(text)`.
//! - [`sign_out`]: server logout, credentials + `account.json` + deletion records removed from
//!   this computer; local bookmarks, history and settings stay.

// The entry points stay even while the Account page (Settings) does not call all of them yet.
#![allow(dead_code)]

use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use gpui::{App, Global, Subscription};

use veil_account::engine::{self, Ctx, LocalStore, Session, SyncOptions};
use veil_account::{Error, JsonValue as Value, Zeroizing, api, secrets};
use veil_core::settings::Settings;
use veil_storage::StorageHandle;

use crate::app::AppState;

const STARTUP_DELAY: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_secs(60);
const QUIT_WAIT: Duration = Duration::from_secs(2);
const SECOND_FACTOR_TTL: Duration = Duration::from_secs(10 * 60);
const BACKOFF_MIN: Duration = Duration::from_secs(30);
const BACKOFF_MAX: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountStatus {
    SignedOut,
    /// Signing in (password check, key derivation) or signing out.
    Busy,
    /// The account has two-factor authentication: call [`submit_second_factor`] with the
    /// 6-digit code or a recovery code, or [`cancel_sign_in`].
    NeedsSecondFactor,
    SignedIn(SignedInInfo),
    /// The last sign-in attempt failed; the text is for the user. Signed out otherwise (or, after
    /// a failed re-sign-in of an expired session, [`cancel_sign_in`] goes back to `SignedIn`).
    Error(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedInInfo {
    /// Lower-case `name@domain`.
    pub address: String,
    pub last_sync: Option<SystemTime>,
    pub syncing: bool,
    pub problem: Option<SyncProblem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncProblem {
    /// No connection; retried with backoff.
    Offline,
    /// The server ended the session: offer "Sign in again" (call [`sign_in`]).
    SessionExpired,
    /// The account copy was encrypted with another password (e.g. changed through recovery):
    /// offer signing in again, or [`replace_server_copy`].
    CannotDecrypt,
    /// Anything else, as text for the user.
    Server(String),
}

/// The service's state (a GPUI global). Observe it with `cx.observe_global::<Account>(..)`.
#[derive(Default)]
pub struct Account {
    status: Option<AccountStatus>,
    tx: Option<mpsc::Sender<Cmd>>,
}

impl Global for Account {}

enum Cmd {
    SignIn { login: String, password: Zeroizing<String>, settings: Box<Settings> },
    SecondFactor(Zeroizing<String>),
    CancelSignIn,
    SignOut { delete_server_copy: bool },
    SyncNow { replace_server: bool },
    Settings(Box<Settings>),
    Quit(mpsc::Sender<()>),
}

enum Event {
    Status(AccountStatus),
    /// Synced settings from the account (`settings_sync::view` form).
    ApplySettings(Value),
}

// ---- public API ---------------------------------------------------------------------------------

pub fn status(cx: &App) -> AccountStatus {
    cx.try_global::<Account>().and_then(|a| a.status.clone()).unwrap_or(AccountStatus::SignedOut)
}

fn send(cx: &App, cmd: Cmd) -> bool {
    cx.try_global::<Account>().and_then(|a| a.tx.as_ref()).is_some_and(|tx| tx.send(cmd).is_ok())
}

fn set_status(cx: &mut App, s: AccountStatus) {
    cx.default_global::<Account>().status = Some(s);
    cx.refresh_windows();
}

/// `login`: `name@domain` or a bare `name` (→ `name@unlistd.xyz`).
pub fn sign_in(cx: &mut App, login: String, password: String) {
    let password = Zeroizing::new(password);
    if let Err(e) = api::normalize_login(&login) {
        set_status(cx, AccountStatus::Error(e));
        return;
    }
    if password.is_empty() {
        set_status(cx, AccountStatus::Error("Enter your password.".into()));
        return;
    }
    let settings = Box::new(crate::app::settings(cx).clone());
    if send(cx, Cmd::SignIn { login, password, settings }) {
        set_status(cx, AccountStatus::Busy);
    }
}

pub fn submit_second_factor(cx: &mut App, code: String) {
    let code = Zeroizing::new(code.trim().to_string());
    if code.is_empty() {
        return;
    }
    if send(cx, Cmd::SecondFactor(code)) {
        set_status(cx, AccountStatus::Busy);
    }
}

pub fn cancel_sign_in(cx: &mut App) {
    send(cx, Cmd::CancelSignIn);
}

/// Ends the session on the server and forgets the key and session on this computer. Local
/// bookmarks, history and settings stay. `delete_server_copy` also deletes the account copy.
pub fn sign_out(cx: &mut App, delete_server_copy: bool) {
    if send(cx, Cmd::SignOut { delete_server_copy }) {
        set_status(cx, AccountStatus::Busy);
    }
}

pub fn sync_now(cx: &mut App) {
    send(cx, Cmd::SyncNow { replace_server: false });
}

/// After [`SyncProblem::CannotDecrypt`]: overwrite the account copy with this device's data.
pub fn replace_server_copy(cx: &mut App) {
    send(cx, Cmd::SyncNow { replace_server: true });
}

pub fn observe(cx: &mut App, f: impl FnMut(&mut App) + 'static) -> Subscription {
    cx.observe_global::<Account>(f)
}

/// Called by `app::update_settings` after every change (cheap when signed out).
pub(crate) fn settings_changed(cx: &mut App) {
    if matches!(status(cx), AccountStatus::SignedIn(_)) {
        let s = Box::new(crate::app::settings(cx).clone());
        send(cx, Cmd::Settings(s));
    }
}

// ---- lifecycle -----------------------------------------------------------------------------------

/// Called once after the first window opened. Starts the worker thread; it reads the saved
/// sign-in (Credential Manager, no network) and, when signed in, syncs after a short delay.
pub(crate) fn init(cx: &mut App) {
    let Some(state_path) = crate::app::settings_path(cx).parent().map(|d| d.join("account.json")) else { return };
    let ctx = Ctx {
        transport: std::sync::Arc::new(veil_account::http::WinHttp),
        cfg: api::ApiConfig::from_env(),
        secrets: std::sync::Arc::new(secrets::CredentialManager),
        target: secrets::target(&crate::profiles::current_id(cx)),
        state_path,
    };
    let storage = cx.global::<AppState>().storage.clone();
    let settings = crate::app::settings(cx).clone();
    let (tx, rx) = mpsc::channel();
    let (etx, erx) = async_channel::unbounded();
    let spawned = std::thread::Builder::new().name("veil-account".into()).spawn(move || Worker::new(ctx, storage, settings, etx).run(rx));
    if let Err(e) = spawned {
        tracing::error!("cannot start the account thread: {e}");
        return;
    }
    cx.set_global(Account { status: Some(AccountStatus::SignedOut), tx: Some(tx) });
    cx.spawn(async move |cx| {
        while let Ok(ev) = erx.recv().await {
            if cx.update(|cx| handle(cx, ev)).is_err() {
                break;
            }
        }
    })
    .detach();
    // A pending change goes out at exit; the wait is bounded.
    cx.on_app_quit(|cx| {
        if matches!(status(cx), AccountStatus::SignedIn(_)) {
            let (done, wait) = mpsc::channel();
            if send(cx, Cmd::Quit(done)) && wait.recv_timeout(QUIT_WAIT).is_err() {
                tracing::info!("account sync at exit did not finish within {QUIT_WAIT:?}");
            }
        }
        std::future::ready(())
    })
    .detach();
}

fn handle(cx: &mut App, ev: Event) {
    match ev {
        Event::Status(s) => set_status(cx, s),
        Event::ApplySettings(v) => {
            crate::app::update_settings(cx, |s| {
                if let Some(n) = veil_account::settings_sync::apply(s, &v) {
                    *s = n;
                }
            });
        }
    }
}

// ---- worker thread -------------------------------------------------------------------------------

struct Pending {
    login: String,
    password: Zeroizing<String>,
    since: Instant,
}

struct Worker {
    ctx: Ctx,
    storage: Option<StorageHandle>,
    settings: Settings,
    events: async_channel::Sender<Event>,
    session: Option<Session>,
    pending: Option<Pending>,
    syncing: bool,
    problem: Option<SyncProblem>,
    /// No automatic sync until the user acts (session expired, cannot decrypt, newer format).
    blocked: bool,
    retry_at: Option<Instant>,
    backoff: Duration,
    next_tick: Instant,
    /// The first sync of a restored session or a fresh sign-in runs even without changes.
    force: bool,
}

impl Worker {
    fn new(ctx: Ctx, storage: Option<StorageHandle>, settings: Settings, events: async_channel::Sender<Event>) -> Self {
        Self {
            ctx,
            storage,
            settings,
            events,
            session: None,
            pending: None,
            syncing: false,
            problem: None,
            blocked: false,
            retry_at: None,
            backoff: BACKOFF_MIN,
            next_tick: Instant::now() + STARTUP_DELAY,
            force: false,
        }
    }

    fn store(&self) -> Option<&dyn LocalStore> {
        self.storage.as_ref().map(|s| s as &dyn LocalStore)
    }

    fn emit(&self, ev: Event) {
        let _ = self.events.send_blocking(ev);
    }

    fn signed_in_status(&self) -> AccountStatus {
        match &self.session {
            Some(s) => AccountStatus::SignedIn(SignedInInfo {
                address: s.address().to_string(),
                last_sync: s.state.last_sync_ms.and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms.max(0) as u64))),
                syncing: self.syncing,
                problem: self.problem.clone(),
            }),
            None => AccountStatus::SignedOut,
        }
    }

    fn report(&self) {
        self.emit(Event::Status(self.signed_in_status()));
    }

    fn run(mut self, rx: mpsc::Receiver<Cmd>) {
        if let Some(s) = engine::restore(&self.ctx) {
            tracing::info!("account: signed in (restored)");
            self.session = Some(s);
            self.force = true;
            self.report();
        }
        loop {
            let wait = self.next_tick.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(cmd) => {
                    if !self.command(cmd) {
                        return;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.next_tick = Instant::now() + TICK;
                    if self.pending.as_ref().is_some_and(|p| p.since.elapsed() > SECOND_FACTOR_TTL) {
                        self.pending = None;
                        self.emit(Event::Status(if self.session.is_some() { self.signed_in_status() } else { AccountStatus::SignedOut }));
                    }
                    self.auto_sync();
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// `false`: stop the thread.
    fn command(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::SignIn { login, password, settings } => {
                self.settings = *settings;
                self.pending = None;
                self.try_sign_in(login, password, None);
            }
            Cmd::SecondFactor(code) => match self.pending.take() {
                Some(p) => self.try_sign_in(p.login, p.password, Some(code)),
                None => self.emit(Event::Status(AccountStatus::Error("Start the sign-in again.".into()))),
            },
            Cmd::CancelSignIn => {
                self.pending = None;
                self.report();
            }
            Cmd::SignOut { delete_server_copy } => {
                self.pending = None;
                let result = match self.session.take() {
                    Some(s) => s.sign_out(&self.ctx, self.store(), delete_server_copy),
                    None => {
                        engine::forget_local(&self.ctx, self.store());
                        Ok(())
                    }
                };
                self.problem = None;
                self.blocked = false;
                tracing::info!("account: signed out");
                match result {
                    Ok(()) => self.emit(Event::Status(AccountStatus::SignedOut)),
                    Err(e) => self.emit(Event::Status(AccountStatus::Error(format!(
                        "Signed out, but the copy in the account could not be deleted ({}). Sign in and sign out again to retry.",
                        e
                    )))),
                }
            }
            Cmd::SyncNow { replace_server } => {
                if self.session.is_some() {
                    self.blocked = false;
                    self.retry_at = None;
                    self.sync(true, replace_server);
                }
            }
            Cmd::Settings(s) => self.settings = *s,
            Cmd::Quit(done) => {
                if self.session.is_some() && !self.blocked {
                    self.sync(false, false);
                }
                let _ = done.send(());
                return false;
            }
        }
        true
    }

    fn try_sign_in(&mut self, login: String, password: Zeroizing<String>, second: Option<Zeroizing<String>>) {
        match engine::sign_in(&self.ctx, &login, &password, second.as_deref().map(String::as_str)) {
            Ok(s) => {
                tracing::info!("account: signed in");
                self.session = Some(s);
                self.problem = None;
                self.blocked = false;
                self.retry_at = None;
                self.backoff = BACKOFF_MIN;
                if let Some(st) = &self.storage
                    && let Err(e) = st.set_tracking(true)
                {
                    tracing::warn!("account: cannot record deletions: {e}");
                }
                self.report();
                self.sync(true, false);
            }
            Err(Error::SecondFactorRequired) | Err(Error::InvalidSecondFactor) if second.is_none() => {
                self.pending = Some(Pending { login, password, since: Instant::now() });
                self.emit(Event::Status(AccountStatus::NeedsSecondFactor));
            }
            Err(Error::InvalidSecondFactor) => {
                // Same password, another try at the code.
                self.pending = Some(Pending { login, password, since: Instant::now() });
                // `submit_second_factor` works again from this state.
                self.emit(Event::Status(AccountStatus::Error("The code was not accepted. Enter it again.".into())));
            }
            Err(e) => self.emit(Event::Status(AccountStatus::Error(sign_in_text(&e)))),
        }
    }

    fn options(&self, replace_server: bool) -> SyncOptions {
        let a = self.settings.account;
        let store = self.storage.is_some();
        SyncOptions {
            settings: a.sync_settings.then(|| self.settings.clone()),
            bookmarks: a.sync_bookmarks && store,
            history: a.sync_history && store,
            replace_server,
        }
    }

    fn auto_sync(&mut self) {
        if self.session.is_none() || self.blocked || self.retry_at.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.sync(false, false);
    }

    /// One sync. `manual`: run even if nothing changed.
    fn sync(&mut self, manual: bool, replace_server: bool) {
        let opts = self.options(replace_server);
        let stamp = match (&self.storage, opts.bookmarks || opts.history) {
            (Some(st), true) => st.stamp().ok(),
            _ => None,
        };
        let force = std::mem::take(&mut self.force);
        let Some(session) = self.session.as_mut() else { return };
        if !manual && !force && !replace_server && !session.needs_sync(&opts, stamp) {
            return;
        }
        self.syncing = true;
        self.report();
        let store = self.storage.as_ref().map(|s| s as &dyn LocalStore).unwrap_or(&NoStore);
        let result = self.session.as_mut().unwrap().sync(&self.ctx, store, &opts);
        self.syncing = false;
        match result {
            Ok(out) => {
                self.problem = None;
                self.retry_at = None;
                self.backoff = BACKOFF_MIN;
                if let Some(v) = out.apply_settings {
                    if let Some(n) = veil_account::settings_sync::apply(&self.settings, &v) {
                        self.settings = n;
                    }
                    self.emit(Event::ApplySettings(v));
                }
                tracing::info!(pushed = out.pushed, "account: synced");
            }
            Err(e) => {
                tracing::warn!("account: sync failed: {e}");
                self.problem = Some(match &e {
                    Error::Offline(_) => SyncProblem::Offline,
                    Error::SessionExpired => SyncProblem::SessionExpired,
                    Error::CannotDecrypt => SyncProblem::CannotDecrypt,
                    Error::NewerFormat => SyncProblem::Server("The copy in the account was saved by a newer version of Unlisted. Update to keep syncing.".into()),
                    Error::RateLimited(s) => SyncProblem::Server(format!("The server asked to wait{}.", s.map(|s| format!(" {}", api::wait_text(s))).unwrap_or_default())),
                    Error::TooLarge => SyncProblem::Server("There is more data than the account can keep (4 MiB).".into()),
                    other => SyncProblem::Server(other.to_string()),
                });
                match e {
                    Error::SessionExpired | Error::CannotDecrypt | Error::NewerFormat => self.blocked = true,
                    Error::RateLimited(Some(s)) => self.retry_at = Some(Instant::now() + Duration::from_secs(u64::from(s).max(30))),
                    _ => {
                        self.retry_at = Some(Instant::now() + self.backoff);
                        self.backoff = (self.backoff * 2).min(BACKOFF_MAX);
                    }
                }
            }
        }
        self.report();
    }
}

/// When the profile has no storage: no bookmarks or history to sync (the options say so too).
struct NoStore;

impl LocalStore for NoStore {
    fn export(&self, _: i64) -> veil_account::Result<veil_storage::SyncData> {
        Ok(Default::default())
    }
    fn apply(&self, _: veil_storage::SyncApply) -> veil_account::Result<()> {
        Ok(())
    }
    fn stamp(&self) -> veil_account::Result<veil_storage::SyncStamp> {
        Ok(Default::default())
    }
    fn set_tracking(&self, _: bool) -> veil_account::Result<()> {
        Ok(())
    }
}

fn sign_in_text(e: &Error) -> String {
    match e {
        Error::InvalidCredentials => "Wrong address or password.".into(),
        Error::InvalidSecondFactor => "The code was not accepted.".into(),
        Error::SecondFactorRequired => "A two-factor code is required.".into(),
        Error::RateLimited(Some(s)) => format!("Too many attempts. Try again in {}.", api::wait_text(*s)),
        Error::RateLimited(None) => "Too many attempts. Try again later.".into(),
        Error::Offline(_) => "Could not reach unlistd.xyz. Check your connection.".into(),
        Error::Local(m) => format!("Could not keep the sign-in on this computer: {m}"),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_texts() {
        assert_eq!(sign_in_text(&Error::InvalidCredentials), "Wrong address or password.");
        assert_eq!(sign_in_text(&Error::RateLimited(Some(120))), "Too many attempts. Try again in about 2 minutes.");
        assert!(sign_in_text(&Error::Offline("x".into())).contains("unlistd.xyz"));
    }
}
