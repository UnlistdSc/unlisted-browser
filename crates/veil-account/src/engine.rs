//! Sign-in, restore, sign-out and one sync. Synchronous and blocking (network, Argon2,
//! storage): the UI runs all of it on its own background thread.
//!
//! One sync: read the account copy → decrypt → merge with this device's data → write the
//! merged result here → send it back if it differs, with the revision it was based on. A 409
//! (someone else wrote in between) starts over from the read, at most four times.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use veil_core::settings::Settings;
use veil_storage::{StorageHandle, SyncApply, SyncData, SyncStamp};
use zeroize::Zeroizing;

use crate::api::{self, ApiConfig};
use crate::client::{Client, MAX_BLOB};
use crate::crypto::{self, Key};
use crate::http::Transport;
use crate::payload::{self, BookmarksSection, HistorySection, PAYLOAD_VERSION, Payload, SettingsSection};
use crate::secrets::{SecretStore, Secrets};
use crate::settings_sync;
use crate::state::AccountState;
use crate::{Error, Result, now_ms};

/// Where things are for one profile.
#[derive(Clone)]
pub struct Ctx {
    pub transport: Arc<dyn Transport>,
    pub cfg: ApiConfig,
    pub secrets: Arc<dyn SecretStore>,
    /// Credential Manager target (`secrets::target`).
    pub target: String,
    /// `<profile>/veil/account.json`.
    pub state_path: PathBuf,
}

/// This profile's bookmarks and history, as the sync reads and writes them.
pub trait LocalStore {
    fn export(&self, now: i64) -> Result<SyncData>;
    fn apply(&self, apply: SyncApply) -> Result<()>;
    fn stamp(&self) -> Result<SyncStamp>;
    fn set_tracking(&self, on: bool) -> Result<()>;
}

fn local_err(e: impl std::fmt::Display) -> Error {
    Error::Local(format!("storage: {e}"))
}

impl LocalStore for StorageHandle {
    fn export(&self, now: i64) -> Result<SyncData> {
        self.sync_export(now).recv_blocking().map_err(local_err)?.map_err(local_err)
    }
    fn apply(&self, apply: SyncApply) -> Result<()> {
        self.sync_apply(apply).recv_blocking().map_err(local_err)?.map_err(local_err)
    }
    fn stamp(&self) -> Result<SyncStamp> {
        self.sync_stamp().recv_blocking().map_err(local_err)?.map_err(local_err)
    }
    fn set_tracking(&self, on: bool) -> Result<()> {
        self.set_sync_tracking(on).recv_blocking().map_err(local_err)?.map_err(local_err)
    }
}

/// What one sync covers.
#[derive(Clone, Debug, Default)]
pub struct SyncOptions {
    /// This device's current settings when settings are synced, else `None`.
    pub settings: Option<Settings>,
    pub bookmarks: bool,
    pub history: bool,
    /// Ignore (do not decrypt) the account copy and replace it with this device's data
    /// (after `Error::CannotDecrypt`).
    pub replace_server: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncOutcome {
    /// Synced settings from the account to apply here (`settings_sync::apply`).
    pub apply_settings: Option<Value>,
    /// Something was written to the account.
    pub pushed: bool,
}

/// A signed-in profile.
pub struct Session {
    client: Client,
    key: Key,
    saved_cookie: Zeroizing<String>,
    pub state: AccountState,
}

/// Signs in. `Err(SecondFactorRequired)`: ask for the code and call again with `second`.
/// On success the key and session are in the credential store and the state file exists.
pub fn sign_in(ctx: &Ctx, login: &str, password: &str, second: Option<&str>) -> Result<Session> {
    let address = api::normalize_login(login).map_err(|_| Error::InvalidCredentials)?;
    let mut client = Client::new(ctx.transport.clone(), ctx.cfg.clone());
    client.login(&address, password, second)?;
    let key = crypto::derive_key(password, &address)?;
    let cookie = Zeroizing::new(client.cookie().unwrap_or_default().to_string());
    // Signing in again to the same address (session expired) keeps what the last sync saw.
    let state = AccountState::load(&ctx.state_path).filter(|s| s.address == address).unwrap_or(AccountState { address: address.clone(), ..Default::default() });
    let secrets = Secrets { key, cookie: cookie.clone() };
    secrets.save(ctx.secrets.as_ref(), &ctx.target, &address)?;
    state.save(&ctx.state_path).map_err(|e| Error::Local(format!("account state: {e}")))?;
    Ok(Session { client, key: secrets.key, saved_cookie: cookie, state })
}

/// The signed-in session saved by an earlier run, if any (no network).
pub fn restore(ctx: &Ctx) -> Option<Session> {
    let state = AccountState::load(&ctx.state_path)?;
    match Secrets::load(ctx.secrets.as_ref(), &ctx.target) {
        Ok(Some(s)) => {
            let client = Client::new(ctx.transport.clone(), ctx.cfg.clone()).with_cookie(Some(s.cookie.to_string()));
            Some(Session { client, key: s.key, saved_cookie: s.cookie, state })
        }
        Ok(None) => {
            tracing::warn!("account state without credentials; signed out");
            AccountState::delete(&ctx.state_path);
            None
        }
        Err(e) => {
            tracing::warn!("cannot read the account credentials: {e}");
            None
        }
    }
}

impl Session {
    pub fn address(&self) -> &str {
        &self.state.address
    }

