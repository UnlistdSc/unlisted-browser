//! Which settings travel with the account.
//!
//! Everything the user chose in Settings goes, except what belongs to this computer or this
//! profile's own data:
//! - `account` — each device chooses what it syncs;
//! - `spaces` — tied to this profile's tabs and session;
//! - `onboarding_version` — the welcome flow is per install;
//! - `new_tab.custom_background` — a file path on this computer;
//! - `updates.skipped_version` — about this install's updates;
//! - `privacy.shields.disabled_lists` — names of filter list files on this computer.
//!
//! The synced view is the settings as JSON with these removed; applying a view keeps this
//! device's values for them and validates the result like any loaded settings file.

use serde_json::Value;
use sha2::{Digest, Sha256};
use veil_core::settings::Settings;

/// JSON pointers of the settings that stay on this computer.
pub const LOCAL_ONLY: &[&str] = &[
    "/account",
    "/spaces",
    "/onboarding_version",
    "/new_tab/custom_background",
    "/updates/skipped_version",
    "/privacy/shields/disabled_lists",
];

fn remove(v: &mut Value, pointer: &str) {
    let (parent, key) = pointer.rsplit_once('/').unwrap_or(("", pointer));
    let target = if parent.is_empty() { Some(&mut *v) } else { v.pointer_mut(parent) };
    if let Some(Value::Object(m)) = target {
        m.remove(key);
    }
}

fn set(v: &mut Value, pointer: &str, value: Value) {
    let (parent, key) = pointer.rsplit_once('/').unwrap_or(("", pointer));
    let target = if parent.is_empty() { Some(&mut *v) } else { v.pointer_mut(parent) };
    if let Some(Value::Object(m)) = target {
        m.insert(key.to_string(), value);
    }
}

/// The synced part of `s`.
pub fn view(s: &Settings) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    for p in LOCAL_ONLY {
        remove(&mut v, p);
    }
    v
}

/// Stable fingerprint of a view (to notice changes).
pub fn digest(view: &Value) -> String {
    let d = Sha256::digest(view.to_string().as_bytes());
    d.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// `local` with the synced settings of `synced`; `None` when `synced` is not usable.
pub fn apply(local: &Settings, synced: &Value) -> Option<Settings> {
    if !synced.is_object() {
        return None;
    }
    let mut merged = synced.clone();
    let mine = serde_json::to_value(local).ok()?;
    for p in LOCAL_ONLY {
        remove(&mut merged, p);
        if let Some(v) = mine.pointer(p) {
            set(&mut merged, p, v.clone());
        }
    }
    serde_json::from_value::<Settings>(merged).ok().map(Settings::validated)
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn local_only_settings_stay() {
        let mut a = Settings::default();
        a.search_suggestions = false;
        a.new_tab.custom_background = r"C:\Users\a\pic.jpg".into();
        a.account.sync_history = false;
        a.updates.skipped_version = "9.9.9".into();
        let v = view(&a);
        assert!(v.get("account").is_none() && v.get("spaces").is_none() && v.get("onboarding_version").is_none());
        assert!(v.pointer("/new_tab/custom_background").is_none());
        assert!(v.pointer("/new_tab/style").is_some());
        assert!(!v.to_string().contains("pic.jpg"));

        let mut b = Settings::default();
        b.new_tab.custom_background = r"D:\b.png".into();
        b.onboarding_version = 2;
        let out = apply(&b, &v).unwrap();
        assert!(!out.search_suggestions, "synced value applied");
        assert_eq!(out.new_tab.custom_background, r"D:\b.png", "this device's path kept");
        assert!(out.account.sync_history, "this device's sync choice kept");
        assert_eq!(out.onboarding_version, 2);
        assert_eq!(out.updates.skipped_version, "");
        assert_eq!(view(&out), v, "a view applied gives the same view back");
        assert_eq!(digest(&view(&out)), digest(&v));
    }

    #[test]
    fn bad_views_are_refused_or_validated() {
        let s = Settings::default();
        assert!(apply(&s, &Value::Null).is_none());
        // Unknown keys (a newer version) are ignored; invalid values are validated away.
        let mut v = view(&s);
        v["future_key"] = serde_json::json!(1);
        v["search_engine"] = serde_json::json!("no-such-engine");
        let out = apply(&s, &v).unwrap();
        assert_eq!(out.search_engine, Settings::default().search_engine);
    }
}
