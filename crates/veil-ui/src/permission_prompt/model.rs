//! Pure permission logic: plain-language descriptions, stable storage keys and the decision
//! map, keyed by (private window?, origin, permission).

use std::collections::HashMap;

use veil_engine::Permission;

/// Sentence fragment for "<origin> wants to ...". `None`: the UI cannot explain
/// this permission, so a request containing it is denied without asking.
pub(crate) fn describe(p: Permission) -> Option<&'static str> {
    Some(match p {
        Permission::Camera => "use your camera",
        Permission::Microphone => "use your microphone",
        Permission::ScreenCapture => "share your screen",
        Permission::Geolocation => "know your location",
        Permission::Notifications => "show notifications",
        Permission::ClipboardRead => "see text and images you copy",
        Permission::Midi => "use your MIDI devices",
        Permission::LocalFonts => "see the fonts installed on your device",
        Permission::StorageAccess => "use its cookies and data while embedded in other sites",
        Permission::PointerLock => "hide and lock your mouse pointer",
        Permission::KeyboardLock => "take over keyboard shortcuts",
        Permission::WindowManagement => "see and place windows on all your screens",
        Permission::FileSystemAccess => "read and change files and folders you pick",
        Permission::LocalNetwork => "connect to devices on your local network",
        Permission::Sensors => "use motion and light sensors",
        Permission::ProtectedMedia => "play protected (DRM) content",
        Permission::Downloads => "download multiple files",
        Permission::IdleDetection => "know when you are idle",
        Permission::Other(_) => return None,
    })
}

/// Short name for lists.
pub(crate) fn title(p: Permission) -> &'static str {
    match p {
        Permission::Camera => "Camera",
        Permission::Microphone => "Microphone",
        Permission::ScreenCapture => "Screen sharing",
        Permission::Geolocation => "Location",
        Permission::Notifications => "Notifications",
        Permission::ClipboardRead => "Clipboard",
        Permission::Midi => "MIDI devices",
        Permission::LocalFonts => "Installed fonts",
        Permission::StorageAccess => "Cross-site data",
        Permission::PointerLock => "Pointer lock",
        Permission::KeyboardLock => "Keyboard lock",
        Permission::WindowManagement => "Window management",
        Permission::FileSystemAccess => "Files and folders",
        Permission::LocalNetwork => "Local network",
        Permission::Sensors => "Motion and light sensors",
        Permission::ProtectedMedia => "Protected content",
        Permission::Downloads => "Multiple downloads",
        Permission::IdleDetection => "Idle detection",
        Permission::Other(_) => "Other",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resolution {
    Allow,
    Deny,
    /// Prompt the user.
    Ask,
}

/// Every permission the engine can report (everything except `Other`), in list order.
pub(crate) const ALL: [Permission; 18] = [
    Permission::Camera,
    Permission::Microphone,
    Permission::Geolocation,
    Permission::Notifications,
    Permission::ClipboardRead,
    Permission::ScreenCapture,
    Permission::Midi,
    Permission::Sensors,
    Permission::LocalNetwork,
    Permission::ProtectedMedia,
    Permission::FileSystemAccess,
    Permission::Downloads,
    Permission::StorageAccess,
    Permission::LocalFonts,
    Permission::WindowManagement,
    Permission::PointerLock,
    Permission::KeyboardLock,
    Permission::IdleDetection,
];

/// Stable key stored in the profile database. Never rename: stored rows would be orphaned.
/// `None` for `Other`: unexplained permissions are always denied and never remembered.
pub(crate) fn key(p: Permission) -> Option<&'static str> {
    Some(match p {
        Permission::Camera => "camera",
        Permission::Microphone => "microphone",
        Permission::ScreenCapture => "screen_capture",
        Permission::Geolocation => "geolocation",
        Permission::Notifications => "notifications",
        Permission::ClipboardRead => "clipboard_read",
        Permission::Midi => "midi",
        Permission::LocalFonts => "local_fonts",
        Permission::StorageAccess => "storage_access",
        Permission::PointerLock => "pointer_lock",
        Permission::KeyboardLock => "keyboard_lock",
        Permission::WindowManagement => "window_management",
        Permission::FileSystemAccess => "file_system_access",
        Permission::LocalNetwork => "local_network",
        Permission::Sensors => "sensors",
        Permission::ProtectedMedia => "protected_media",
        Permission::Downloads => "downloads",
        Permission::IdleDetection => "idle_detection",
        Permission::Other(_) => return None,
    })
}

