//! Single-line text input with IME, selection, clipboard, undo and horizontal scrolling.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    Hsla, InspectorElementId, IntoElement, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, Render, ShapedLine, SharedString, Style, Subscription, Task,
    TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{ThemeExt, font_family, hsla};

actions!(
    veil_text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        Submit,
        SubmitReverse,
        SubmitCtrl,
        SubmitAlt,
        Cancel,
    ]
);

pub(crate) const KEY_CONTEXT: &str = "TextInput";
const MAX_BYTES: usize = 64 * 1024;
const UNDO_LIMIT: usize = 100;
const BLINK: Duration = Duration::from_millis(530);
/// Clipboard held by another process: retry the paste every 25 ms for up to half a second.
const PASTE_RETRY: Duration = Duration::from_millis(25);
const PASTE_RETRIES: usize = 20;

pub(crate) fn bind_keys(cx: &mut App) {
    let c = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, c),
        KeyBinding::new("ctrl-delete", DeleteWordRight, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("ctrl-left", WordLeft, c),
        KeyBinding::new("ctrl-right", WordRight, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        KeyBinding::new("shift-home", SelectHome, c),
        KeyBinding::new("shift-end", SelectEnd, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("shift-insert", Paste, c),
        KeyBinding::new("ctrl-c", Copy, c),
        KeyBinding::new("ctrl-insert", Copy, c),
        KeyBinding::new("ctrl-x", Cut, c),
        KeyBinding::new("shift-delete", Cut, c),
        KeyBinding::new("ctrl-z", Undo, c),
        KeyBinding::new("ctrl-y", Redo, c),
        KeyBinding::new("ctrl-shift-z", Redo, c),
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", SubmitReverse, c),
        KeyBinding::new("ctrl-enter", SubmitCtrl, c),
        KeyBinding::new("alt-enter", SubmitAlt, c),
        KeyBinding::new("escape", Cancel, c),
    ]);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextInputEvent {
    Changed(String),
    Submitted(String),
    /// Shift+Enter.
    SubmittedReverse(String),
    /// Ctrl+Enter / Alt+Enter.
    SubmittedWith(String, SubmitMod),
    Cancelled,
    Focused,
    Blurred,
}

/// Modifier of an Enter press that is not a plain submit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitMod {
    Ctrl,
    Alt,
}

/// Editing commands that can be applied from outside (context menus).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditOp {
    Undo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

/// Theme-relative text tone used by unfocused display segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextTone {
    Primary,
    Secondary,
    Muted,
}

/// A styled piece of the unfocused presentation. The concatenation is display-only;
/// the underlying text is untouched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaySegment {
    pub text: String,
    pub tone: TextTone,
}

#[derive(Clone)]
struct Snapshot {
    text: SharedString,
    selection: Range<usize>,
}