    /// Saves the state, and the session cookie if the server rotated it.
    fn persist(&mut self, ctx: &Ctx) -> Result<()> {
        let cookie = self.client.cookie().unwrap_or_default();
        if cookie != self.saved_cookie.as_str() && !cookie.is_empty() {
            let s = Secrets { key: self.key.clone(), cookie: Zeroizing::new(cookie.to_string()) };
            s.save(ctx.secrets.as_ref(), &ctx.target, &self.state.address)?;
            self.saved_cookie = Zeroizing::new(cookie.to_string());
        }
        self.state.save(&ctx.state_path).map_err(|e| Error::Local(format!("account state: {e}")))
    }

    /// Records a change of the synced settings (their time is what last-writer-wins compares).
    pub fn note_settings(&mut self, s: &Settings, now: i64) {
        let d = settings_sync::digest(&settings_sync::view(s));
        if d != self.state.settings_digest {
            self.state.settings_digest = d;
            self.state.settings_modified_ms = now;
        }
    }

    /// Whether anything changed here since the last sync.
    pub fn needs_sync(&mut self, opts: &SyncOptions, stamp: Option<SyncStamp>) -> bool {
        if let Some(s) = &opts.settings {
            self.note_settings(s, now_ms());
            if self.state.settings_digest != self.state.synced_settings_digest {
                return true;
            }
        }
        if self.state.synced_categories != (opts.settings.is_some(), opts.bookmarks, opts.history) {
            return true;
        }
        (opts.bookmarks || opts.history) && stamp != self.state.synced_stamp
    }

    /// Checks the session with the server (`Err(SessionExpired)` when it ended).
    pub fn check(&mut self) -> Result<()> {
        self.client.session().map(|_| ())
    }

