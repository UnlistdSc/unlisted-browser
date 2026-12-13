//! Session snapshot (stored as JSON in the `session` table).
//!
//! Version history:
//! * v1: `{version, windows:[{tabs:[{url,title,pinned}], active}]}`.
//! * v2 (D-022, Organisation): every new field is `#[serde(default)]`, so v1 JSON still loads
//!   (the loader tells the versions apart by `SessionSnapshot::version`, and by the absence of
//!   the new fields, which deserialize to zero/empty). v2 shape:
//!
//! ```json
//! { "version": 2, "windows": [{
//!     "tabs": [{ "url": "...", "title": "...", "pinned": false,
//!                "space": 1, "essential": false, "folder": 7, "last_active_ms": 1700000000000 }],
//!     "active": 0,
//!     "active_space": 1,
//!     "folders": [{ "id": 7, "space": 1, "parent": null, "name": "Work",
//!                   "icon": "", "color": "#336699", "collapsed": false }],
//!     "pinned_order": [{"folder": 7}, {"tab": 2}, {"tab": 0}]
//! }] }
//! ```
//!
//! * `space`: space id (`SpaceDef::id`); 0 = unknown (v1), the loader puts it in the first space.
//! * `essential`: Essentials tab (per window, visible in every space). Never also pinned.
//! * `folder`: folder id of a pinned tab, `null` for root level.
//! * `last_active_ms`: unix ms of the last selection; 0 = unknown (the loader substitutes "now").
//! * `folders`: every folder of the window (flat; structure comes from `parent`).
//! * `pinned_order`: all pinned tabs and folders in one global order (tab = index into
//!   `tabs`, folder = folder id); the order of siblings (same space and parent) is their
//!   relative order in this list. Missing items are appended, unknown ones ignored on load.

use serde::{Deserialize, Serialize};

pub const SESSION_VERSION: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabSnapshot {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub space: u32,
    pub essential: bool,
    pub folder: Option<u64>,
    pub last_active_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderSnapshot {
    pub id: u64,
    pub space: u32,
    pub parent: Option<u64>,
    pub name: String,
    pub icon: String,
    /// `#RRGGBB` or empty.
    pub color: String,
    pub collapsed: bool,
}

/// One entry of [`WindowSnapshot::pinned_order`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinnedItemSnapshot {
    /// Index into [`WindowSnapshot::tabs`].
    Tab(usize),
    /// Folder id.
    Folder(u64),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSnapshot {
    pub tabs: Vec<TabSnapshot>,
    pub active: usize,
    pub active_space: u32,
    pub folders: Vec<FolderSnapshot>,
    pub pinned_order: Vec<PinnedItemSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub version: u32,
    pub windows: Vec<WindowSnapshot>,
}

impl SessionSnapshot {
    pub fn new(windows: Vec<WindowSnapshot>) -> Self {
        Self { version: SESSION_VERSION, windows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_json_loads_with_defaults() {
        let v1 = r#"{"version":1,"windows":[{"tabs":[{"url":"https://a/","title":"A","pinned":true}],"active":0}]}"#;
        let s: SessionSnapshot = serde_json::from_str(v1).unwrap();
        assert_eq!(s.version, 1);
        let t = &s.windows[0].tabs[0];
        assert!(t.pinned && !t.essential);
        assert_eq!((t.space, t.last_active_ms, t.folder), (0, 0, None));
        assert!(s.windows[0].folders.is_empty() && s.windows[0].pinned_order.is_empty());
        assert_eq!(s.windows[0].active_space, 0);
    }

    #[test]
    fn v2_round_trip_and_shape() {
        let w = WindowSnapshot {
            tabs: vec![TabSnapshot { url: "u".into(), pinned: true, space: 2, folder: Some(7), ..Default::default() }],
            active: 0,
            active_space: 2,
            folders: vec![FolderSnapshot { id: 7, space: 2, name: "F".into(), color: "#112233".into(), ..Default::default() }],
            pinned_order: vec![PinnedItemSnapshot::Folder(7), PinnedItemSnapshot::Tab(0)],
        };
        let s = SessionSnapshot::new(vec![w]);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""pinned_order":[{"folder":7},{"tab":0}]"#), "{json}");
        assert_eq!(serde_json::from_str::<SessionSnapshot>(&json).unwrap(), s);
        assert_eq!(s.version, 2);
    }
}
