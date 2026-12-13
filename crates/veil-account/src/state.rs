//! The non-secret state of a signed-in profile, `<profile>/veil/account.json`: the address
//! and what the last sync saw. No key, cookie or password (those are in Credential Manager).
//! The file existing means "signed in"; signing out deletes it.

use std::path::Path;

use serde::{Deserialize, Serialize};
use veil_storage::SyncStamp;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccountState {
    /// Lower-case `name@domain`.
    pub address: String,
    /// Revision of the account copy last read or written (0 = none).
    pub revision: i64,
    /// Unix ms of the last successful sync.
    pub last_sync_ms: Option<i64>,
    /// Unix ms the synced settings last changed on this device (or were taken from the account).
    pub settings_modified_ms: i64,
    /// `settings_sync::digest` of the synced settings at that time.
    pub settings_digest: String,
    /// What was in the account after the last sync, to tell whether anything needs sending.
    pub synced_settings_digest: String,
    pub synced_stamp: Option<SyncStamp>,
    /// The categories synced last time (turning one on needs a sync).
    pub synced_categories: (bool, bool, bool),
}

impl AccountState {
    pub fn load(path: &Path) -> Option<Self> {
        let text = std::fs::read(path).ok()?;
        let s: AccountState = serde_json::from_slice(&text).ok()?;
        (!s.address.is_empty()).then_some(s)
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    pub fn delete(path: &Path) {
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!("cannot delete the account state: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("account.json");
        assert!(AccountState::load(&p).is_none());
        let s = AccountState { address: "a@unlistd.xyz".into(), revision: 3, last_sync_ms: Some(5), ..Default::default() };
        s.save(&p).unwrap();
        assert_eq!(AccountState::load(&p), Some(s));
        AccountState::delete(&p);
        assert!(AccountState::load(&p).is_none());
    }
}
