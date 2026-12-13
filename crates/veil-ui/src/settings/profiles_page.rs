//! Settings â†’ Profiles (D-032): the list of profiles (open, rename, colour, delete) and a new
//! profile. Every action goes through `crate::profiles`, which re-reads `profiles.toml` first.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, Subscription,
    Window, div, prelude::*, px,
};
use veil_core::profiles::{Profile, ProfileColor};

use super::controls::{ButtonKind, Pal, button, error_text, heading, interactive, note};
use super::view::{SettingsView, new_input};
use crate::profiles;
use crate::text_input::{TextInput, TextInputEvent};

pub(super) struct ProfilesPage {
    name_input: Entity<TextInput>,
    /// Colour picked for the new profile; `None` = the first colour no profile uses.
    new_color: Option<ProfileColor>,
    new_error: Option<String>,
    /// The profile being edited (name and colour) and its field.
    editing: Option<String>,
    edit_input: Entity<TextInput>,
    edit_error: Option<String>,
    confirm_delete: Option<String>,
    /// Outcome of the last action: (text, is an error).
    message: Option<(String, bool)>,
}

impl ProfilesPage {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> (Self, Vec<Subscription>) {
        let name_input = new_input(window, cx, "Work, School, Shopping\u{2026}");
        let edit_input = new_input(window, cx, "Profile name");
        let subs = vec![
            cx.subscribe_in(&name_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.profiles.create(cx),
                TextInputEvent::Changed(_) => {
                    this.profiles.new_error = None;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&edit_input, window, |this, _, ev: &TextInputEvent, _, cx| match ev {
                TextInputEvent::Submitted(_) => this.profiles.save_edit(cx),
                TextInputEvent::Cancelled => {
                    this.profiles.editing = None;
                    cx.notify();
                }
                TextInputEvent::Changed(_) => {
                    this.profiles.edit_error = None;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        // Another profile may have changed the list since this process started, and profiles
        // open and close in other processes: re-read while the page is shown.
        let _ = profiles::refresh(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let alive = this.update(cx, |view, cx| {
                    if view.showing_profiles() && profiles::refresh(cx) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let page = ProfilesPage {
            name_input,
            new_color: None,
            new_error: None,
            editing: None,
            edit_input,
            edit_error: None,
            confirm_delete: None,
            message: None,
        };
        (page, subs)
    }

    fn create(&mut self, cx: &mut Context<SettingsView>) {
        let name = self.name_input.read(cx).text().to_owned();
        let color = self.new_color.unwrap_or_else(|| profiles::next_color(cx));
        match profiles::create(cx, &name, color) {
            Ok(p) => {
                self.name_input.update(cx, |i, cx| i.set_text("", cx));
                self.new_color = None;
                self.new_error = None;
                self.message = Some(match profiles::open(cx, &p.id) {
                    Ok(()) => (format!("\u{201c}{}\u{201d} was created and opens in a new window.", p.name), false),
                    Err(e) => (format!("\u{201c}{}\u{201d} was created, but it could not be opened: {e}", p.name), true),
                });
            }
            Err(e) => self.new_error = Some(e),
        }
        cx.notify();
    }

    fn start_edit(&mut self, p: &Profile, window: &mut Window, cx: &mut Context<SettingsView>) {
        self.editing = Some(p.id.clone());
        self.edit_error = None;
        self.confirm_delete = None;
        let name = p.name.clone();
        self.edit_input.update(cx, |i, cx| i.set_text(&name, cx));
        self.edit_input.read(cx).focus(window);
        cx.notify();
    }

    fn save_edit(&mut self, cx: &mut Context<SettingsView>) {
        let Some(id) = self.editing.clone() else { return };
        let name = self.edit_input.read(cx).text().to_owned();
        match profiles::rename(cx, &id, &name) {
            Ok(()) => {
                self.editing = None;
                self.edit_error = None;
                self.message = None;
            }
            Err(e) => self.edit_error = Some(e),
        }
        cx.notify();
    }

    fn delete(&mut self, id: &str, cx: &mut Context<SettingsView>) {
        let name = profiles::list(cx).into_iter().find(|p| p.id == id).map(|p| p.name).unwrap_or_default();
        self.confirm_delete = None;
        self.message = Some(match profiles::delete(cx, id) {
            Ok(()) => (format!("\u{201c}{name}\u{201d} and its data were deleted."), false),
            Err(e) => (e, true),
        });
        cx.notify();
    }
}

/// Test builds: records where a control is (`probes` in the test-state dump).
fn probe(name: String) -> Option<AnyElement> {
    #[cfg(feature = "ui-test-hooks")]
    {
        Some(crate::test_hooks::probe(name))
    }
    #[cfg(not(feature = "ui-test-hooks"))]
    {
        let _ = name;
        None
    }
}

/// A row of colour swatches; `selected` gets a ring.
fn swatches(tag: &'static str, selected: ProfileColor, p: &Pal, pick: impl Fn(ProfileColor) -> super::controls::Act) -> AnyElement {
    let ring = p.text;
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .children(ProfileColor::ALL.into_iter().enumerate().map(|(i, c)| {
            let on = c == selected;
            let dot = div()
                .id((tag, i))
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(if on { ring } else { gpui::transparent_black() })
                .child(div().size(px(14.)).rounded_full().bg(profiles::color(c)))
                .tooltip(crate::tooltip::tooltip(c.label()));
            interactive(dot, true, p, pick(c))
        }))
        .into_any_element()
}

impl SettingsView {
    pub(super) fn item_profile_list(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let list = profiles::list(cx);
        let current = profiles::current_id(cx);
        let page = &self.profiles;
        let rows = list.iter().enumerate().map(|(i, prof)| {
            let id = prof.id.clone();
            let this_window = prof.id == current;
            let open_now = profiles::is_open(cx, &prof.id);
            let status = if this_window {
                "This window"
            } else if open_now {
                "Open in another window"
            } else {
                ""
            };
            let editing = page.editing.as_deref() == Some(prof.id.as_str());
            let open_act = {
                let id = id.clone();
                Self::act(cx, move |this, _, cx| {
                    this.profiles.message = profiles::open(cx, &id).err().map(|e| (e, true));
                    cx.notify();
                })
            };
            let edit_act = {
                let prof = prof.clone();
                Self::act(cx, move |this, window, cx| this.profiles.start_edit(&prof, window, cx))
            };
            let ask_delete = {
                let id = id.clone();
                Self::act(cx, move |this, _, cx| {
                    this.profiles.confirm_delete = Some(id.clone());
                    this.profiles.editing = None;
                    cx.notify();
                })
            };
            let can_delete = !prof.is_default() && !this_window && !open_now;
            let delete_tip = if prof.is_default() {
                "The first profile cannot be deleted."
            } else if this_window {
                "Open another profile to delete this one."
            } else if open_now {
                "Close this profile's windows first."
            } else {
                "Delete this profile and its data."
            };
            let main = div()
                .h(px(44.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(profiles::avatar(prof, 28., 13.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(p.text).child(SharedString::from(prof.name.clone())))
                        .when(!status.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(p.text3).child(status))),
                )
                .when(!this_window, |d| {
                    d.child(button(("profile-open", i), "Open", ButtonKind::Normal, true, p, open_act).relative().children(probe(format!("profile-open:{id}"))))
                })
                .child(button(("profile-edit", i), "Edit", ButtonKind::Normal, !editing, p, edit_act).relative().children(probe(format!("profile-edit:{id}"))))
                .child(div().id(("profile-delete-wrap", i)).tooltip(crate::tooltip::tooltip(delete_tip)).child(button(
                    ("profile-delete", i),
                    "Delete",
                    ButtonKind::Normal,
                    can_delete,
                    p,
                    ask_delete,
                ).relative().children(probe(format!("profile-delete:{id}")))));
            let mut block = div().flex().flex_col().gap(px(6.)).border_b_1().border_color(p.border).child(main);
            if editing {
                let save = Self::act(cx, |this, _, cx| this.profiles.save_edit(cx));
                let cancel = Self::act(cx, |this, _, cx| {
                    this.profiles.editing = None;
                    cx.notify();
                });
                let pick = {
                    let id = id.clone();
                    let weak = cx.entity().downgrade();
                    move |c: ProfileColor| -> super::controls::Act {
                        let id = id.clone();
                        let weak = weak.clone();
                        Rc::new(move |_, cx| {
                            let r = profiles::set_color(cx, &id, c);
                            weak.update(cx, |this, cx| {
                                this.profiles.edit_error = r.err();
                                cx.notify();
                            })
                            .ok();
                        })
                    }
                };
                block = block.child(
                    div()
                        .pl(px(38.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(div().w(px(220.)).child(page.edit_input.clone()))
                                .child(button(("profile-save", i), "Save", ButtonKind::Primary, true, p, save))
                                .child(button(("profile-cancel", i), "Cancel", ButtonKind::Normal, true, p, cancel)),
                        )
                        .child(swatches("profile-colour", prof.color, p, pick))
                        .when_some(page.edit_error.clone(), |d, e| d.child(error_text(e, p))),
                );
            }
            if page.confirm_delete.as_deref() == Some(prof.id.as_str()) {
                let run = {
                    let id = id.clone();
                    Self::act(cx, move |this, _, cx| this.profiles.delete(&id, cx))
                };
                let cancel = Self::act(cx, |this, _, cx| {
                    this.profiles.confirm_delete = None;
                    cx.notify();
                });
                let text = format!(
                    "Delete \u{201c}{}\u{201d}? Its cookies and site logins, history, bookmarks, open tabs, spaces and settings are removed from this computer. This cannot be undone.",
                    prof.name
                );
                block = block.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .pl(px(38.))
                        .pb(px(8.))
                        .child(div().text_color(p.text).child(SharedString::from(text)))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(button(("profile-delete-cancel", i), "Cancel", ButtonKind::Normal, true, p, cancel))
                                .child(
                                    button(("profile-delete-run", i), "Delete profile", ButtonKind::Danger, true, p, run)
                                        .relative()
                                        .children(probe(format!("profile-delete-run:{id}"))),
                                ),
                        ),
                );
            }
            block
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading("Your profiles", p))
            .child(note(
                "Each profile keeps its own cookies and site logins, history, bookmarks, open tabs, spaces and settings. A profile opens in its own windows; several can be open at once.",
                p,
            ))
            .children(rows)
            .when_some(page.message.clone(), |d, (text, err)| d.child(if err { error_text(text, p) } else { note(text, p) }))
            .into_any_element()
    }

    pub(super) fn item_profile_new(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.profiles.new_color.unwrap_or_else(|| profiles::next_color(cx));
        let create = Self::act(cx, |this, _, cx| this.profiles.create(cx));
        let weak = cx.entity().downgrade();
        let pick = move |c: ProfileColor| -> super::controls::Act {
            let weak = weak.clone();
            Rc::new(move |_, cx| {
                weak.update(cx, |this, cx| {
                    this.profiles.new_color = Some(c);
                    cx.notify();
                })
                .ok();
            })
        };
        let full = profiles::list(cx).len() >= veil_core::profiles::MAX_PROFILES;
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(heading("New profile", p))
            .child(note("A new profile starts empty, with the welcome setup, and opens in a new window.", p))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(260.)).relative().child(self.profiles.name_input.clone()).children(probe("profile-name".into())))
                    .child(button("profile-create", "Create profile", ButtonKind::Primary, !full, p, create).relative().children(probe("profile-create".into()))),
            )
            .child(swatches("profile-new-colour", selected, p, pick))
            .when(full, |d| d.child(note("Unlisted supports at most 16 profiles.", p)))
            .when_some(self.profiles.new_error.clone(), |d, e| d.child(error_text(e, p)))
            .into_any_element()
    }
}
