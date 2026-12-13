//! Sidebar sections (TAB-01) and folders (TAB-03): the Essentials grid, the pinned tree of the
//! active space with its folders, the "Clear" separator and the today list; inline folder
//! rename and the organisation actions of the context menus.
//!
//! Every tree row sits in a fixed-height slot (`row_slot`) that is never displaced: the slot is
//! measured (so the drag code knows the natural layout), the row inside it is what moves in a
//! drag preview.

use gpui::{Entity, Subscription, Transformation, percentage};
use veil_core::folders::{DragItem, DropTarget, Folder, FolderId, MAX_FOLDER_DEPTH, PinnedNode};

use super::organise::{self, LIST_GAP};
use super::*;

/// Indent per folder level (DIP).
pub(in crate::browser_window) const INDENT: f32 = 12.0;
/// Distance between two stacked rows.
pub(in crate::browser_window) const PITCH: f32 = ROW_H + LIST_GAP;
/// Height of the separator row with the "Clear" button.
pub(in crate::browser_window) const CLEAR_H: f32 = 28.0;

/// Folder colours of the context menu: name and `#RRGGBB`.
pub(in crate::browser_window) const FOLDER_COLORS: [(&str, &str); 8] = [
    ("Red", "#E5646E"),
    ("Orange", "#E8985A"),
    ("Yellow", "#D9B85C"),
    ("Green", "#6DBE7F"),
    ("Teal", "#4FB8AE"),
    ("Blue", "#6A9BEA"),
    ("Purple", "#A57FE0"),
    ("Pink", "#E27FB5"),
];