pub(crate) fn from_key(k: &str) -> Option<Permission> {
    ALL.iter().copied().find(|p| key(*p) == Some(k))
}

/// One remembered decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    pub origin: String,
    pub permission: Permission,
    pub allow: bool,
    /// Unix ms of the last change.
    pub updated: i64,
}

#[derive(Clone, Copy)]
struct Entry {
    allow: bool,
    updated: i64,
}

/// Remembered decisions. Private and normal windows never share.
#[derive(Default)]
pub(crate) struct Decisions {
    map: HashMap<(bool, String, Permission), Entry>,
}

pub(crate) fn norm(origin: &str) -> String {
    origin.trim().to_ascii_lowercase()
}

impl Decisions {
    pub fn set(&mut self, private: bool, origin: &str, p: Permission, allow: bool, now: i64) {
        self.map.insert((private, norm(origin), p), Entry { allow, updated: now });
    }

    pub fn get(&self, private: bool, origin: &str, p: Permission) -> Option<bool> {
        self.map.get(&(private, norm(origin), p)).map(|e| e.allow)
    }

    pub fn remove(&mut self, private: bool, origin: &str, p: Permission) -> bool {
        self.map.remove(&(private, norm(origin), p)).is_some()
    }

    /// Forgets every decision of one origin; returns how many.
    pub fn remove_origin(&mut self, private: bool, origin: &str) -> usize {
        let o = norm(origin);
        let before = self.map.len();
        self.map.retain(|(pr, org, _), _| !(*pr == private && *org == o));
        before - self.map.len()
    }

    /// Forgets everything of one kind of window.
    pub fn clear(&mut self, private: bool) {
        self.map.retain(|(pr, _, _), _| *pr != private);
    }

    /// Forgets decisions changed at or after `since` (`None`: all); returns what was removed.
    pub fn clear_since(&mut self, private: bool, since: Option<i64>) -> Vec<(String, Permission)> {
        let mut gone = Vec::new();
        self.map.retain(|(pr, o, p), e| {
            let hit = *pr == private && since.is_none_or(|s| e.updated >= s);
            if hit {
                gone.push((o.clone(), *p));
            }
            !hit
        });
        gone
    }

    /// What to do with a request for `perms`. Anything unexplainable or already
    /// blocked is denied; all-allowed is allowed; otherwise ask.
    pub fn resolve(&self, private: bool, origin: &str, perms: &[Permission]) -> Resolution {
        if perms.is_empty() || perms.iter().any(|p| describe(*p).is_none()) {
            return Resolution::Deny;
        }
        let known: Vec<Option<bool>> = perms.iter().map(|p| self.get(private, origin, *p)).collect();
        if known.contains(&Some(false)) {
            Resolution::Deny
        } else if known.iter().all(|k| *k == Some(true)) {
            Resolution::Allow
        } else {
            Resolution::Ask
        }
    }

