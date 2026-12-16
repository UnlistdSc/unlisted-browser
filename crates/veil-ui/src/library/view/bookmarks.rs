//! Bookmarks page (spec A9.4): folder tree rail, rows 40, search across folders, add dialog.
//!
//! Add / edit / move dialogs with a folder picker. Not offered: import/export, drag and drop.

use std::ops::Range;

use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, uniform_list,
};
use veil_storage::Bookmark;

use super::super::model::{folder_path, host_of, normalize_bookmark_url, sort_bookmarks};
use super::{Confirm, Dialog, LibraryView, MenuItem};
use crate::settings_window::settings::controls::{ButtonKind, Pal, button, interactive, note, tnum};
use crate::theme::ThemeExt;

fn row_h() -> f32 {
    if crate::browser_window::renaissance_enabled() { 36.0 } else { 40.0 }
}

impl LibraryView {
    fn folders_of(&self, parent: Option<i64>) -> Vec<Bookmark> {
        let mut v: Vec<Bookmark> = self.all_bm.iter().filter(|b| b.is_folder && b.parent_id == parent).cloned().collect();
        sort_bookmarks(&mut v);
        v
    }

    /// Folders to show in the rail with their depth (expanded branches only).
    fn tree_rows(&self, parent: Option<i64>, depth: usize, out: &mut Vec<(usize, Bookmark, bool)>) {
        for f in self.folders_of(parent) {
            let has_children = self.all_bm.iter().any(|b| b.is_folder && b.parent_id == Some(f.id));
            let open = self.expanded.contains(&f.id);
            let id = f.id;
            out.push((depth, f, has_children));
            if open && has_children && depth < 32 {
                self.tree_rows(Some(id), depth + 1, out);
            }
        }
    }

    pub(super) fn select_folder(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.cur = id;
        // Reveal the selected folder in the tree.
        let mut cursor = id;
        let mut guard = 0;
        while let Some(f) = cursor.and_then(|i| self.all_bm.iter().find(|b| b.id == i)) {
            cursor = f.parent_id;
            if let Some(pid) = cursor {
                self.expanded.insert(pid);
            }
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        self.bm_sel = None;
        cx.notify();
    }

    pub(super) fn go_up(&mut self, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            return;
        }
        if let Some(cur) = self.cur {
            let parent = self.all_bm.iter().find(|b| b.id == cur).and_then(|b| b.parent_id);
            self.select_folder(parent, cx);
        }
    }

