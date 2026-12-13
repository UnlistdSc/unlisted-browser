//! Secrets of a signed-in profile: the sync key and the session cookie, kept together in
//! Windows Credential Manager (a generic credential of the current user, target
//! `Unlisted/account/<profile id>`). The password is never stored.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::Error;
use crate::crypto::{KEY_LEN, Key};

pub fn target(profile_id: &str) -> String {
    let id: String = profile_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    format!("Unlisted/account/{}", if id.is_empty() { "Default" } else { &id })
}

pub trait SecretStore: Send + Sync {
    fn get(&self, target: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Error>;
    fn set(&self, target: &str, user: &str, secret: &[u8]) -> Result<(), Error>;
    fn delete(&self, target: &str) -> Result<(), Error>;
}

/// What is stored.
pub struct Secrets {
    pub key: Key,
    pub cookie: Zeroizing<String>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    key: String,
    cookie: String,
}

impl Secrets {
    pub fn load(store: &dyn SecretStore, target: &str) -> Result<Option<Self>, Error> {
        let Some(bytes) = store.get(target)? else { return Ok(None) };
        let Ok(s) = serde_json::from_slice::<Stored>(&bytes) else { return Ok(None) };
        let s = Zeroizing::new(s);
        let raw = Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(&s.key).unwrap_or_default());
        if raw.len() != KEY_LEN {
            return Ok(None);
        }
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        key.copy_from_slice(&raw);
        Ok(Some(Self { key, cookie: Zeroizing::new(s.cookie.clone()) }))
    }

    pub fn save(&self, store: &dyn SecretStore, target: &str, address: &str) -> Result<(), Error> {
        let s = Zeroizing::new(Stored { key: base64::engine::general_purpose::STANDARD.encode(self.key.as_slice()), cookie: self.cookie.to_string() });
        let bytes = Zeroizing::new(serde_json::to_vec(&*s).map_err(|e| Error::Local(e.to_string()))?);
        store.set(target, address, &bytes)
    }
}

impl zeroize::Zeroize for Stored {
    fn zeroize(&mut self) {
        self.key.zeroize();
        self.cookie.zeroize();
    }
}

/// Windows Credential Manager.
#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialManager;

#[cfg(windows)]
impl SecretStore for CredentialManager {
    fn get(&self, target: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        crate::credman::read(target).map_err(|e| Error::Local(format!("credential store: {e}")))
    }
    fn set(&self, target: &str, user: &str, secret: &[u8]) -> Result<(), Error> {
        crate::credman::write(target, user, secret).map_err(|e| Error::Local(format!("credential store: {e}")))
    }
    fn delete(&self, target: &str) -> Result<(), Error> {
        crate::credman::delete(target).map_err(|e| Error::Local(format!("credential store: {e}")))
    }
}

#[cfg(not(windows))]
impl SecretStore for CredentialManager {
    fn get(&self, _: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str, _: &[u8]) -> Result<(), Error> {
        Err(Error::Local("no credential store on this platform".into()))
    }
    fn delete(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }
}

/// In memory (tests).
#[derive(Default)]
pub struct MemoryStore(pub Mutex<HashMap<String, Vec<u8>>>);

impl SecretStore for MemoryStore {
    fn get(&self, target: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        Ok(self.0.lock().unwrap().get(target).cloned().map(Zeroizing::new))
    }
    fn set(&self, target: &str, _: &str, secret: &[u8]) -> Result<(), Error> {
        self.0.lock().unwrap().insert(target.into(), secret.to_vec());
        Ok(())
    }
    fn delete(&self, target: &str) -> Result<(), Error> {
        self.0.lock().unwrap().remove(target);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_clean() {
        assert_eq!(target("Default"), "Unlisted/account/Default");
        assert_eq!(target("p-1_a"), "Unlisted/account/p-1_a");
        assert_eq!(target("../x\\y"), "Unlisted/account/xy");
        assert_eq!(target(""), "Unlisted/account/Default");
    }

    #[test]
    fn secrets_round_trip() {
        let m = MemoryStore::default();
        let s = Secrets { key: Zeroizing::new([3; KEY_LEN]), cookie: Zeroizing::new("tok".into()) };
        s.save(&m, "t", "a@b.c").unwrap();
        let back = Secrets::load(&m, "t").unwrap().unwrap();
        assert_eq!(*back.key, [3; KEY_LEN]);
        assert_eq!(back.cookie.as_str(), "tok");
        m.delete("t").unwrap();
        assert!(Secrets::load(&m, "t").unwrap().is_none());
    }

    /// The real Credential Manager (writes and deletes a test credential of this user).
    #[cfg(windows)]
    #[test]
    fn credential_manager_round_trip() {
        let t = format!("Unlisted/account/test-{}", std::process::id());
        let c = CredentialManager;
        c.set(&t, "test@unlistd.xyz", b"secret bytes").unwrap();
        assert_eq!(c.get(&t).unwrap().unwrap().as_slice(), b"secret bytes");
        c.delete(&t).unwrap();
        assert!(c.get(&t).unwrap().is_none());
        c.delete(&t).unwrap();
    }
}