/// The character a masked input shows for each character of its text.
const MASK: char = '\u{2022}';

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    scroll_x: Pixels,
    select_all_on_focus: bool,
    chrome: bool,
    chrome_height: Option<f32>,
    /// Text size overriding the theme's UI size (logical px).
    font_size: Option<f32>,
    /// Text (not the placeholder) in the theme's monospace face: the address bar's URLs.
    mono: bool,
    /// Shown as bullets and never copied (passwords).
    masked: bool,
    unfocused_display: Option<Vec<DisplaySegment>>,
    caret_visible: bool,
    blink_task: Option<Task<()>>,
    /// Retries a paste while another process holds the clipboard open.
    paste_task: Option<Task<()>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Selection to restore (instead of select-all) when focus returns after a menu.
    keep_selection: Option<Range<usize>>,
    /// Cleans clipboard text before it is inserted (the address bar strips quotes and breaks).
    paste_filter: Option<fn(&str) -> String>,
    /// The window lost activation while this field kept GPUI focus (GPUI reports that as a blur).
    /// The draft, selection and owner state stay; reactivation is not a new focus.
    window_inactive: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn sanitize(s: &str) -> String {
    s.chars().filter_map(|c| if c == '\t' { Some(' ') } else if c.is_control() { None } else { Some(c) }).collect()
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

impl TextInput {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let subscriptions = vec![
            cx.on_focus(&focus_handle, window, Self::handle_focus),
            cx.on_blur(&focus_handle, window, Self::handle_blur),
            cx.observe_window_activation(window, Self::handle_activation),
        ];
        Self {
            focus_handle,
            content: SharedString::default(),
            placeholder: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
            scroll_x: px(0.),
            select_all_on_focus: false,
            chrome: true,
            chrome_height: None,
            font_size: None,
            mono: false,
            masked: false,
            unfocused_display: None,
            caret_visible: true,
            blink_task: None,
            paste_task: None,
            undo: Vec::new(),
            redo: Vec::new(),
            keep_selection: None,
            paste_filter: None,
            window_inactive: false,
            _subscriptions: subscriptions,
        }
    }

    // ---- public API -------------------------------------------------------------------------

    pub fn text(&self) -> &str {
        &self.content
    }

    /// Replace the text programmatically. Does not emit `Changed`.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = sanitize(text);
        if self.content.as_ref() == text.as_str() {
            return;
        }
        self.content = text.into();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_x = px(0.);
        self.undo.clear();
        self.redo.clear();
        cx.notify();
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// `set_placeholder` that does nothing (no repaint) when the text is the same.
    pub fn set_placeholder_if_changed(&mut self, placeholder: &str, cx: &mut Context<Self>) {
        if self.placeholder.as_ref() != placeholder {
            self.set_placeholder(placeholder.to_owned(), cx);
        }
    }

    pub fn set_select_all_on_focus(&mut self, on: bool) {
        self.select_all_on_focus = on;
    }

    /// Clean clipboard text with `filter` before inserting it (Ctrl+V, Shift+Insert, menu Paste).
    pub fn set_paste_filter(&mut self, filter: fn(&str) -> String) {
        self.paste_filter = Some(filter);
    }

    /// With chrome (default) the input draws its own field background, border and focus ring.
    pub fn set_chrome(&mut self, chrome: bool, cx: &mut Context<Self>) {
        self.chrome = chrome;
        cx.notify();
    }

    /// Set the text (not the placeholder) in the theme's monospace face.
    /// Password mode: the text shows as bullets, and copy and cut do nothing.
    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked != masked {
            self.masked = masked;
            cx.notify();
        }
    }

    /// Byte offset in the shown text of byte offset `i` of the content (a bullet per character
    /// when masked).
    fn display_index(&self, i: usize) -> usize {
        if !self.masked {
            return i;
        }
        self.content.get(..i).map_or(0, |s| s.chars().count()) * MASK.len_utf8()
    }

    /// Content byte offset of byte offset `d` of the shown text.
    fn content_index(&self, d: usize) -> usize {
        if !self.masked {
            return d;
        }
        let n = d / MASK.len_utf8();
        self.content.char_indices().nth(n).map_or(self.content.len(), |(i, _)| i)
    }

    pub fn set_mono(&mut self, mono: bool, cx: &mut Context<Self>) {
        self.mono = mono;
        cx.notify();
    }

    /// Height of the field when drawing its own chrome (logical px).
    pub fn set_chrome_height(&mut self, h: f32, cx: &mut Context<Self>) {
        self.chrome_height = Some(h.clamp(20.0, 64.0));
        cx.notify();
    }

    /// Text size in logical px; `None` follows the theme's UI size.
    pub fn set_font_size(&mut self, size: Option<f32>, cx: &mut Context<Self>) {
        if self.font_size != size {
            self.font_size = size;
            cx.notify();
        }
    }

    /// Styled presentation used while the input is not focused (e.g. a compact URL).
    pub fn set_unfocused_display(&mut self, display: Option<Vec<DisplaySegment>>, cx: &mut Context<Self>) {
        if self.unfocused_display != display {
            self.unfocused_display = display;
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Set the selection (clamped to the text) without needing focus.
    pub fn set_selection(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let len = self.content.len();
        let (a, b) = (range.start.min(len), range.end.min(len));
        self.selected_range = a..b.max(a);
        self.selection_reversed = false;
        self.touch(cx);
    }

    /// Focus the field and keep the current selection instead of selecting everything.
    pub fn focus_keep_selection(&mut self, window: &mut Window) {
        self.keep_selection = Some(self.selected_range.clone());
        self.focus_handle.focus(window);
    }

    /// Apply an editing command to the current selection.
    pub fn edit_op(&mut self, op: EditOp, window: &mut Window, cx: &mut Context<Self>) {
        match op {
            EditOp::Undo => self.undo(&Undo, window, cx),
            EditOp::Cut => self.cut(&Cut, window, cx),
            EditOp::Copy => self.copy(&Copy, window, cx),
            EditOp::Paste => self.paste(&Paste, window, cx),
            EditOp::Delete => {
                if !self.selected_range.is_empty() {
                    self.edit(self.selected_range.clone(), "", cx);
                }
            }
            EditOp::SelectAll => self.select_all_text(cx),
        }
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.touch(cx);
    }

    // ---- focus / blink ----------------------------------------------------------------------

    fn handle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.window_inactive) {
            // The window came back (Alt+Tab): the field never lost focus, nothing to reset.
            self.restart_blink(window, cx);
            cx.notify();
            return;
        }
        if let Some(keep) = self.keep_selection.take() {
            let len = self.content.len();
            self.selected_range = keep.start.min(len)..keep.end.min(len);
            self.selection_reversed = false;
        } else if self.select_all_on_focus {
            self.selected_range = 0..self.content.len();
            self.selection_reversed = false;
        }
        self.restart_blink(window, cx);
        cx.emit(TextInputEvent::Focused);
        cx.notify();
    }

    fn handle_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus_handle.is_focused(window) {
            // GPUI reports a window deactivation as a blur, but focus stays here. Keep the draft
            // and the selection: switching apps to copy a URL and pasting it back must replace
            // the selected text, not land inside a restored address.
            self.window_inactive = true;
            self.blink_task = None;
            self.caret_visible = true;
            cx.notify();
            return;
        }
        self.finish_blur(cx);
    }

    /// The window is active again: if focus moved elsewhere meanwhile (no blur is reported for
    /// that while the window is inactive), this field ends its edit now.
    fn handle_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() && self.window_inactive && !self.focus_handle.is_focused(window) {
            self.finish_blur(cx);
        }
    }

    fn finish_blur(&mut self, cx: &mut Context<Self>) {
        self.window_inactive = false;
        self.blink_task = None;
        self.keep_selection = None;
        self.caret_visible = true;
        self.marked_range = None;
        self.is_selecting = false;
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.scroll_x = px(0.);
        cx.emit(TextInputEvent::Blurred);
        cx.notify();
    }

    /// Show the caret and (re)start the blink timer. The timer only exists while focused and
    /// motion is enabled; it wakes twice a second and is dropped on blur.
    fn restart_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.caret_visible = true;
        self.blink_task = None;
        if !self.focus_handle.is_focused(window) || !cx.theme().motion.enabled {
            return;
        }
        self.blink_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let alive = this
                    .update_in(cx, |this, window, cx| {
                        if window.is_window_active() {
                            this.caret_visible = !this.caret_visible;
                            cx.notify();
                        } else if !this.caret_visible {
                            this.caret_visible = true;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    /// Selection or caret moved: make the caret solid and repaint.
    fn touch(&mut self, cx: &mut Context<Self>) {
        self.caret_visible = true;
        cx.notify();
    }

    // ---- movement / selection ---------------------------------------------------------------

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.touch(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.touch(cx);
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(i, _)| (i < offset).then_some(i)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(i, _)| (i > offset).then_some(i)).unwrap_or(self.content.len())
    }

    fn previous_word(&self, offset: usize) -> usize {
        let mut it = self.content[..offset].char_indices().rev().peekable();
        while let Some(&(_, c)) = it.peek() {
            if class(c) != Class::Space {
                break;
            }
            it.next();
        }
        let Some(&(mut idx, c)) = it.peek() else { return 0 };
        let cls = class(c);
        while let Some(&(i, c)) = it.peek() {
            if class(c) != cls {
                break;
            }
            idx = i;
            it.next();
        }
        idx
    }

    fn next_word(&self, offset: usize) -> usize {
        let rest = &self.content[offset..];
        let mut it = rest.char_indices().peekable();
        if let Some(&(_, c)) = it.peek() {
            let cls = class(c);
            if cls != Class::Space {
                while let Some(&(_, c)) = it.peek() {
                    if class(c) != cls {
                        break;
                    }
                    it.next();
                }
            }
        }
        while let Some(&(_, c)) = it.peek() {
            if class(c) != Class::Space {
                break;
            }
            it.next();
        }
        offset + it.peek().map_or(rest.len(), |&(i, _)| i)
    }

    fn word_range_at(&self, offset: usize) -> Range<usize> {
        if self.content.is_empty() {
            return 0..0;
        }
        let offset = offset.min(self.content.len());
        let cls_at = self.content[offset..].chars().next().map(class);
        let cls_before = self.content[..offset].chars().next_back().map(class);
        let cls = cls_at.or(cls_before).unwrap_or(Class::Other);
        let mut start = offset;
        for (i, c) in self.content[..offset].char_indices().rev() {
            if class(c) != cls {
                break;
            }
            start = i;
        }
        let mut end = offset;
        for (i, c) in self.content[offset..].char_indices() {
            if class(c) != cls {
                break;
            }
            end = offset + i + c.len_utf8();
        }
        start..end
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word(self.cursor_offset()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(self.cursor_offset()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_word(self.cursor_offset()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_word(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.content.len(), cx);
    }

    // ---- editing ----------------------------------------------------------------------------

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.content.clone(), selection: self.selected_range.clone() }
    }

    fn push_undo(&mut self) {
        if self.undo.len() >= UNDO_LIMIT {
            self.undo.remove(0);
        }
        let s = self.snapshot();
        self.undo.push(s);
        self.redo.clear();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.caret_visible = true;
        cx.emit(TextInputEvent::Changed(self.content.to_string()));
        cx.notify();
    }

    /// Replace `range` with `new_text` (already validated as a char range).
    fn edit(&mut self, range: Range<usize>, new_text: &str, cx: &mut Context<Self>) {
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        let mut text = sanitize(new_text);
        let room = MAX_BYTES.saturating_sub(self.content.len() - range.len());
        if text.len() > room {
            let mut cut = room;
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
        }
        if text.is_empty() && range.is_empty() {
            return;
        }
        if self.marked_range.is_none() {
            self.push_undo();
        }
        let mut s = String::with_capacity(self.content.len() + text.len());
        s.push_str(&self.content[..range.start]);
        s.push_str(&text);
        s.push_str(&self.content[range.end..]);
        self.content = s.into();
        let pos = range.start + text.len();
        self.selected_range = pos..pos;
        self.selection_reversed = false;
        self.marked_range = None;
        self.changed(cx);
    }

    fn delete_or(&mut self, target: usize, cx: &mut Context<Self>) {
        let range = if self.selected_range.is_empty() {
            let c = self.cursor_offset();
            c.min(target)..c.max(target)
        } else {
            self.selected_range.clone()
        };
        self.edit(range, "", cx);
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_or(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_or(self.next_boundary(self.cursor_offset()), cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_or(self.previous_word(self.cursor_offset()), cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_or(self.next_word(self.cursor_offset()), cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        match cx.read_from_clipboard() {
            Some(item) => {
                self.paste_task = None;
                if let Some(text) = item.text() {
                    self.insert_pasted(&text, cx);
                }
            }
            // The clipboard could not be opened: another process (clipboard history, a password
            // manager, remote desktop) holds it right after a copy. Try again for a moment
            // instead of dropping the paste.
            None => {
                tracing::debug!("clipboard busy, paste retried");
                self.paste_task = Some(cx.spawn_in(window, async move |this, cx| {
                    for _ in 0..PASTE_RETRIES {
                        cx.background_executor().timer(PASTE_RETRY).await;
                        let done = this
                            .update(cx, |this, cx| match cx.read_from_clipboard() {
                                Some(item) => {
                                    if let Some(text) = item.text() {
                                        this.insert_pasted(&text, cx);
                                    }
                                    true
                                }
                                None => false,
                            })
                            .unwrap_or(true);
                        if done {
                            return;
                        }
                    }
                    tracing::warn!("clipboard stayed busy, paste dropped");
                }));
            }
        }
    }

    fn insert_pasted(&mut self, text: &str, cx: &mut Context<Self>) {
        let text: String = match self.paste_filter {
            Some(filter) => filter(text),
            // Newlines are removed rather than turned into spaces so pasted URLs stay intact.
            None => text.chars().filter(|c| *c != '\n' && *c != '\r').collect(),
        };
        let range = self.marked_range.clone().unwrap_or_else(|| self.selected_range.clone());
        self.edit(range, &text, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.edit(self.selected_range.clone(), "", cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev) = self.undo.pop() {
            let cur = self.snapshot();
            self.redo.push(cur);
            self.restore(prev, cx);
        }
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.redo.pop() {
            let cur = self.snapshot();
            self.undo.push(cur);
            self.restore(next, cx);
        }
    }

    fn restore(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        self.content = s.text;
        self.selected_range = s.selection;
        self.selection_reversed = false;
        self.marked_range = None;
        self.changed(cx);
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        // An active IME composition owns Enter; the platform commits it before we see this.
        cx.emit(TextInputEvent::Submitted(self.content.to_string()));
    }

    fn submit_reverse(&mut self, _: &SubmitReverse, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::SubmittedReverse(self.content.to_string()));
    }

    fn submit_ctrl(&mut self, _: &SubmitCtrl, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::SubmittedWith(self.content.to_string(), SubmitMod::Ctrl));
    }

    fn submit_alt(&mut self, _: &SubmitAlt, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::SubmittedWith(self.content.to_string(), SubmitMod::Alt));
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Cancelled);
    }

    // ---- mouse ------------------------------------------------------------------------------

    fn index_for_x(&self, x: Pixels) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref()) else {
            return 0;
        };
        if self.content.is_empty() {
            return 0;
        }
        self.content_index(line.closest_index_for_x(x - bounds.left() + self.scroll_x)).min(self.content.len())
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) {
            window.focus(&self.focus_handle);
            if self.select_all_on_focus {
                self.select_all_text(cx);
                return;
            }
        }
        let idx = self.index_for_x(event.position.x);
        match event.click_count {
            1 => {
                self.is_selecting = true;
                if event.modifiers.shift {
                    self.select_to(idx, cx);
                } else {
                    self.move_to(idx, cx);
                }
            }
            2 => {
                self.selected_range = self.word_range_at(idx);
                self.selection_reversed = false;
                self.touch(cx);
            }
            _ => self.select_all_text(cx),
        }
    }

    // ---- UTF-16 helpers for IME -------------------------------------------------------------

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut u8o, mut u16c) = (0, 0);
        for ch in self.content.chars() {
            if u16c >= offset {
                break;
            }
            u16c += ch.len_utf16();
            u8o += ch.len_utf8();
        }
        u8o
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut u16o, mut u8c) = (0, 0);
        for ch in self.content.chars() {
            if u8c >= offset {
                break;
            }
            u8c += ch.len_utf8();
            u16o += ch.len_utf16();
        }
        u16o
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        self.edit(range, new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        let new_text = sanitize(new_text);
        if self.marked_range.is_none() {
            self.push_undo();
        }
        let mut s = String::with_capacity(self.content.len() + new_text.len());
        s.push_str(&self.content[..range.start]);
        s.push_str(&new_text);
        s.push_str(&self.content[range.end..]);
        if s.len() > MAX_BYTES {
            return;
        }
        self.content = s.into();
        self.marked_range = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .map(|r| r.start + range.start..r.end + range.start)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selected_range.end = self.selected_range.end.min(self.content.len());
        self.selected_range.start = self.selected_range.start.min(self.selected_range.end);
        self.selection_reversed = false;
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(self.display_index(range.start)) - self.scroll_x, bounds.top()),
            point(bounds.left() + line.x_for_index(self.display_index(range.end)) - self.scroll_x, bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let bounds = self.last_bounds?;
        let line = self.last_layout.as_ref()?;
        if !bounds.contains(&p) {
            return None;
        }
        let utf8 = self.content_index(line.index_for_x(p.x - bounds.left() + self.scroll_x)?).min(self.content.len());
        Some(self.offset_to_utf16(utf8))
    }
}

