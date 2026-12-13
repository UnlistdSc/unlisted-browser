//! Types of the organisation model (D-022): pinned-section folders (PRD TAB-03) and the
//! drag-and-drop vocabulary of [`crate::tabs::TabModel::move_item`].

use crate::tabs::TabId;

/// Maximum folder nesting (a root-level folder has depth 1).
pub const MAX_FOLDER_DEPTH: usize = 5;
/// Maximum folder name length in characters.
pub const MAX_FOLDER_NAME: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    /// Space id (`SpaceDef::id`).
    pub space: u32,
    pub parent: Option<FolderId>,
    pub name: String,
    /// Short glyph / emoji, empty = default folder icon.
    pub icon: String,
    /// `#RRGGBB` or empty (= no colour).
    pub color: String,
    pub collapsed: bool,
}

/// Rendering view of the pinned section of a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PinnedNode {
    Tab(TabId),
    Folder(FolderId, Vec<PinnedNode>),
}

/// What is being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DragItem {
    Tab(TabId),
    Folder(FolderId),
}

/// Where it is dropped. Indices count siblings *after* the dragged item was taken out and
/// are clamped to the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// The window's Essentials grid (tabs only).
    Essentials { index: usize },
    /// The pinned section of `space`: root level (`parent: None`) or inside a folder.
    Pinned { space: u32, parent: Option<FolderId>, index: usize },
    /// The "today" list (unpinned tabs) of `space` (tabs only).
    Today { space: u32, index: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// The dragged tab/folder does not exist.
    UnknownItem,
    /// The target folder does not exist or belongs to another space than the target.
    UnknownTarget,
    /// A folder cannot go into itself or one of its descendants.
    Cycle,
    /// The result would nest folders deeper than [`MAX_FOLDER_DEPTH`].
    TooDeep,
    /// Folders can only live in a pinned section.
    FolderNotAllowedHere,
}

/// `#RRGGBB` (hex digits) or empty.
pub fn valid_folder_color(c: &str) -> bool {
    c.is_empty() || (c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}