    pub fn sync(&mut self, ctx: &Ctx, store: &dyn LocalStore, opts: &SyncOptions) -> Result<SyncOutcome> {
        let mut out = SyncOutcome::default();
        for _ in 0..4 {
            let remote = self.client.get_sync()?;
            let (revision, theirs) = match remote {
                None => (0, None),
                Some(r) if opts.replace_server => (r.revision, None),
                Some(r) => {
                    let plain = crypto::open(&self.key, &self.state.address, &r.data)?;
                    (r.revision, Some(Payload::from_json(&plain)?))
                }
            };
            let theirs_or_empty = theirs.clone().unwrap_or_default();
            let now = now_ms();
            let data = if opts.bookmarks || opts.history { store.export(now)? } else { SyncData::default() };

            // Settings: last writer wins.
            let settings = match &opts.settings {
                Some(local) => {
                    self.note_settings(local, now);
                    let mine = SettingsSection { modified: self.state.settings_modified_ms, values: settings_sync::view(local) };
                    let merged = payload::merge_settings(Some(&mine), theirs_or_empty.settings.as_ref()).unwrap_or(mine.clone());
                    if merged.values != mine.values {
                        // Take theirs; what this device will hold is the validated result.
                        let applied = settings_sync::apply(local, &merged.values);
                        match applied {
                            Some(a) => {
                                let v = settings_sync::view(&a);
                                self.state.settings_digest = settings_sync::digest(&v);
                                self.state.settings_modified_ms = merged.modified;
                                out.apply_settings = Some(merged.values.clone());
                                Some(SettingsSection { modified: merged.modified, values: v })
                            }
                            None => Some(mine),
                        }
                    } else {
                        Some(merged)
                    }
                }
                None => theirs_or_empty.settings.clone(),
            };

            let mut apply = SyncApply::default();
            let bookmarks = if opts.bookmarks {
                let mut mine = BookmarksSection { items: data.bookmarks.clone(), tombstones: data.bookmark_tombstones.clone() };
                mine.items.sort_by(|a, b| a.id.cmp(&b.id));
                mine.tombstones.sort();
                let merged = payload::merge_bookmarks(&mine, &theirs_or_empty.bookmarks.clone().unwrap_or_default(), now);
                if merged != mine {
                    apply.bookmarks = Some((merged.items.clone(), merged.tombstones.clone()));
                }
                Some(merged)
            } else {
                theirs_or_empty.bookmarks.clone()
            };
            let history = if opts.history {
                let mine = HistorySection { visits: data.visits.clone(), tombstones: data.history_tombstones.clone(), clears: data.history_clears.clone() };
                let merged = payload::merge_history(&mine, &theirs_or_empty.history.clone().unwrap_or_default(), now);
                let mut mine_sorted = mine.clone();
                mine_sorted.visits.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then_with(|| a.url.cmp(&b.url)));
                mine_sorted.tombstones.sort();
                mine_sorted.clears.sort_by_key(|c| (c.from, c.to));
                if merged != mine_sorted {
                    apply.history = Some((merged.visits.clone(), merged.tombstones.clone(), merged.clears.clone()));
                }
                Some(merged)
            } else {
                theirs_or_empty.history.clone()
            };
            if apply.bookmarks.is_some() || apply.history.is_some() {
                store.apply(apply)?;
            }

            let mut doc = Payload { version: PAYLOAD_VERSION, settings, bookmarks, history };
            if theirs.as_ref() == Some(&doc) {
                out.pushed = false;
            } else {
                let blob = self.seal_within_limit(&mut doc)?;
                match self.client.put_sync(revision, &blob) {
                    Ok(r) => {
                        self.state.revision = r;
                        out.pushed = true;
                    }
                    Err(Error::Conflict(_)) => continue,
                    Err(e) => return Err(e),
                }
            }
            if !out.pushed {
                self.state.revision = revision;
            }
            self.state.last_sync_ms = Some(now);
            self.state.synced_settings_digest = self.state.settings_digest.clone();
            self.state.synced_stamp = if opts.bookmarks || opts.history { Some(store.stamp()?) } else { None };
            self.state.synced_categories = (opts.settings.is_some(), opts.bookmarks, opts.history);
            self.persist(ctx)?;
            return Ok(out);
        }
        Err(Error::Server("the copy in the account kept changing; try again".into()))
    }

    /// Encrypts `doc`; over the server's 4 MiB, the oldest history goes first.
    fn seal_within_limit(&self, doc: &mut Payload) -> Result<Vec<u8>> {
        loop {
            let blob = crypto::seal(&self.key, &self.state.address, &doc.to_json())?;
            if blob.len() <= MAX_BLOB {
                return Ok(blob);
            }
            match doc.history.as_mut() {
                Some(h) if h.visits.len() > 100 => {
                    let keep = h.visits.len() / 2;
                    h.visits.truncate(keep);
                }
                _ => return Err(Error::TooLarge),
            }
        }
    }