    /// Decisions of one kind of window, sorted by origin then permission name.
    pub fn list(&self, private: bool) -> Vec<Decision> {
        let mut v: Vec<_> = self
            .map
            .iter()
            .filter(|((pr, _, _), _)| *pr == private)
            .map(|((_, o, p), e)| Decision { origin: o.clone(), permission: *p, allow: e.allow, updated: e.updated })
            .collect();
        v.sort_by(|a, b| a.origin.cmp(&b.origin).then(title(a.permission).cmp(title(b.permission))));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://meet.example";

    #[test]
    fn decisions_are_keyed_by_privacy() {
        let mut d = Decisions::default();
        d.set(true, ORIGIN, Permission::Camera, true, 0);
        assert_eq!(d.resolve(true, ORIGIN, &[Permission::Camera]), Resolution::Allow);
        // A private-window decision never answers a normal window, and vice versa.
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Camera]), Resolution::Ask);
        d.set(false, ORIGIN, Permission::Camera, false, 0);
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Camera]), Resolution::Deny);
        assert_eq!(d.resolve(true, ORIGIN, &[Permission::Camera]), Resolution::Allow);
        assert_eq!(d.list(false).len(), 1);
        assert_eq!(d.list(true).len(), 1);
        d.clear(true);
        assert!(d.list(true).is_empty());
        assert_eq!(d.list(false).len(), 1);
    }

    #[test]
    fn decisions_are_per_origin_and_permission() {
        let mut d = Decisions::default();
        d.set(false, ORIGIN, Permission::Camera, true, 0);
        assert_eq!(d.resolve(false, "https://other.example", &[Permission::Camera]), Resolution::Ask);
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Microphone]), Resolution::Ask);
        assert_eq!(d.resolve(false, "HTTPS://MEET.EXAMPLE", &[Permission::Camera]), Resolution::Allow);
    }

    #[test]
    fn mixed_requests() {
        let mut d = Decisions::default();
        let both = [Permission::Camera, Permission::Microphone];
        d.set(false, ORIGIN, Permission::Camera, true, 0);
        assert_eq!(d.resolve(false, ORIGIN, &both), Resolution::Ask);
        d.set(false, ORIGIN, Permission::Microphone, true, 0);
        assert_eq!(d.resolve(false, ORIGIN, &both), Resolution::Allow);
        d.set(false, ORIGIN, Permission::Microphone, false, 0);
        assert_eq!(d.resolve(false, ORIGIN, &both), Resolution::Deny);
    }

    #[test]
    fn unexplainable_and_empty_requests_are_denied() {
        let d = Decisions::default();
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Other(7)]), Resolution::Deny);
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Camera, Permission::Other(7)]), Resolution::Deny);
        assert_eq!(d.resolve(false, ORIGIN, &[]), Resolution::Deny);
    }

    #[test]
    fn revoke_returns_to_asking() {
        let mut d = Decisions::default();
        d.set(false, ORIGIN, Permission::Geolocation, true, 0);
        assert!(d.remove(false, ORIGIN, Permission::Geolocation));
        assert!(!d.remove(false, ORIGIN, Permission::Geolocation));
        assert_eq!(d.resolve(false, ORIGIN, &[Permission::Geolocation]), Resolution::Ask);
    }

    #[test]
    fn every_known_permission_is_described() {
        for p in [
            Permission::Camera, Permission::Microphone, Permission::ScreenCapture, Permission::Geolocation,
            Permission::Notifications, Permission::ClipboardRead, Permission::Midi, Permission::LocalFonts,
            Permission::StorageAccess, Permission::PointerLock, Permission::KeyboardLock, Permission::WindowManagement,
            Permission::FileSystemAccess, Permission::LocalNetwork, Permission::Sensors, Permission::ProtectedMedia,
            Permission::Downloads, Permission::IdleDetection,
        ] {
            assert!(describe(p).is_some());
            assert_ne!(title(p), "Other");
        }
        assert!(describe(Permission::Other(1)).is_none());
    }

    #[test]
    fn keys_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for p in ALL {
            let k = key(p).expect("every reportable permission has a key");
            assert!(seen.insert(k), "duplicate key {k}");
            assert_eq!(from_key(k), Some(p));
        }
        assert_eq!(key(Permission::Camera), Some("camera"));
        assert_eq!(key(Permission::Geolocation), Some("geolocation"));
        assert_eq!(key(Permission::Other(3)), None);
        assert_eq!(from_key("nope"), None);
        assert_eq!(ALL.len(), 18);
    }

    #[test]
    fn clear_since_and_origin_removal() {
        let mut d = Decisions::default();
        d.set(false, ORIGIN, Permission::Camera, true, 100);
        d.set(false, ORIGIN, Permission::Microphone, false, 200);
        d.set(false, "https://b.example", Permission::Camera, true, 300);
        d.set(true, ORIGIN, Permission::Camera, true, 300);
        let gone = d.clear_since(false, Some(200));
        assert_eq!(gone.len(), 2);
        assert_eq!(d.list(false).len(), 1);
        assert_eq!(d.list(true).len(), 1); // the other window kind is untouched
        assert_eq!(d.remove_origin(false, "HTTPS://MEET.EXAMPLE"), 1);
        assert_eq!(d.clear_since(true, None).len(), 1);
    }
}