    pub(super) fn bookmarks_rail(&self, p: &Pal, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let mut rail = Self::rail_shell(p);
        let root = Self::act(cx, |this, _, cx| this.select_folder(None, cx));
        let mut rows = Vec::new();
        self.tree_rows(None, 0, &mut rows);
        // In line with the folders' names when some can be unfolded, with the page title otherwise.
        let nested = rows.iter().any(|r| r.2);
        rail = rail.child(Self::rail_item("bm-root", "All bookmarks", None, if nested { 16. } else { 0. }, self.cur.is_none(), p, root));
        for (depth, f, has_children) in rows {
            let id = f.id;
            let selected = self.cur == Some(id);
            let open = self.expanded.contains(&id);
            let hover = p.st.hover;
            let chevron = div()
                .id(("bm-chev", id as usize))
                .w(px(16.))
                .h(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(has_children, |d| {
                    d.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if !this.expanded.remove(&id) {
                            this.expanded.insert(id);
                        }
                        cx.notify();
                    }))
                })
                .when(has_children, |d| d.child(crate::assets::icon(if open { "down" } else { "right" }, 12., p.text3)));
            let act = Self::act(cx, move |this, _, cx| this.select_folder(Some(id), cx));
            let el = div()
                .id(("bm-tree", id as usize))
                .relative()
                .h(px(super::frame::RAIL_ROW))
                .pl(px(if nested { 8. } else { 12. } + 12. * depth as f32))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(if selected { p.text } else { p.text2 })
                .when(selected, |d| d.bg(p.st.selected).font_weight(gpui::FontWeight::MEDIUM))
                .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
                .when(selected, |d| d.child(super::frame::rail_mark(p)))
                .when(nested, |d| d.child(chevron))
                .child(div().min_w_0().truncate().child(SharedString::from(f.title.clone())));
            rail = rail.child(interactive(el, true, p, act));
        }
        rail
    }

    /// Rows of the current folder, or every match across folders (with their folder path).
    fn compute_view(&mut self) {
        let q = self.query.trim().to_lowercase();
        let mut rows: Vec<(Bookmark, Option<String>)> = if q.is_empty() {
            let mut v: Vec<Bookmark> = self.all_bm.iter().filter(|b| b.parent_id == self.cur).cloned().collect();
            sort_bookmarks(&mut v);
            v.into_iter().map(|b| (b, None)).collect()
        } else {
            let mut v: Vec<Bookmark> = self
                .all_bm
                .iter()
                .filter(|b| b.title.to_lowercase().contains(&q) || b.url.as_deref().is_some_and(|u| u.to_lowercase().contains(&q)))
                .cloned()
                .collect();
            sort_bookmarks(&mut v);
            v.into_iter().map(|b| (b.clone(), Some(folder_path(&self.all_bm, b.parent_id)))).collect()
        };
        rows.truncate(5000);
        self.bm_view = rows;
        if self.bm_sel.is_some_and(|i| i >= self.bm_view.len()) {
            self.bm_sel = None;
        }
    }

    pub(super) fn bookmarks_content(&mut self, p: &Pal, cx: &mut Context<Self>) -> Div {
        if !self.bm_loaded {
            return Self::content_shell(div());
        }
        if self.bm_failed {
            let retry = Self::act(cx, |this, _, cx| this.reload_bookmarks(cx));
            let el = div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(note("Bookmarks could not be loaded.", p))
                .child(button("bm-retry", "Retry", ButtonKind::Normal, true, p, retry));
            return Self::content_shell(el);
        }
        self.compute_view();
        let searching = !self.query.trim().is_empty();
        // At the top the page title says where this is.
        let crumbs = if !searching && self.cur.is_none() {
            div()
        } else if searching {
            div().h(px(28.)).flex().items_center().text_color(p.text3).child(tnum(div().child(SharedString::from(format!("{} results", self.bm_view.len())))))
        } else {
            self.breadcrumb(p, cx)
        };
        let body: AnyElement = if self.bm_view.is_empty() {
            if searching {
                super::frame::empty("search", "No matching bookmarks", Some("Try a different search."), p).into_any_element()
            } else {
                super::frame::empty("star", "No bookmarks here yet", Some("Use Add bookmark to save a page here."), p).into_any_element()
            }
        } else {
            div()
                .flex_1()
                .min_h(px(0.))
                .child(
                    uniform_list("bookmark-list", self.bm_view.len(), cx.processor(Self::render_bookmark_rows))
                        .track_scroll(self.bm_scroll.clone())
                        .size_full(),
                )
                .into_any_element()
        };
        Self::content_shell(div().size_full().flex().flex_col().when(searching || self.cur.is_some(), |d| d.gap(px(8.))).child(crumbs).child(body))
    }

    /// "Bookmarks / A / B" with every segment clickable.
    fn breadcrumb(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let mut chain: Vec<(Option<i64>, String)> = Vec::new();
        let mut cursor = self.cur;
        while let Some(f) = cursor.and_then(|i| self.all_bm.iter().find(|b| b.id == i)) {
            chain.push((Some(f.id), f.title.clone()));
            cursor = f.parent_id;
            if chain.len() > 64 {
                break;
            }
        }
        chain.push((None, "Bookmarks".into()));
        chain.reverse();
        let last = chain.len() - 1;
        let mut row = div().h(px(28.)).flex().items_center().gap(px(4.)).min_w_0().overflow_hidden();
        for (i, (id, title)) in chain.into_iter().enumerate() {
            if i > 0 {
                row = row.child(div().text_color(p.text3).child("/"));
            }
            let is_last = i == last;
            let el = div()
                .id(("crumb", i))
                .px(px(7.))
                .h(px(24.))
                .flex()
                .items_center()
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(if is_last { p.text } else { p.text2 })
                .child(SharedString::from(title));
            let act = Self::act(cx, move |this, _, cx| this.select_folder(id, cx));
            row = row.child(interactive(el, !is_last, p, act));
        }
        row
    }

    fn render_bookmark_rows(&mut self, range: Range<usize>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = crate::library_window::pal(cx.theme());
        range
            .filter_map(|ix| {
                let (b, path) = self.bm_view.get(ix)?.clone();
                let selected = self.bm_sel == Some(ix);
                let (hover, sel_bg) = (p.st.hover, p.st.selected);
                let title = if b.title.trim().is_empty() { b.url.clone().unwrap_or_default() } else { b.title.clone() };
                let count = self.all_bm.iter().filter(|c| c.parent_id == Some(b.id)).count();
                let sub = match (&path, b.is_folder) {
                    (Some(path), _) => path.clone(),
                    (None, true) => format!("{count} {}", if count == 1 { "item" } else { "items" }),
                    (None, false) => host_of(b.url.as_deref().unwrap_or("")),
                };
                let click_b = b.clone();
                let menu_b = b.clone();
                let ctx_b = b.clone();
                let mid_b = b.clone();
                // Row actions appear on hover or when the row holds the keyboard cursor.
                let more = self
                    .ellipsis(("bm-more", ix), &p, cx, move |this, pos, _, cx| {
                        this.bm_sel = Some(ix);
                        this.open_bookmark_menu(&menu_b, pos, cx);
                    })
                    .when(!selected, |d| d.invisible().group_hover("lib-row", |s| s.visible()));
                let row = div()
                    .id(("be", ix))
                    .group("lib-row")
                    .h(px(row_h()))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(p.r_btn))
                    .border_1()
                    .border_color(if selected { p.ring } else { gpui::transparent_black() })
                    .cursor_pointer()
                    .when(selected, move |d| d.bg(sel_bg))
                    .hover(move |s| s.bg(if selected { sel_bg } else { hover }))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.bm_sel = Some(ix);
                        // Folders navigate on click; a bookmark opens on double click (or Enter).
                        if click_b.is_folder || ev.click_count() >= 2 {
                            this.activate_bookmark(&click_b, cx);
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                            this.bm_sel = Some(ix);
                            if let Some(url) = mid_b.url.as_deref().filter(|_| !mid_b.is_folder) {
                                this.open_url_new_tab(url, false, cx);
                            }
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            this.bm_sel = Some(ix);
                            this.open_bookmark_menu(&ctx_b, ev.position, cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .child(crate::assets::icon(if b.is_folder { "folder" } else { "star" }, 14., p.text2)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(SharedString::from(title)))
                    .child(tnum(div().w(px(240.)).flex_none().truncate().text_color(p.text3).child(SharedString::from(sub))))
                    .child(more);
                Some(Self::hair(row, &p).into_any_element())
            })
            .collect()
    }

    pub(super) fn activate_bookmark(&mut self, b: &Bookmark, cx: &mut Context<Self>) {
        if b.is_folder {
            if !self.query.is_empty() {
                self.search.update(cx, |i, cx| i.set_text("", cx));
                self.query.clear();
            }
            self.select_folder(Some(b.id), cx);
        } else if let Some(url) = &b.url {
            self.open_url(url, cx);
        }
    }

    fn open_bookmark_menu(&mut self, b: &Bookmark, pos: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        let open_b = b.clone();
        items.push(MenuItem {
            label: if b.is_folder { "Open folder" } else { "Open" }.into(),
            danger: false,
            enabled: b.is_folder || b.url.is_some(),
            checked: None,
            act: Self::act(cx, move |this, _, cx| this.activate_bookmark(&open_b, cx)),
        });
        if let Some(url) = b.url.clone().filter(|_| !b.is_folder) {
            let tab_url = url.clone();
            items.push(MenuItem {
                label: "Open in new tab".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.open_url_new_tab(&tab_url, true, cx)),
            });
            items.push(MenuItem {
                label: "Copy URL".into(),
                danger: false,
                enabled: true,
                checked: None,
                act: Self::act(cx, move |this, _, cx| this.copy(&url, cx)),
            });
        }
        let (edit_b, move_b) = (b.clone(), b.clone());
        items.push(MenuItem {
            label: if b.is_folder { "Rename" } else { "Edit" }.into(),
            danger: false,
            enabled: true,
            checked: None,
            act: Self::act(cx, move |this, window, cx| this.open_dialog(Dialog::Edit, Some(edit_b.clone()), window, cx)),
        });
        items.push(MenuItem {
            label: "Move to\u{2026}".into(),
            danger: false,
            enabled: true,
            checked: None,
            act: Self::act(cx, move |this, window, cx| this.open_dialog(Dialog::Move, Some(move_b.clone()), window, cx)),
        });
        let id = b.id;
        let (is_folder, title) = (b.is_folder, b.title.clone());
        items.push(MenuItem {
            label: "Delete".into(),
            danger: true,
            enabled: true,
            checked: None,
            act: Self::act(cx, move |this, _, cx| {
                if is_folder {
                    this.confirm = Some(Confirm::DeleteFolder(id, title.clone()));
                    cx.notify();
                } else {
                    this.write(cx, move |s| s.remove_bookmark(id));
                }
            }),
        });
        self.open_menu(pos, items, cx);
    }

    pub(super) fn remove_bookmark_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((b, _)) = self.bm_view.get(ix).cloned() else { return };
        if b.is_folder {
            self.confirm = Some(Confirm::DeleteFolder(b.id, b.title));
            cx.notify();
        } else {
            let id = b.id;
            self.write(cx, move |s| s.remove_bookmark(id));
        }
    }

    // ---- dialogs ---------------------------------------------------------------------

    pub(super) fn open_dialog(&mut self, d: Dialog, target: Option<Bookmark>, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        self.dialog = Some(d);
        self.dlg_error = None;
        self.dlg_folder = match (&d, &target) {
            (Dialog::Move, Some(t)) => t.parent_id,
            _ => self.cur,
        };
        let (name, url) = match (&d, &target) {
            (Dialog::Edit, Some(t)) => (t.title.clone(), t.url.clone().unwrap_or_default()),
            _ => (String::new(), String::new()),
        };
        self.dlg_target = target;
        self.dlg_name.update(cx, |i, cx| {
            i.set_text(&name, cx);
            i.select_all_text(cx);
        });
        self.dlg_url.update(cx, |i, cx| i.set_text(&url, cx));
        if d == Dialog::Move {
            window.focus(&self.dlg_focus);
        } else {
            self.dlg_name.read(cx).focus(window);
        }
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_some() {
            self.dlg_target = None;
            window.focus(&self.focus);
            cx.notify();
        }
    }

    /// Folders offered by the picker with their depth, top level first. When moving an item,
    /// the item itself and everything below it are left out.
    pub(super) fn picker_rows(&self) -> Vec<(Option<i64>, usize, String)> {
        let exclude = if self.dialog == Some(Dialog::Move) { self.dlg_target.as_ref().map(|t| t.id) } else { None };
        let mut out: Vec<(Option<i64>, usize, String)> = vec![(None, 0, "Bookmarks".to_owned())];
        // Depth-first in sorted order: children are pushed reversed so they pop in order.
        let mut stack: Vec<(Option<i64>, usize)> = vec![(None, 0)];
        while let Some((parent, depth)) = stack.pop() {
            if let Some(f) = parent.and_then(|id| self.all_bm.iter().find(|b| b.id == id)) {
                out.push((Some(f.id), depth, f.title.clone()));
            }
            if depth >= 32 {
                continue;
            }
            let mut kids = self.folders_of(parent);
            kids.retain(|k| Some(k.id) != exclude);
            for k in kids.iter().rev() {
                stack.push((Some(k.id), depth + 1));
            }
        }
        out
    }

    /// Up / Down in the picker.
    pub(super) fn step_picker(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.picker_rows();
        let cur = rows.iter().position(|r| r.0 == self.dlg_folder).unwrap_or(0);
        let next = if down { (cur + 1).min(rows.len() - 1) } else { cur.saturating_sub(1) };
        self.dlg_folder = rows[next].0;
        cx.notify();
    }

    pub(super) fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.dialog else { return };
        let name = self.dlg_name.read(cx).text().trim().to_owned();
        match d {
            Dialog::NewFolder => {
                if name.is_empty() {
                    self.dlg_error = Some("Enter a name.");
                    cx.notify();
                    return;
                }
                let parent = self.cur;
                self.write(cx, move |s| s.add_folder(parent, &name));
            }
            Dialog::AddBookmark => {
                let url = match normalize_bookmark_url(self.dlg_url.read(cx).text()) {
                    Ok(u) => u,
                    Err(e) => {
                        self.dlg_error = Some(e);
                        cx.notify();
                        return;
                    }
                };
                let title = if name.is_empty() { host_of(&url) } else { name };
                let parent = self.dlg_folder;
                self.write(cx, move |s| s.add_bookmark_in(parent, &title, &url));
            }
            Dialog::Edit => {
                let Some(target) = self.dlg_target.clone() else { return };
                let (title, url) = if target.is_folder {
                    if name.is_empty() {
                        self.dlg_error = Some("Enter a name.");
                        cx.notify();
                        return;
                    }
                    (name, None)
                } else {
                    let url = match normalize_bookmark_url(self.dlg_url.read(cx).text()) {
                        Ok(u) => u,
                        Err(e) => {
                            self.dlg_error = Some(e);
                            cx.notify();
                            return;
                        }
                    };
                    (if name.is_empty() { host_of(&url) } else { name }, Some(url))
                };
                let id = target.id;
                self.write(cx, move |s| s.update_bookmark(id, &title, url));
            }
            Dialog::Move => {
                let Some(target) = self.dlg_target.clone() else { return };
                let dest = self.dlg_folder;
                // The picker never offers the item or its descendants; re-check against stale state.
                if !self.picker_rows().iter().any(|r| r.0 == dest) {
                    self.dlg_error = Some("That folder is not available.");
                    cx.notify();
                    return;
                }
                if dest != target.parent_id {
                    let id = target.id;
                    self.write(cx, move |s| s.move_bookmark(id, dest, i64::MAX));
                }
            }
        }
        self.close_dialog(window, cx);
    }
}