/// True when `id` is a pinned row of `nodes` that is on screen (every folder above it open).
pub(in crate::browser_window) fn visible_in_tree(nodes: &[PinnedNode], id: TabId, model: &veil_core::tabs::TabModel) -> bool {
    nodes.iter().any(|n| match n {
        PinnedNode::Tab(t) => *t == id,
        PinnedNode::Folder(f, kids) => model.folder(*f).is_some_and(|f| !f.collapsed) && visible_in_tree(kids, id, model),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(in crate::browser_window) enum Group {
    Essential,
    Pinned,
    Today,
}

/// One visible row of the pinned / today lists (tree order).
#[derive(Clone, Debug)]
pub(in crate::browser_window) struct SideRow {
    pub key: DragItem,
    pub depth: usize,
    pub parent: Option<FolderId>,
    pub group: Group,
}

pub(in crate::browser_window) struct Rename {
    pub folder: FolderId,
    pub input: Entity<TextInput>,
    focus_pending: bool,
    _sub: Subscription,
}

#[derive(Default)]
pub(in crate::browser_window) struct SideState {
    pub rename: Option<Rename>,
}

/// Organisation actions of the context menus.
#[derive(Clone, Debug)]
pub(in crate::browser_window) enum OrgAct {
    NewFolder(Option<FolderId>),
    RenameFolder(FolderId),
    DeleteFolder(FolderId),
    FolderColor(FolderId, String),
    ToggleEssential(TabId),
    MoveToFolder(TabId, FolderId),
    /// Out of its folder, to the end of the pinned list.
    PinRoot(TabId),
    MoveToSpace(TabId, u32),
}

pub(in crate::browser_window) fn parse_color(s: &str) -> Option<Hsla> {
    if s.len() != 7 || !s.starts_with('#') {
        return None;
    }
    let v = u32::from_str_radix(&s[1..], 16).ok()?;
    Some(gpui::rgb(v).into())
}

impl BrowserWindow {
    /// What the rail and the strip show: the Essentials, then the active space's pinned tabs
    /// (tree order) and today tabs.
    pub(in crate::browser_window) fn visible_tabs(&self) -> Vec<(TabId, Group)> {
        fn walk(nodes: &[PinnedNode], out: &mut Vec<(TabId, Group)>) {
            for n in nodes {
                match n {
                    PinnedNode::Tab(t) => out.push((*t, Group::Pinned)),
                    PinnedNode::Folder(_, kids) => walk(kids, out),
                }
            }
        }
        let space = self.model.active_space();
        let mut v: Vec<(TabId, Group)> = self.model.essentials().into_iter().map(|t| (t, Group::Essential)).collect();
        walk(&self.model.pinned_tree(space), &mut v);
        v.extend(self.model.today_tabs(space).into_iter().map(|t| (t, Group::Today)));
        v
    }

    /// The icon of a tab everywhere it is drawn: the favicon, else a letter tile. Internal
    /// pages never show a favicon (they are native), and an empty icon never happens.
    pub(in crate::browser_window) fn tab_icon(&self, tab: &Tab, active: bool, c: &Colors) -> AnyElement {
        if !tab.is_internal()
            && let Some(img) = self.favicons.get(&tab.id).cloned()
        {
            return gpui::img(gpui::ImageSource::Render(img)).size(px(16.)).flex_none().into_any_element();
        }
        let letter = if tab.is_internal() { internal_initial(tab) } else { host_initial(tab) };
        fav_tile(letter, active, c).into_any_element()
    }

    // ---- sections ------------------------------------------------------------------------------

    /// A fixed-height slot for a tree row: measured at its natural place, the row inside moves.
    pub(in crate::browser_window) fn row_slot(&self, key: DragItem, depth: usize, inner: impl IntoElement) -> AnyElement {
        div()
            .relative()
            .h(px(ROW_H))
            .mb(px(LIST_GAP))
            .flex_none()
            .pl(px(depth as f32 * INDENT))
            .child(organise::probe_item(&self.drag.rects, key))
            .child(inner)
            .into_any_element()
    }

    /// The pinned tree: rows (and their slots), plus the height they take now. `rows` receives
    /// the visible rows in order.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::browser_window) fn side_tree(
        &self,
        nodes: &[PinnedNode],
        depth: usize,
        parent: Option<FolderId>,
        w: f32,
        active: Option<TabId>,
        c: &Colors,
        cx: &mut Context<Self>,
        rows: &mut Vec<SideRow>,
    ) -> (Vec<AnyElement>, f32) {
        let mut out = Vec::new();
        let mut h = 0.0;
        for n in nodes {
            match n {
                PinnedNode::Tab(id) => {
                    let Some(t) = self.model.tab(*id) else { continue };
                    rows.push(SideRow { key: DragItem::Tab(*id), depth, parent, group: Group::Pinned });
                    let el = self.tab_button(t, TabKind::Row(w - depth as f32 * INDENT), Some(*id) == active, c, cx);
                    out.push(self.row_slot(DragItem::Tab(*id), depth, el));
                    h += PITCH;
                }
                PinnedNode::Folder(fid, kids) => {
                    let Some(f) = self.model.folder(*fid) else { continue };
                    let target = if f.collapsed { 0.0 } else { 1.0 };
                    let p = anim::value(&format!("folder:{}", fid.0), target, target, Category::Sidebar);
                    rows.push(SideRow { key: DragItem::Folder(*fid), depth, parent, group: Group::Pinned });
                    let row = self.folder_row(f, p, w - depth as f32 * INDENT, c, cx);
                    let row = self.drag_decorate(row, DragItem::Folder(*fid));
                    out.push(self.row_slot(DragItem::Folder(*fid), depth, row));
                    h += PITCH;
                    if p > 0.001 && !kids.is_empty() {
                        let (kid_els, full) = self.side_tree(kids, depth + 1, Some(*fid), w, active, c, cx, rows);
                        let now = (full * p).round();
                        h += now;
                        let clip = p < 0.999;
                        let hidden = self.drag_hidden(DragItem::Folder(*fid));
                        out.push(
                            div()
                                .w_full()
                                .h(px(now))
                                .flex_none()
                                .when(clip, |d| d.overflow_hidden().opacity(p))
                                .when(hidden, |d| d.opacity(0.0))
                                .child(div().w_full().flex_none().flex().flex_col().children(kid_els))
                                .into_any_element(),
                        );
                    }
                }
            }
        }
        (out, h)
    }

    fn folder_row(&self, f: &Folder, p: f32, w: f32, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let fid = f.id;
        let tint = parse_color(&f.color);
        let chevron = div().size(px(14.)).flex_none().flex().items_center().justify_center().child(
            crate::assets::icon("forward", 12.0, c.text3).with_transformation(Transformation::rotate(percentage(0.25 * p))),
        );
        let glyph: AnyElement = if f.icon.is_empty() {
            let name = if tint.is_some() { "folder-fill" } else { "folder" };
            crate::assets::icon(name, 16.0, tint.unwrap_or(c.text2)).into_any_element()
        } else {
            div().size(px(16.)).flex_none().flex().items_center().justify_center().child(f.icon.clone()).into_any_element()
        };
        let base = div()
            .id(("folder", fid.0 as usize))
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(6.))
            .pr(px(8.))
            .rounded(px(ROW_RADIUS))
            .text_size(px(c.size))
            .text_color(c.text2);
        if let Some(r) = self.side.rename.as_ref().filter(|r| r.folder == fid) {
            let field = div()
                .flex_1()
                .min_w_0()
                .h(px(24.))
                .px(px(6.))
                .flex()
                .items_center()
                .rounded(px(veil_design::radius::PANEL))
                .bg(c.st.hover)
                .border_1()
                .border_color(c.ring)
                .text_color(c.text)
                .child(r.input.clone());
            return base.child(chevron).child(glyph).child(field);
        }
        let name: SharedString = if f.name.is_empty() { "Untitled".into() } else { f.name.clone().into() };
        let shown = fit_text(cx, &name, FontWeight::NORMAL, c.size, w - 6.0 - 14.0 - 6.0 - 16.0 - 6.0 - 8.0 - 2.0);
        let (hover, text) = (c.row_hover, c.text);
        let toggle = act(cx, move |this, _, cx| {
            this.model.toggle_folder_collapsed(fid);
            app::mark_session_dirty(cx);
            cx.notify();
        });
        // Hover fades like the tab rows.
        let key: SharedString = format!("folderh:{}", fid.0).into();
        let hv = anim::value(&key, f32::from(anim::is_hovered(&key)), 0.0, Category::Hover);
        let base = base
            .when(hv > 0.001, |d| d.bg(hover.opacity(hv)).text_color(c.text2.blend(text.opacity(hv))))
            .on_hover(move |h: &bool, window, _| {
                anim::set_hover(&key, *h);
                window.refresh();
            });
        let el = base.child(chevron).child(glyph).child(
            div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(shown),
        );
        focusable(el, c, toggle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    if ev.click_count >= 2 {
                        // The two clicks of the double click toggled twice: the state is as it
                        // was; the name becomes editable.
                        this.drag_cancel_press();
                        this.begin_rename(fid, window, cx);
                    } else {
                        this.item_press(DragItem::Folder(fid), ev.position, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_folder_menu(fid, ev.position, window, cx);
                }),
            )
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                match k.key.as_str() {
                    "f2" => {
                        cx.stop_propagation();
                        this.begin_rename(fid, window, cx);
                    }
                    "right" | "left" => {
                        cx.stop_propagation();
                        this.model.set_folder_collapsed(fid, k.key == "left");
                        app::mark_session_dirty(cx);
                        cx.notify();
                    }
                    "menu" => {
                        cx.stop_propagation();
                        let pos = window.mouse_position();
                        this.open_folder_menu(fid, pos, window, cx);
                    }
                    "f10" if k.modifiers.shift => {
                        cx.stop_propagation();
                        let pos = window.mouse_position();
                        this.open_folder_menu(fid, pos, window, cx);
                    }
                    _ => {}
                }
            }))
    }

    /// The thin separator between the pinned tree and today, with the "Clear" button.
    pub(in crate::browser_window) fn clear_row(&self, has_today: bool, dy: f32, c: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let (hover, text, text3) = (c.st.hover, c.text, c.text3);
        let btn = focusable(
            div()
                .id("clear-today")
                .h(px(22.))
                .px(px(8.))
                .flex()
                .items_center()
                .flex_none()
                .rounded(px(veil_design::radius::PANEL))
                .text_size(px(c.size - 1.0))
                .text_color(text3)
                .hover(move |s| s.bg(hover).text_color(text))
                .child("Clear"),
            c,
            act(cx, |this, window, cx| this.clear_today(window, cx)),
        );
        div()
            .relative()
            .h(px(CLEAR_H))
            .flex_none()
            .child(organise::probe(&self.drag.sep))
            .child(
                div()
                    .relative()
                    .top(px(dy))
                    .size_full()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // Translucent text colour: reads on any tint (an opaque border colour clashes with it).
                    .child(div().flex_1().h(px(1.)).ml(px(6.)).bg(c.text.opacity(0.14)))
                    .children(has_today.then_some(btn)),
            )
            .into_any_element()
    }

    // ---- rename --------------------------------------------------------------------------------

    pub(in crate::browser_window) fn begin_rename(&mut self, folder: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.model.folder(folder).map(|f| f.name.clone()) else { return };
        self.close_popup(window, cx, false);
        self.side.rename = None;
        let input = cx.new(|cx| {
            let mut i = TextInput::new(window, cx);
            i.set_chrome(false, cx);
            i.set_select_all_on_focus(true);
            i.set_text(&name, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &TextInputEvent, window, cx| match ev {
            TextInputEvent::Submitted(t) => this.finish_rename(Some(t.clone()), true, window, cx),
            TextInputEvent::Cancelled => this.finish_rename(None, true, window, cx),
            TextInputEvent::Blurred => {
                let t = this.side.rename.as_ref().map(|r| r.input.read(cx).text().to_owned());
                this.finish_rename(t, false, window, cx);
            }
            _ => {}
        });
        self.side.rename = Some(Rename { folder, input, focus_pending: true, _sub: sub });
        cx.notify();
    }

    pub(in crate::browser_window) fn finish_rename(&mut self, text: Option<String>, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.side.rename.take() else { return };
        if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
            self.model.rename_folder(r.folder, &t);
            app::mark_session_dirty(cx);
        }
        if refocus {
            self.focus_content(window, cx);
        }
        cx.notify();
    }

    /// Called from render while the sidebar is built: focus a freshly opened rename field.
    pub(in crate::browser_window) fn rename_focus(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(r) = self.side.rename.as_mut().filter(|r| r.focus_pending) else { return };
        r.focus_pending = false;
        let input = r.input.clone();
        cx.defer_in(window, move |_, window, cx| input.update(cx, |i, _| i.focus(window)));
    }

    // ---- actions -------------------------------------------------------------------------------

    pub(in crate::browser_window) fn new_folder(&mut self, parent: Option<FolderId>, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.model.active_space();
        if let Some(p) = parent {
            self.model.set_folder_collapsed(p, false);
        }
        let Some(id) = self.model.create_folder(space, parent, "New folder") else {
            crate::toast::show(cx, "Folders can nest five levels deep", crate::toast::ToastKind::Info, None);
            return;
        };
        app::mark_session_dirty(cx);
        self.begin_rename(id, window, cx);
    }

    /// "Clear": closes the space's unpinned tabs (a lone new tab page stays), after the bulk
    /// close confirmation when that setting is on.
    pub(in crate::browser_window) fn clear_today(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.model.active_space();
        let active = self.model.active_id();
        let mut ids = self.model.today_tabs(space);
        ids.retain(|id| !(Some(*id) == active && self.model.tab(*id).is_some_and(|t| t.is_new_tab_page())));
        if ids.is_empty() {
            return;
        }
        if app::settings(cx).tabs.confirm_bulk_close {
            let Some(anchor) = active else { return };
            self.show_modal(modal::Modal::ConfirmClose { anchor, scope: None, ids }, window, cx);
        } else {
            self.perform_clear(&ids, window, cx);
        }
    }

    /// Closes `ids`; when the active tab is among them a fresh new tab page takes over first.
    pub(in crate::browser_window) fn perform_clear(&mut self, ids: &[TabId], window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = ids.iter().copied().filter(|id| self.model.tab(*id).is_some()).collect();
        let Some(active) = self.model.active_id() else { return };
        let anchor = if ids.contains(&active) {
            let (id, cmds) = self.model.open_new_tab(true);
            self.send(cmds);
            id
        } else {
            active
        };
        self.perform_bulk_close(anchor, &ids, window, cx);
    }

    pub(in crate::browser_window) fn run_org(&mut self, act: OrgAct, window: &mut Window, cx: &mut Context<Self>) {
        let space = self.model.active_space();
        match act {
            OrgAct::NewFolder(parent) => self.new_folder(parent, window, cx),
            OrgAct::RenameFolder(f) => self.begin_rename(f, window, cx),
            OrgAct::DeleteFolder(f) => {
                self.model.delete_folder(f);
                anim::forget(&format!("folder:{}", f.0));
                self.model_changed(window, cx);
            }
            OrgAct::FolderColor(f, color) => {
                self.model.set_folder_color(f, &color);
                app::mark_session_dirty(cx);
                cx.notify();
            }
            OrgAct::ToggleEssential(t) => {
                let on = !self.model.tab(t).is_some_and(|t| t.essential);
                self.model.set_essential(t, on);
                self.model_changed(window, cx);
            }
            OrgAct::MoveToFolder(t, f) => {
                let target = DropTarget::Pinned { space, parent: Some(f), index: usize::MAX };
                if self.model.move_item(DragItem::Tab(t), target).is_ok() {
                    self.model.set_folder_collapsed(f, false);
                }
                self.model_changed(window, cx);
            }
            OrgAct::PinRoot(t) => {
                self.model.move_item(DragItem::Tab(t), DropTarget::Pinned { space, parent: None, index: usize::MAX }).ok();
                self.model_changed(window, cx);
            }
            OrgAct::MoveToSpace(t, s) => {
                self.model.move_tab_to_space(t, s);
                self.model_changed(window, cx);
            }
        }
    }

    /// Folders of the active space in tree order with their depth (1 = root level).
    pub(in crate::browser_window) fn folder_list(&self) -> Vec<(FolderId, usize)> {
        fn walk(nodes: &[PinnedNode], depth: usize, out: &mut Vec<(FolderId, usize)>) {
            for n in nodes {
                if let PinnedNode::Folder(f, kids) = n {
                    out.push((*f, depth));
                    walk(kids, depth + 1, out);
                }
            }
        }
        let mut v = Vec::new();
        walk(&self.model.pinned_tree(self.model.active_space()), 1, &mut v);
        v
    }

    pub(in crate::browser_window) fn can_nest_in(&self, f: FolderId) -> bool {
        self.model.folder_depth(f) < MAX_FOLDER_DEPTH
    }
}

/// Tile letter of a native page: the initial of its title, else a V.
fn internal_initial(tab: &Tab) -> String {
    tab.title.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "V".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_parse() {
        assert!(parse_color("#E5646E").is_some());
        assert!(parse_color("").is_none());
        assert!(parse_color("E5646E").is_none());
        assert!(parse_color("#GG0000").is_none());
        for (_, c) in FOLDER_COLORS {
            assert!(veil_core::folders::valid_folder_color(c));
        }
    }
}
