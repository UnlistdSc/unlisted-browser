//! Shared frame pieces: header, banners, rail items, row menu and dialog overlay.

use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, Point, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, anchored, black, deferred, div,
    prelude::*, px,
};

use super::super::model::HistoryFilter;
use super::{Confirm, Dialog, DlFilter, LibraryView, Menu, MenuItem};
use crate::library_window::LibraryPage;
use crate::settings_window::settings::controls::{Act, ButtonKind, Pal, button, error_text, interactive, note, tnum};

/// The rail of every list page (History, Bookmarks, Downloads, Privacy): as wide as Settings'.
pub(crate) const RAIL_W: f32 = 232.;
pub(crate) const RAIL_ROW: f32 = 34.;

/// The accent line at the left edge of a rail's chosen row.
pub(crate) fn rail_mark(p: &Pal) -> Div {
    div().absolute().left(px(-1.)).top(px((RAIL_ROW - 2. - 16.) / 2.)).w(px(2.)).h(px(16.)).rounded_full().bg(p.accent)
}

thread_local! {
    /// Set by `render`: the viewport is narrower than 760 px (rail collapsed, content padding 20).
    pub(super) static NARROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl LibraryView {
    /// Header (56): title, then search and the page actions; selection mode swaps them for
    /// "N selected", Delete and Cancel.
    pub(super) fn header(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let mut h = div()
            .h(px(56.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    // The site's chapter counter ("02 / 04 ——") ahead of the title (not in Quiet).
                    .when(p.ren.is_some_and(|r| !r.nero), |d| {
                        let n = match self.page {
                            LibraryPage::History => 1,
                            LibraryPage::Bookmarks => 2,
                            LibraryPage::Downloads => 3,
                            LibraryPage::Archive => 4,
                        };
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .font_family(veil_design::nero::typography::MONO_FONT)
                                .text_size(px(12.))
                                .line_height(px(14.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text3)
                                .child(div().text_color(p.accent).child(format!("{n:02}")))
                                .child("/ 04")
                                .child(div().ml(px(4.)).w(px(22.)).h(px(1.)).bg(p.text.opacity(0.15))),
                        )
                    })
                    .child(
                        div()
                            .font_family(crate::theme::TITLE_FONT)
                            .text_size(px(if p.ren.is_some() { 22. } else { 20. }))
                            .line_height(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(self.page.title()),
                    ),
            )
            .child(div().flex_1());
        if self.page == LibraryPage::History && !self.private && !self.selected.is_empty() {
            let n = self.selected.len();
            let delete = Self::act(cx, |this, _, cx| this.delete_selected(cx));
            let cancel = Self::act(cx, |this, _, cx| {
                this.selected.clear();
                cx.notify();
            });
            return h
                .child(tnum(div().text_color(p.text).child(SharedString::from(format!("{n} selected")))))
                .child(button("sel-delete", "Delete", ButtonKind::Danger, true, p, delete))
                .child(button("sel-cancel", "Cancel", ButtonKind::Normal, true, p, cancel));
        }
        let searchable = self.page == LibraryPage::Downloads || !self.private;
        if self.narrow && self.page != LibraryPage::Archive {
            h = h.child(self.category_button(p, cx));
        }
        if searchable {
            h = h.child(div().w(px(280.)).min_w(px(120.)).flex_shrink().child(self.search.clone()));
        }
        match self.page {
            LibraryPage::History if !self.private => {
                let open = Self::act(cx, |this, window, cx| this.show_clear_modal(window, cx));
                h = h.child(button("clear-data", "Clear browsing data\u{2026}", ButtonKind::Normal, true, p, open));
            }
            LibraryPage::Downloads => {
                let folder = Self::act(cx, |this, _, cx| {
                    if !crate::downloads::open_download_folder() {
                        this.notice = Some("The Downloads folder could not be opened.".into());
                    }
                    cx.notify();
                });
                let any = !crate::downloads::items(cx, self.private).iter().all(|i| matches!(i.state, veil_engine::DownloadState::InProgress | veil_engine::DownloadState::Paused));
                let more = self.ellipsis("dl-more", p, cx, move |this, pos, _, cx| {
                    let ask = Self::act(cx, |this, _, cx| {
                        this.confirm = Some(Confirm::ClearDownloads);
                        cx.notify();
                    });
                    let items = vec![super::MenuItem { label: "Clear completed history".into(), danger: false, enabled: any, checked: None, act: ask }];
                    this.open_menu(pos, items, cx);
                });
                h = h.child(button("dl-folder", "Open download folder", ButtonKind::Normal, true, p, folder)).child(more);
            }
            LibraryPage::Archive if !self.private => {
                let ask = Self::act(cx, |this, _, cx| {
                    this.confirm = Some(Confirm::ClearArchive);
                    cx.notify();
                });
                let any = self.ar_loaded && (!self.ar_entries.is_empty() || !self.query.trim().is_empty());
                h = h.child(button("ar-clear", "Clear archive", ButtonKind::Normal, any, p, ask));
            }
            LibraryPage::Bookmarks if !self.private => {
                let folder = Self::act(cx, |this, window, cx| this.open_dialog(Dialog::NewFolder, None, window, cx));
                let add = Self::act(cx, |this, window, cx| this.open_dialog(Dialog::AddBookmark, None, window, cx));
                h = h
                    .child(button("bm-folder", "New folder", ButtonKind::Normal, true, p, folder))
                    .child(button("bm-add", "Add bookmark", ButtonKind::Normal, true, p, add));
            }
            _ => {}
        }
        h
    }

    /// Confirmation and notice bars under the header.
    pub(super) fn banner(&self, p: &Pal, cx: &mut Context<Self>) -> Option<Div> {
        let mut col = div().flex().flex_col().flex_none();
        let mut any = false;
        if let Some(c) = &self.confirm {
            any = true;
            let (message, label, run): (String, &str, Act) = match c {
                Confirm::ClearDownloads => (
                    "Remove completed downloads from the list? The files stay on your disk.".into(),
                    "Clear",
                    Self::act(cx, |this, _, cx| {
                        crate::downloads::clear_completed(cx, None, this.private, true);
                        this.confirm = None;
                        cx.notify();
                    }),
                ),
                Confirm::ClearArchive => (
                    "Remove every archived tab? This can't be undone.".into(),
                    "Clear archive",
                    Self::act(cx, |this, _, cx| {
                        this.confirm = None;
                        this.ar_cursor = None;
                        this.write(cx, |s| s.clear_archive());
                        cx.notify();
                    }),
                ),
                Confirm::DeleteFile(id, path, name) => {
                    let (id, path) = (*id, path.clone());
                    (
                        format!("Delete \"{name}\" from your disk? This can't be undone."),
                        "Delete file",
                        Self::act(cx, move |this, _, cx| {
                            this.confirm = None;
                            match crate::downloads::delete_file(&path) {
                                Ok(()) => {
                                    this.exists.remove(&id.0);
                                }
                                Err(e) => this.notice = Some(format!("The file could not be deleted: {e}")),
                            }
                            cx.notify();
                        }),
                    )
                }
                Confirm::DeleteFolder(id, title) => {
                    let id = *id;
                    (
                        format!("Remove the folder \"{title}\" and everything in it?"),
                        "Remove",
                        Self::act(cx, move |this, _, cx| {
                            this.confirm = None;
                            this.write(cx, |s| s.remove_bookmark(id));
                            cx.notify();
                        }),
                    )
                }
            };
            let cancel = Self::act(cx, |this, _, cx| {
                this.confirm = None;
                cx.notify();
            });
            col = col.child(Self::bar(
                p,
                div().min_w_0().text_color(p.text).child(SharedString::from(message)),
                button("confirm-cancel", "Cancel", ButtonKind::Normal, true, p, cancel),
                Some(button("confirm-run", label, ButtonKind::Danger, true, p, run)),
            ));
        }
        if let Some(n) = &self.notice {
            any = true;
            let dismiss = Self::act(cx, |this, _, cx| {
                this.notice = None;
                cx.notify();
            });
            col = col.child(Self::bar(
                p,
                error_text(SharedString::from(n.clone()), p),
                button("notice-dismiss", "Dismiss", ButtonKind::Normal, true, p, dismiss),
                None,
            ));
        }
        any.then_some(col)
    }

    /// A list row with a hairline under it (Nero: rows between thin lines, no boxes).
    pub(super) fn hair(row: impl IntoElement, p: &Pal) -> Div {
        div()
            .w_full()
            .relative()
            .child(row)
            .child(div().absolute().left(px(8.)).right(px(8.)).bottom_0().h(px(1.)).bg(p.border))
    }

    /// Confirmation / notice line: between two hairlines, no fill.
    fn bar(p: &Pal, text: Div, a: Stateful<Div>, b: Option<Stateful<Div>>) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .mx(px(24.))
            .mt(px(8.))
            .py(px(8.))
            .border_y_1()
            .border_color(p.border)
            .child(text)
            .child(div().flex().flex_none().gap(px(8.)).child(a).children(b))
    }

    /// Rail row (34): label, optional count. The chosen one as in Settings: filled, with the accent
    /// line at its left edge.
    pub(crate) fn rail_item(
        id: impl Into<ElementId>,
        label: &str,
        count: Option<usize>,
        indent: f32,
        selected: bool,
        p: &Pal,
        act: Act,
    ) -> Stateful<Div> {
        let (hover, text, fill) = (p.st.hover, p.text, p.st.selected);
        let el = div()
            .id(id)
            .relative()
            .h(px(RAIL_ROW))
            .pl(px(12. + indent))
            .pr(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_color(if selected { p.text } else { p.text2 })
            .when(selected, move |d| d.bg(fill).font_weight(FontWeight::MEDIUM))
            .when(!selected, move |d| d.hover(move |s| s.bg(hover).text_color(text)))
            .when(selected, |d| d.child(rail_mark(p)))
            .child(div().min_w_0().truncate().child(SharedString::from(label.to_owned())))
            .children(count.map(|n| tnum(div().text_size(px(12.)).text_color(p.text3).child(SharedString::from(n.to_string())))));
        interactive(el, true, p, act)
    }

    pub(crate) fn rail_shell(p: &Pal) -> Stateful<Div> {
        div()
            .id("rail")
            .w(px(RAIL_W))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .overflow_y_scroll()
            .bg(p.sidebar)
    }

    /// Centred content column, at most 960 wide, 32 px side padding (20 below 760 px, A7.2).
    pub(crate) fn content_shell(inner: impl IntoElement) -> Div {
        if crate::browser_window::renaissance_enabled() {
            return div().flex_1().min_w_0().min_h(px(0.)).flex().justify_center().child(
                div().w_full().max_w(px(840.)).h_full().flex().flex_col().px(px(16.)).pt(px(8.)).child(inner),
            );
        }
        let pad = if NARROW.with(std::cell::Cell::get) { 20. } else { 32. };
        div().flex_1().min_w_0().min_h(px(0.)).flex().justify_center().child(
            div().w_full().max_w(px(960.)).h_full().flex().flex_col().px(px(pad)).pt(px(16.)).child(inner),
        )
    }

    /// Current category shown on the collapsed rail button.
    fn category_label(&self) -> String {
        match self.page {
            LibraryPage::History => self.hist_filter.label().to_owned(),
            LibraryPage::Downloads => Self::dl_label(self.dl_filter).to_owned(),
            LibraryPage::Archive => String::new(),
            LibraryPage::Bookmarks => {
                self.cur.and_then(|id| self.all_bm.iter().find(|b| b.id == id)).map_or_else(|| "Bookmarks".to_owned(), |f| f.title.clone())
            }
        }
    }

    /// The rail's entries as menu items (viewport narrower than 760 px).
    fn category_items(&self, cx: &mut Context<Self>) -> Vec<MenuItem> {
        match self.page {
            LibraryPage::History => HistoryFilter::ALL
                .into_iter()
                .map(|f| MenuItem {
                    label: f.label().into(),
                    danger: false,
                    enabled: true,
                    checked: Some(self.hist_filter == f),
                    act: Self::act(cx, move |this, _, cx| {
                        this.hist_filter = f;
                        this.rebuild_history();
                        cx.notify();
                    }),
                })
                .collect(),
            LibraryPage::Downloads => [DlFilter::All, DlFilter::Active, DlFilter::Completed, DlFilter::Failed]
                .into_iter()
                .map(|f| MenuItem {
                    label: Self::dl_label(f).into(),
                    danger: false,
                    enabled: true,
                    checked: Some(self.dl_filter == f),
                    act: Self::act(cx, move |this, _, cx| {
                        this.dl_filter = f;
                        cx.notify();
                    }),
                })
                .collect(),
            LibraryPage::Archive => Vec::new(),
            LibraryPage::Bookmarks => self
                .picker_rows()
                .into_iter()
                .map(|(id, depth, title)| MenuItem {
                    label: format!("{}{title}", "\u{2003}".repeat(depth)).into(),
                    danger: false,
                    enabled: true,
                    checked: Some(self.cur == id),
                    act: Self::act(cx, move |this, _, cx| this.select_folder(id, cx)),
                })
                .collect(),
        }
    }

    /// Header button that replaces the rail below 760 px; opens the categories as a menu.
    fn category_button(&self, p: &Pal, cx: &mut Context<Self>) -> Stateful<Div> {
        let (hover, text, ring) = (p.st.hover, p.text, p.ring);
        div()
            .id("category-button")
            .h(px(34.))
            .px(px(10.))
            .flex_none()
            .max_w(px(160.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(p.border)
            .text_color(p.text)
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(text))
            .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                let items = this.category_items(cx);
                this.open_menu(ev.position(), items, cx);
            }))
            .child(div().min_w_0().truncate().child(SharedString::from(self.category_label())))
            .child(crate::assets::icon("down", 12., p.text3))
    }

    /// Ellipsis button (24); opens a menu at the click position.
    pub(super) fn ellipsis(
        &self,
        id: impl Into<ElementId>,
        p: &Pal,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, Point<Pixels>, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let (hover, text, ring) = (p.st.hover, p.text, p.ring);
        div()
            .id(id)
            .w(px(24.))
            .h(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(p.r_btn))
            .border_1()
            .border_color(gpui::transparent_black())
            .group("lib-ellipsis")
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(text))
            .when(crate::focus_visible::keyboard(), |d| d.focus(move |s| s.border_color(ring)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                cx.stop_propagation();
                f(this, ev.position(), window, cx);
            }))
            .child(crate::assets::icon("more", 16., p.text2).group_hover("lib-ellipsis", move |s| s.text_color(text)))
    }

    pub(super) fn menu_overlay(&self, menu: &Menu, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let mut card = div()
            .id("row-menu")
            .min_w(px(188.))
            .py(px(4.))
            .flex()
            .flex_col()
            .rounded(px(p.r_menu))
            .border_1()
            .border_color(p.border)
            .bg(p.elevated)
            .shadow_lg()
            .occlude();
        let this = cx.entity().downgrade();
        for (i, item) in menu.items.iter().enumerate() {
            let act = item.act.clone();
            let t = this.clone();
            let run: Act = std::rc::Rc::new(move |window, app| {
                t.update(app, |s, cx| s.close_menu(cx)).ok();
                act(window, app);
            });
            let hover = p.st.hover;
            let el = div()
                .id(("menu-item", i))
                .mx(px(4.))
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(if item.danger { p.danger } else { p.text })
                .gap(px(6.))
                .when(item.enabled, move |d| d.hover(move |s| s.bg(hover)))
                .when_some(item.checked, |d, on| {
                    d.child(div().w(px(14.)).flex_none().when(on, |d| d.child(crate::assets::icon("check", 14., p.text))))
                })
                .child(item.label.clone());
            card = card.child(interactive(el, item.enabled, p, run));
        }
        deferred(
            div()
                .id("menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_menu(cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| this.close_menu(cx)))
                .child(anchored().position(menu.pos).snap_to_window_with_margin(px(8.)).child(card)),
        )
        .with_priority(10)
        .into_any_element()
    }

    /// Folder list of the Add / Move dialogs: Tab / Shift+Tab walk the rows, Enter or Space picks,
    /// Up / Down move the choice.
    fn folder_picker(&self, p: &Pal, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("folder-picker")
            .max_h(px(168.))
            .flex()
            .flex_col()
            .p(px(4.))
            .overflow_y_scroll()
            .rounded(px(p.r_input))
            .border_1()
            .border_color(p.border)
            .bg(p.surface);
        for (i, (id, depth, title)) in self.picker_rows().into_iter().enumerate() {
            let selected = self.dlg_folder == id;
            let (hover, sel) = (p.st.hover, p.st.selected);
            let act = Self::act(cx, move |this, _, cx| {
                this.dlg_folder = id;
                cx.notify();
            });
            let el = div()
                .id(("pick", i))
                .h(px(28.))
                .flex_none()
                .pl(px(8. + 12. * depth as f32))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(p.r_btn))
                .border_1()
                .border_color(gpui::transparent_black())
                .text_color(if selected { p.text } else { p.text2 })
                .when(selected, move |d| d.bg(sel))
                .when(!selected, move |d| d.hover(move |s| s.bg(hover)))
                .child(div().w(px(16.)).flex_none().when(selected, |d| d.child(crate::assets::icon("check", 14., p.text))))
                .child(div().min_w_0().truncate().child(SharedString::from(title)));
            list = list.child(interactive(el, true, p, act));
        }
        div().flex().flex_col().gap(px(4.)).child(note("Folder", p)).child(list)
    }

    /// Modal dialog of the Bookmarks page (Add / New folder / Edit / Move).
    pub(super) fn dialog_overlay(&self, d: Dialog, p: &Pal, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let target_folder = self.dlg_target.as_ref().is_some_and(|t| t.is_folder);
        let (title, ok_label) = match d {
            Dialog::AddBookmark => ("Add bookmark", "Add"),
            Dialog::NewFolder => ("New folder", "Create"),
            Dialog::Edit if target_folder => ("Rename folder", "Save"),
            Dialog::Edit => ("Edit bookmark", "Save"),
            Dialog::Move => ("Move to\u{2026}", "Move"),
        };
        let field = |label: &str, input: gpui::Entity<crate::text_input::TextInput>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(note(SharedString::from(label.to_owned()), p))
                .child(input)
        };
        let mut body = div().flex().flex_col().gap(px(12.)).px(px(20.)).pb(px(8.));
        if d == Dialog::Move {
            let name = self.dlg_target.as_ref().map(|t| t.title.clone()).unwrap_or_default();
            body = body.child(note(SharedString::from(format!("Move \"{name}\" to:")), p));
        } else {
            body = body.child(field("Name", self.dlg_name.clone()));
        }
        if d == Dialog::AddBookmark || (d == Dialog::Edit && !target_folder) {
            body = body.child(field("Address", self.dlg_url.clone()));
        }
        if d == Dialog::AddBookmark || d == Dialog::Move {
            body = body.child(self.folder_picker(p, cx));
        } else if d == Dialog::NewFolder {
            let place = match self.cur.and_then(|id| self.all_bm.iter().find(|b| b.id == id)) {
                Some(f) => format!("Created inside \"{}\".", f.title),
                None => "Created at the top level of Bookmarks.".to_owned(),
            };
            body = body.child(note(SharedString::from(place), p));
        }
        if let Some(e) = self.dlg_error {
            body = body.child(error_text(e, p));
        }
        let cancel = Self::act(cx, |this, window, cx| this.close_dialog(window, cx));
        let ok = Self::act(cx, |this, window, cx| this.submit_dialog(window, cx));
        let card = div()
            .id("dialog-card")
            .track_focus(&self.dlg_focus)
            .w(px(400.))
            .max_w(gpui::relative(0.95))
            .flex()
            .flex_col()
            .rounded(px(p.r_dialog))
            .border_1()
            .border_color(p.border)
            .bg(p.elevated)
            .shadow_lg()
            .occlude()
            .child(div().px(px(20.)).pt(px(16.)).pb(px(12.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(title))
            .child(body)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(16.))
                    .child(button("dlg-cancel", "Cancel", ButtonKind::Normal, true, p, cancel))
                    .child(button("dlg-ok", ok_label, ButtonKind::Primary, true, p, ok)),
            );
        div()
            .id("dialog-scrim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(black().opacity(0.5))
            .occlude()
            .child(card)
            .into_any_element()
    }
}

/// Empty state (`library_window::empty_page`; classic has its illustrated one).
pub(super) fn empty(glyph: &'static str, title: &str, hint: Option<&str>, p: &Pal) -> AnyElement {
    if !crate::browser_window::renaissance_enabled() {
        return crate::settings_window::settings::fx::empty_state(glyph, title, hint, p);
    }
    crate::library_window::empty_page(glyph, title, hint, p)
}