// ---- element ------------------------------------------------------------------------------------

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    line: ShapedLine,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_x: Pixels,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let theme = cx.theme().clone();
        let input = self.input.read(cx);
        let focused = input.focus_handle.is_focused(window);
        let style = window.text_style();
        let font = style.font();
        let text_color = hsla(theme.palette.text);
        let muted = hsla(theme.palette.text_muted);

        // Text + per-run colours.
        let marked = if focused { input.marked_range.clone() } else { None };
        let (display, runs): (SharedString, Vec<TextRun>) = if input.content.is_empty() {
            let t = input.placeholder.clone();
            let n = t.len();
            (t, vec![TextRun { len: n, font: font.clone(), color: hsla(theme.palette.text_secondary), background_color: None, underline: None, strikethrough: None }])
        } else if let (false, Some(segs)) = (focused, input.unfocused_display.as_ref()) {
            let mut text = String::new();
            let mut runs = Vec::new();
            for s in segs.iter().filter(|s| !s.text.is_empty()) {
                let color: Hsla = match s.tone {
                    TextTone::Primary => text_color,
                    TextTone::Secondary => hsla(theme.palette.text_muted),
                    TextTone::Muted => muted,
                };
                text.push_str(&s.text);
                runs.push(TextRun { len: s.text.len(), font: font.clone(), color, background_color: None, underline: None, strikethrough: None });
            }
            (text.into(), runs)
        } else if input.masked {
            let shown: String = std::iter::repeat_n(MASK, input.content.chars().count()).collect();
            let n = shown.len();
            (shown.into(), vec![TextRun { len: n, font: font.clone(), color: text_color, background_color: None, underline: None, strikethrough: None }])
        } else {
            let base = TextRun { len: input.content.len(), font: font.clone(), color: text_color, background_color: None, underline: None, strikethrough: None };
            let runs = if let Some(m) = marked.as_ref() {
                vec![
                    TextRun { len: m.start, ..base.clone() },
                    TextRun {
                        len: m.end - m.start,
                        underline: Some(UnderlineStyle { color: Some(text_color), thickness: px(1.0), wavy: false }),
                        ..base.clone()
                    },
                    TextRun { len: base.len - m.end, ..base },
                ]
                .into_iter()
                .filter(|r| r.len > 0)
                .collect()
            } else {
                vec![base]
            };
            (input.content.clone(), runs)
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(display, font_size, &runs, None);

        let mut scroll_x = input.scroll_x;
        let (mut caret, mut selection) = (None, None);
        if focused {
            let cursor = input.cursor_offset().min(input.content.len());
            let cursor_x = line.x_for_index(input.display_index(cursor));
            let view_w = bounds.size.width;
            let caret_w = px(1.0);
            if cursor_x - scroll_x > view_w - caret_w {
                scroll_x = cursor_x - view_w + caret_w;
            }
            if cursor_x < scroll_x {
                scroll_x = cursor_x;
            }
            let max_scroll = (line.width + caret_w - view_w).max(px(0.));
            scroll_x = scroll_x.clamp(px(0.), max_scroll);

            let r = &input.selected_range;
            if r.is_empty() {
                if input.caret_visible {
                    caret = Some(fill(
                        Bounds::new(
                            point(bounds.left() + cursor_x - scroll_x, bounds.top() + px(1.)),
                            size(caret_w, bounds.size.height - px(2.)),
                        ),
                        text_color,
                    ));
                }
            } else {
                selection = Some(fill(
                    Bounds::from_corners(
                        point(bounds.left() + line.x_for_index(input.display_index(r.start)) - scroll_x, bounds.top()),
                        point(bounds.left() + line.x_for_index(input.display_index(r.end)) - scroll_x, bounds.bottom()),
                    ),
                    hsla(theme.palette.selection),
                ));
            }
        } else {
            scroll_x = px(0.);
        }
        Prepaint { line, caret, selection, scroll_x }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);

        // Drag selection keeps working when the pointer leaves the field.
        let input = self.input.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture && ev.dragging() && input.read(cx).is_selecting {
                input.update(cx, |i, cx| {
                    let idx = i.index_for_x(ev.position.x);
                    i.select_to(idx, cx);
                });
            }
        });
        let input = self.input.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture && input.read(cx).is_selecting {
                input.update(cx, |i, _| i.is_selecting = false);
            }
        });

        let line_height = window.line_height();
        let scroll_x = prepaint.scroll_x;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(sel) = prepaint.selection.take() {
                window.paint_quad(sel);
            }
            let origin = point(bounds.origin.x - scroll_x, bounds.origin.y);
            let _ = prepaint.line.paint(origin, line_height, window, cx);
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });

        let line = prepaint.line.clone();
        self.input.update(cx, |i, _| {
            i.last_layout = Some(line);
            i.last_bounds = Some(bounds);
            i.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus_handle.is_focused(window);
        let size_px = self.font_size.unwrap_or(theme.typography.ui_font_size);
        let line_h = (size_px * 1.4).round();
        let radius = veil_design::radius::CONTROL;

        let mut root = div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::submit_reverse))
            .on_action(cx.listener(Self::submit_ctrl))
            .on_action(cx.listener(Self::submit_alt))
            .on_action(cx.listener(Self::cancel))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, window, _cx| {
                if this.focus_handle.is_focused(window) {
                    window.blur();
                }
            }))
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .font_family(if self.mono && !self.content.is_empty() {
                font_family(&theme.typography.mono_font, true)
            } else {
                font_family(&theme.typography.ui_font, false)
            })
            .text_size(px(size_px))
            .line_height(px(line_h))
            .text_color(hsla(theme.palette.text));

        if self.chrome && crate::browser_window::renaissance_enabled() {
            // Renaissance field: canvas fill, divider edge, radius 6, focus token while focused.
            let t = crate::browser_window::RenaissanceTokens::from_theme(&theme);
            let ring = t.focus;
            let edge = if focused { ring } else { t.divider };
            root = root
                .h(px(self.chrome_height.unwrap_or(32.)))
                .px(px(10.))
                .rounded(px(veil_design::renaissance::metrics::RADIUS))
                .bg(t.canvas)
                .border_1()
                .border_color(edge);
            if !focused {
                root = root.hover(move |s| s.border_color(t.muted));
            }
        } else if self.chrome {
            // PDR §8/§10: search fields are raised surfaces, radius 9 (omnibox family), a
            // stronger edge on hover and the focus ring while focused.
            let st = crate::theme::state_tokens(&theme);
            let border = if focused {
                crate::focus_visible::field_edge(hsla(theme.palette.focus_ring), st.border_strong)
            } else {
                hsla(theme.palette.border)
            };
            root = root
                .h(px(self.chrome_height.unwrap_or_else(|| crate::theme::control_height(&theme))))
                .px(px(10.))
                .rounded(px(radius))
                .bg(hsla(theme.palette.elevated))
                .border_1()
                .border_color(border);
            if !focused {
                root = root.hover(move |s| s.border_color(st.border_strong));
            }
        }

        root.child(div().flex_1().min_w_0().overflow_hidden().child(TextElement { input: cx.entity() }))
    }
}