    /// Ends the session on the server (best effort), optionally deletes the account copy
    /// first, and forgets everything on this computer: credentials, state file, deletion
    /// records. Local bookmarks, history and settings stay. `Err` only reports a failed
    /// delete of the account copy; the sign-out itself always happens.
    pub fn sign_out(mut self, ctx: &Ctx, store: Option<&dyn LocalStore>, delete_server_copy: bool) -> Result<()> {
        let deleted = if delete_server_copy { self.client.delete_sync() } else { Ok(()) };
        self.client.logout();
        forget_local(ctx, store);
        deleted
    }
}

/// Removes this profile's account traces from this computer (credentials, state, records).
pub fn forget_local(ctx: &Ctx, store: Option<&dyn LocalStore>) {
    if let Err(e) = ctx.secrets.delete(&ctx.target) {
        tracing::warn!("cannot delete the account credentials: {e}");
    }
    AccountState::delete(&ctx.state_path);
    if let Some(s) = store
        && let Err(e) = s.set_tracking(false)
    {
        tracing::warn!("cannot stop recording deletions: {e}");
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::client::mock::Mock;
    use crate::secrets::MemoryStore;
    use std::sync::Mutex;
    use veil_storage::ProfileStore;

    struct Mem(Mutex<ProfileStore>);

    impl LocalStore for Mem {
        fn export(&self, now: i64) -> Result<SyncData> {
            self.0.lock().unwrap().sync_export(now).map_err(local_err)
        }
        fn apply(&self, apply: SyncApply) -> Result<()> {
            self.0.lock().unwrap().sync_apply(&apply).map_err(local_err)
        }
        fn stamp(&self) -> Result<SyncStamp> {
            self.0.lock().unwrap().sync_stamp().map_err(local_err)
        }
        fn set_tracking(&self, on: bool) -> Result<()> {
            self.0.lock().unwrap().set_sync_tracking(on).map_err(local_err)
        }
    }

    fn mem() -> Mem {
        Mem(Mutex::new(ProfileStore::open_in_memory().unwrap()))
    }

    struct Device {
        ctx: Ctx,
        store: Mem,
        _dir: tempfile::TempDir,
    }

    fn device(server: &Arc<Mock>) -> Device {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            transport: server.clone(),
            cfg: ApiConfig::production(),
            secrets: Arc::new(MemoryStore::default()),
            target: "Unlisted/account/Default".into(),
            state_path: dir.path().join("account.json"),
        };
        Device { ctx, store: mem(), _dir: dir }
    }

    fn server() -> Arc<Mock> {
        let m = Arc::new(Mock::default());
        m.0.lock().unwrap().password = "hunter2 hunter2".into();
        m
    }

    fn all(settings: &Settings) -> SyncOptions {
        SyncOptions { settings: Some(settings.clone()), bookmarks: true, history: true, replace_server: false }
    }

    #[test]
    fn two_devices_converge_and_the_server_sees_only_ciphertext() {
        let srv = server();
        let a = device(&srv);
        let b = device(&srv);
        a.store.0.lock().unwrap().add_bookmark(None, "Secret bank", "https://bank.example/").unwrap();
        a.store.0.lock().unwrap().record_visit("https://private.example/page", "Private page").unwrap();
        b.store.0.lock().unwrap().add_bookmark(None, "B site", "https://b.example/").unwrap();

        let mut sa = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        a.store.set_tracking(true).unwrap();
        let mut sets_a = Settings::default();
        sets_a.search_suggestions = false;
        let out = sa.sync(&a.ctx, &a.store, &all(&sets_a)).unwrap();
        assert!(out.pushed && out.apply_settings.is_none());
        {
            let s = srv.0.lock().unwrap();
            let (rev, blob) = s.blob.clone().unwrap();
            assert_eq!(rev, 1);
            assert_eq!(&blob[..8], b"UNLSYNC1");
            let text = String::from_utf8_lossy(&blob);
            assert!(!text.contains("bank") && !text.contains("private"), "only ciphertext on the server");
            assert!(s.requests.iter().all(|r| !String::from_utf8_lossy(&r.body).contains("bank.example")));
        }

        // Device B signs in later; its settings are older, so A's win.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut sb = sign_in(&b.ctx, "alice@unlistd.xyz", "hunter2 hunter2", None).unwrap();
        b.store.set_tracking(true).unwrap();
        let mut sets_b = Settings::default();
        sb.state.settings_modified_ms = 1; // B's settings are from long ago
        sb.state.settings_digest = settings_sync::digest(&settings_sync::view(&sets_b));
        let out = sb.sync(&b.ctx, &b.store, &all(&sets_b)).unwrap();
        let v = out.apply_settings.expect("A's settings come over");
        sets_b = settings_sync::apply(&sets_b, &v).unwrap();
        assert!(!sets_b.search_suggestions);
        assert!(out.pushed, "B's bookmark went up");
        let urls_b: Vec<_> = b.store.export(now_ms()).unwrap().bookmarks.into_iter().filter_map(|n| n.url).collect();
        assert!(urls_b.contains(&"https://bank.example/".to_string()) && urls_b.contains(&"https://b.example/".to_string()));
        assert_eq!(b.store.0.lock().unwrap().recent_history(10).unwrap()[0].url, "https://private.example/page");

        // A pulls B's bookmark; nothing new to send afterwards.
        let out = sa.sync(&a.ctx, &a.store, &all(&sets_a)).unwrap();
        assert!(!out.pushed);
        assert_eq!(a.store.export(now_ms()).unwrap().bookmarks.len(), 2);
        assert!(!sa.needs_sync(&all(&sets_a), Some(a.store.stamp().unwrap())));

        // A deletes the bank bookmark; B loses it on its next sync.
        let id = a.store.0.lock().unwrap().list_children(None).unwrap().into_iter().find(|x| x.title == "Secret bank").unwrap().id;
        a.store.0.lock().unwrap().remove(id).unwrap();
        assert!(sa.needs_sync(&all(&sets_a), Some(a.store.stamp().unwrap())));
        assert!(sa.sync(&a.ctx, &a.store, &all(&sets_a)).unwrap().pushed);
        sb.sync(&b.ctx, &b.store, &all(&sets_b)).unwrap();
        let urls_b: Vec<_> = b.store.export(now_ms()).unwrap().bookmarks.into_iter().filter_map(|n| n.url).collect();
        assert_eq!(urls_b, ["https://b.example/"]);
    }

    #[test]
    fn conflict_is_merged_and_retried() {
        let srv = server();
        let a = device(&srv);
        let mut sa = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        a.store.0.lock().unwrap().add_bookmark(None, "A", "https://a.example/").unwrap();
        srv.0.lock().unwrap().conflict_once = true;
        let out = sa.sync(&a.ctx, &a.store, &SyncOptions { bookmarks: true, ..Default::default() }).unwrap();
        assert!(out.pushed);
        assert_eq!(sa.state.revision, 1);
        let puts = srv.0.lock().unwrap().requests.iter().filter(|r| r.method == "PUT").count();
        assert_eq!(puts, 2);
    }

    #[test]
    fn other_password_cannot_decrypt_then_replace() {
        let srv = server();
        let a = device(&srv);
        let mut sa = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        sa.sync(&a.ctx, &a.store, &SyncOptions { bookmarks: true, ..Default::default() }).unwrap();
        // The password was changed through recovery; device B signs in with the new one.
        srv.0.lock().unwrap().password = "new password!!".into();
        let b = device(&srv);
        let mut sb = sign_in(&b.ctx, "alice", "new password!!", None).unwrap();
        let opts = SyncOptions { bookmarks: true, ..Default::default() };
        assert_eq!(sb.sync(&b.ctx, &b.store, &opts), Err(Error::CannotDecrypt));
        let out = sb.sync(&b.ctx, &b.store, &SyncOptions { replace_server: true, ..opts.clone() }).unwrap();
        assert!(out.pushed);
        assert!(sb.sync(&b.ctx, &b.store, &opts).is_ok(), "readable with the new key now");
    }

    #[test]
    fn disabled_categories_are_carried_over_untouched() {
        let srv = server();
        let a = device(&srv);
        let mut sa = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        a.store.0.lock().unwrap().record_visit("https://h.example/", "H").unwrap();
        sa.sync(&a.ctx, &a.store, &SyncOptions { history: true, ..Default::default() }).unwrap();
        // Device B syncs only bookmarks: A's history stays in the account, B's is not read.
        let b = device(&srv);
        b.store.0.lock().unwrap().record_visit("https://b-only.example/", "B").unwrap();
        let mut sb = sign_in(&b.ctx, "alice", "hunter2 hunter2", None).unwrap();
        b.store.0.lock().unwrap().add_bookmark(None, "x", "https://x.example/").unwrap();
        sb.sync(&b.ctx, &b.store, &SyncOptions { bookmarks: true, ..Default::default() }).unwrap();
        assert_eq!(b.store.0.lock().unwrap().recent_history(10).unwrap().len(), 1, "B's history untouched");
        sa.sync(&a.ctx, &a.store, &SyncOptions { history: true, ..Default::default() }).unwrap();
        let urls: Vec<String> = a.store.0.lock().unwrap().recent_history(10).unwrap().into_iter().map(|h| h.url).collect();
        assert_eq!(urls, ["https://h.example/"], "A's history kept, B's never sent");
    }

    #[test]
    fn restore_session_expired_and_sign_out() {
        let srv = server();
        let a = device(&srv);
        sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        let mut s = restore(&a.ctx).expect("saved session");
        assert_eq!(s.address(), "alice@unlistd.xyz");
        assert!(s.check().is_ok());
        srv.0.lock().unwrap().sessions.clear();
        assert_eq!(s.check(), Err(Error::SessionExpired));
        assert_eq!(s.sync(&a.ctx, &a.store, &SyncOptions::default()), Err(Error::SessionExpired));
        // Sign in again, upload, then sign out deleting the copy.
        let mut s = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        a.store.set_tracking(true).unwrap();
        s.sync(&a.ctx, &a.store, &SyncOptions { bookmarks: true, ..Default::default() }).unwrap();
        assert!(srv.0.lock().unwrap().blob.is_some());
        s.sign_out(&a.ctx, Some(&a.store), true).unwrap();
        assert!(srv.0.lock().unwrap().blob.is_none());
        assert!(srv.0.lock().unwrap().sessions.is_empty(), "logged out on the server");
        assert!(restore(&a.ctx).is_none());
        assert!(!a.ctx.state_path.exists());
        assert!(!a.store.0.lock().unwrap().sync_tracking().unwrap());
    }

    #[test]
    fn second_factor_and_wrong_password() {
        let srv = server();
        srv.0.lock().unwrap().totp = Some("654321".into());
        let a = device(&srv);
        assert_eq!(sign_in(&a.ctx, "alice", "wrong", None).err(), Some(Error::InvalidCredentials));
        assert_eq!(sign_in(&a.ctx, "alice", "hunter2 hunter2", None).err(), Some(Error::SecondFactorRequired));
        assert!(!a.ctx.state_path.exists(), "nothing saved before the sign-in completes");
        assert!(sign_in(&a.ctx, "alice", "hunter2 hunter2", Some("654321")).is_ok());
        assert!(a.ctx.state_path.exists());
        let saved = std::fs::read_to_string(&a.ctx.state_path).unwrap();
        assert!(!saved.contains("hunter2") && !saved.contains("tok"), "no secrets in the state file");
    }

    #[test]
    fn offline_is_reported() {
        let srv = server();
        let a = device(&srv);
        let mut s = sign_in(&a.ctx, "alice", "hunter2 hunter2", None).unwrap();
        srv.0.lock().unwrap().offline = true;
        assert!(matches!(s.sync(&a.ctx, &a.store, &SyncOptions::default()), Err(Error::Offline(_))));
    }
}
