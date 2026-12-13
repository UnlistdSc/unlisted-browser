//! Optional Unlisted account (D-042): sign in with an unlisted mail address and keep this
//! profile's settings, bookmarks and history in the account, end-to-end encrypted.
//!
//! Nothing here runs unless the user signs in: signed out, this crate makes no connection.
//!
//! - [`api`] — the mail API's rules (base URL, CSRF headers, problem bodies, the session
//!   cookie, login normalisation), pure.
//! - [`http`] — the transport: WinHTTP (system TLS, certificate validation on, redirects
//!   never followed) behind a trait so tests can replace it.
//! - [`client`] — `/auth/login`, `/auth/logout`, `/auth/session`, `/browser-sync`.
//! - [`crypto`] — Argon2id key from the password, XChaCha20-Poly1305 over zstd(JSON).
//! - [`payload`] — the synced document (v1) and its pure merge functions.
//! - [`settings_sync`] — which settings travel.
//! - [`secrets`] — key + session cookie in Windows Credential Manager.
//! - [`state`] — the non-secret state file (`account.json`).
//! - [`engine`] — sign-in, restore, sign-out and one sync, synchronous (the UI runs it on its
//!   own thread).

pub mod api;
pub mod client;
pub mod crypto;
pub mod engine;
pub mod http;
pub mod payload;
pub mod secrets;
pub mod settings_sync;
pub mod state;

#[cfg(windows)]
mod credman;

pub use engine::{Ctx, LocalStore, Session, SyncOptions, SyncOutcome};
pub use serde_json::Value as JsonValue;
pub use zeroize::Zeroizing;

/// What can go wrong; the UI maps these to its statuses.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No connection (DNS, connect, timeout, TLS handshake).
    #[error("could not reach unlistd.xyz: {0}")]
    Offline(String),
    #[error("wrong address or password")]
    InvalidCredentials,
    #[error("a two-factor code is required")]
    SecondFactorRequired,
    #[error("the verification code was not accepted")]
    InvalidSecondFactor,
    #[error("too many attempts")]
    RateLimited(Option<u32>),
    /// The server ended the session (401 on an authenticated call).
    #[error("the session has ended; sign in again")]
    SessionExpired,
    /// The server copy does not open with this key (another password, or damaged).
    #[error("the copy in the account cannot be decrypted with this password")]
    CannotDecrypt,
    /// The server copy was written by a newer Unlisted with a format this one does not know.
    #[error("the copy in the account was written by a newer version of Unlisted")]
    NewerFormat,
    /// 409 on `PUT /browser-sync`: someone wrote revision `.0` in between.
    #[error("the copy in the account changed meanwhile")]
    Conflict(i64),
    #[error("the data is larger than the account allows (4 MiB)")]
    TooLarge,
    #[error("{0}")]
    Server(String),
    /// A local problem (credential store, disk, storage).
    #[error("{0}")]
    Local(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Unix milliseconds now.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
