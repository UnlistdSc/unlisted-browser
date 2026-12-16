//! Settings → Account (D-042): the optional unlisted account. Signed out it explains that
//! nothing is sent anywhere unless you sign in, and offers the sign-in form (address, password,
//! then the second-factor code when the account has one); signed in it shows the address, the
//! last sync, what syncs (`account.sync_*`), "Sync now" and "Sign out" (optionally deleting the
//! copy kept in the account). Every control calls `crate::account`; the page only reads
//! `account::status`, which repaints every window when it changes.

use std::rc::Rc;
use std::time::SystemTime;

use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, IntoElement, ParentElement, SharedString, Styled, Subscription, Window, div, prelude::*, px};

use super::controls::{ButtonKind, Pal, button, checkbox, error_text, note, row, toggle};
use super::view::{SettingsView, new_input, set};
use crate::account::{self, AccountStatus, SignedInInfo, SyncProblem};
use crate::text_input::{TextInput, TextInputEvent};

/// Where a free address is made (opened in a new tab, only when the link is clicked).
pub(super) const REGISTER_URL: &str = "https://unlistd.xyz/register/";

/// Which step the page is on, so an `Error` lands back where it came from: a wrong code shows
/// the code step again, a failed re-sign-in shows the password form with "Cancel".
#[derive(Clone, Default, PartialEq, Eq)]
enum Step {
    #[default]
    SignIn,
    Code,
    /// Signing in again as this address (session ended, or the account copy cannot be read).
    Relogin(String),
}

pub(super) struct AccountPage {
    step: Step,
    /// After `CannotDecrypt`: "Sign in again" was pressed, the password form shows.
    relogin_open: bool,
    login: Entity<TextInput>,
    password: Entity<TextInput>,
    code: Entity<TextInput>,
    /// "Sign out" was pressed: the confirmation (with "also delete the account copy") shows.
    confirm_sign_out: bool,
    delete_server_copy: bool,
    /// "Replace the account copy" was pressed (after `CannotDecrypt`): the confirmation shows.
    confirm_replace: bool,
}

impl AccountPage {
    pub fn new(window: &mut Window, cx: &mut Context<SettingsView>) -> (Self, Vec<Subscription>) {
        let login = new_input(window, cx, "name@unlistd.xyz");
        let password = new_input(window, cx, "Password");
        password.update(cx, |i, cx| i.set_masked(true, cx));
        let code = new_input(window, cx, "6-digit code or a recovery code");
        let subs = vec![
            cx.subscribe_in(&login, window, |this, _, ev: &TextInputEvent, window, cx| {
                if let TextInputEvent::Submitted(_) = ev {
                    let h = this.account.password.focus_handle(cx);
                    window.focus(&h);
                }
            }),
            cx.subscribe_in(&password, window, |this, _, ev: &TextInputEvent, _, cx| {
                if let TextInputEvent::Submitted(_) = ev {
                    this.account.sign_in(cx);
                }
            }),
            cx.subscribe_in(&code, window, |this, _, ev: &TextInputEvent, _, cx| {
                if let TextInputEvent::Submitted(_) = ev {
                    this.account.submit_code(cx);
                }
            }),
            account::observe(cx, |_| {}),
        ];
        (Self { step: Step::SignIn, relogin_open: false, login, password, code, confirm_sign_out: false, delete_server_copy: false, confirm_replace: false }, subs)
    }

    fn sign_in(&mut self, cx: &mut Context<SettingsView>) {
        let login = self.login.read(cx).text().trim().to_owned();
        let password = self.password.read(cx).text().to_owned();
        // The password does not stay in the field once it has been handed over.
        self.password.update(cx, |i, cx| i.set_text("", cx));
        match &self.step {
            Step::Relogin(addr) => account::sign_in(cx, addr.clone(), password),
            _ => account::sign_in(cx, login, password),
        }
        cx.notify();
    }

    fn submit_code(&mut self, cx: &mut Context<SettingsView>) {
        let code = self.code.read(cx).text().trim().to_owned();
        if code.is_empty() {
            return;
        }
        self.code.update(cx, |i, cx| i.set_text("", cx));
        account::submit_second_factor(cx, code);
        cx.notify();
    }
}

/// A wrapping paragraph: full width, so its height is measured at the width it wraps to.
fn para(text: &'static str, p: &Pal) -> gpui::Div {
    note(text, p).w_full().line_height(px(20.))
}

/// "12:04", "yesterday 18:30" or "3 Dec" for the last sync, in local time.
fn when(t: SystemTime) -> String {
    let secs = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// Opens `url` in a new tab of the active browser window (the settings page is a tab of one).
pub(super) fn open_in_tab(cx: &mut gpui::App, url: &'static str) {
    cx.defer(move |cx| {
        let windows = cx.global::<crate::app::AppState>().windows.clone();
        let active = cx.active_window();
        let target = windows.iter().find(|w| active.is_some_and(|a| a == (**w).into())).or(windows.last()).copied();
        if let Some(w) = target {
            let _ = w.update(cx, |bw, window, cx| bw.open_url_tab(url, window, cx));
        }
    });
}

impl SettingsView {
    /// The whole Account page.
    pub(super) fn item_account(&mut self, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let status = account::status(cx);
        // Follow the status into the page's step (Busy and Error stay on the step they came from).
        match &status {
            AccountStatus::NeedsSecondFactor => self.account.step = Step::Code,
            AccountStatus::SignedOut => {
                self.account.step = Step::SignIn;
                self.account.relogin_open = false;
            }
            AccountStatus::SignedIn(info) => match &info.problem {
                Some(SyncProblem::SessionExpired) => self.account.step = Step::Relogin(info.address.clone()),
                Some(SyncProblem::CannotDecrypt) if self.account.relogin_open => self.account.step = Step::Relogin(info.address.clone()),
                _ => {
                    self.account.step = Step::SignIn;
                    self.account.relogin_open = false;
                }
            },
            AccountStatus::Busy | AccountStatus::Error(_) => {}
        }
        let busy = status == AccountStatus::Busy;
        let error = match &status {
            AccountStatus::Error(e) => Some(e.clone()),
            _ => None,
        };
        let mut col = div().flex().flex_col().gap(px(14.)).w_full().max_w(px(600.)).pb(px(20.));
        match (&status, self.account.step.clone()) {
            (AccountStatus::SignedIn(info), _) => col = col.child(self.account_signed_in(info, p, cx)),
            (_, Step::Code) => col = col.child(self.account_second_factor(busy, error, p, cx)),
            (_, Step::Relogin(addr)) => {
                // Busy, or a failed re-sign-in: the form stays, with a way back to the session.
                col = col
                    .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(SharedString::from(addr.clone())))
                    .child(self.account_form(Some(&addr), busy, error, p, cx));
            }
            (_, Step::SignIn) => col = col.child(self.account_intro(p)).child(self.account_form(None, busy, error, p, cx)),
        }
        col.into_any_element()
    }

    /// What the account is, and that nothing leaves this computer while signed out.
    fn account_intro(&self, p: &Pal) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .w_full()
            .child(div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("Sync with your unlisted address."))
            .child(para(
                "Nothing is sent anywhere unless you sign in. Signed in, your settings, bookmarks and history are encrypted on this computer with a key made from your password before they leave it, so the server only keeps what it cannot read.",
                p,
            ))
            .into_any_element()
    }

    /// The sign-in form. `relogin`: the address of an ended session (fixed, the password asked again).
    fn account_form(&mut self, relogin: Option<&str>, busy: bool, error: Option<String>, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        if let Some(addr) = relogin {
            let cur = self.account.login.read(cx).text().to_owned();
            if cur != addr {
                self.account.login.update(cx, |i, cx| i.set_text(addr, cx));
            }
        }
        let field = |label: &'static str, input: Entity<TextInput>| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(px(12.)).line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(p.text2).child(label))
                .child(div().w(px(320.)).child(input))
        };
        let go = Self::act(cx, |this, _, cx| this.account.sign_in(cx));
        // Back to the signed-in session: `cancel_sign_in` after a failed attempt, or just closing
        // the form opened with "Sign in again".
        let cancel = Self::act(cx, |this, _, cx| {
            this.account.relogin_open = false;
            if matches!(account::status(cx), AccountStatus::Error(_)) {
                account::cancel_sign_in(cx);
            }
            cx.notify();
        });
        let register: super::controls::Act = Rc::new(|_, cx| open_in_tab(cx, REGISTER_URL));
        // "Cancel" only where it does something: closing the form opened with "Sign in again", or
        // leaving a failed re-sign-in (back to the session).
        let can_cancel = relogin.is_some() && (self.account.relogin_open || error.is_some());
        let mut form = div().flex().flex_col().gap(px(12.)).pt(px(4.));
        if relogin.is_none() {
            form = form.child(field("Address", self.account.login.clone()));
        }
        form = form.child(field("Password", self.account.password.clone())).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pt(px(4.))
                .child(button("account-sign-in", if busy { "Signing in\u{2026}" } else { "Sign in" }, ButtonKind::Primary, !busy, p, go))
                .when(relogin.is_none(), |d| {
                    d.child(button("account-register", "Get a free address", ButtonKind::Normal, true, p, register))
                })
                .when(can_cancel, |d| d.child(button("account-relogin-cancel", "Cancel", ButtonKind::Normal, !busy, p, cancel))),
        );
        if let Some(e) = error {
            form = form.child(error_text(e, p).w_full());
        }
        form.into_any_element()
    }

    /// The account has two-factor authentication: the code step.
    fn account_second_factor(&mut self, busy: bool, error: Option<String>, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let verify = Self::act(cx, |this, _, cx| this.account.submit_code(cx));
        let cancel = Self::act(cx, |_, _, cx| account::cancel_sign_in(cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w_full()
            .child(div().text_size(px(15.)).line_height(px(22.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child("One more step."))
            .child(para("Enter the code from your authenticator app, or one of your recovery codes.", p))
            .child(div().w(px(320.)).child(self.account.code.clone()))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(button("account-verify", if busy { "Checking\u{2026}" } else { "Verify" }, ButtonKind::Primary, !busy, p, verify))
                    .child(button("account-cancel", "Cancel", ButtonKind::Normal, !busy, p, cancel)),
            )
            .when_some(error, |d, e| d.child(error_text(e, p).w_full()))
            .into_any_element()
    }

    fn account_signed_in(&mut self, info: &SignedInInfo, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let st = crate::app::settings(cx).account;
        // Quiet: the sync line in the interface face; the other looks keep the site's mono counter.
        let mono = if p.ren.is_some_and(|r| r.nero) { veil_design::nero::typography::UI_FONT } else { veil_design::nero::typography::MONO_FONT };
        let last = if info.syncing {
            "syncing\u{2026}".to_owned()
        } else {
            info.last_sync.map_or_else(|| "not synced yet".to_owned(), |t| format!("last sync {}", when(t)))
        };
        // Who and when: the address large, the sync line in mono like the site's counters.
        let head = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().text_size(px(20.)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(SharedString::from(info.address.clone())))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(mono)
                    .text_size(px(12.))
                    .text_color(p.text3)
                    .child(div().size(px(6.)).rounded_full().bg(if info.problem.is_some() { p.danger } else { gpui::hsla(145.0 / 360.0, 0.55, 0.55, 1.0) }))
                    .child(SharedString::from(last)),
            );
        let mut col = div().flex().flex_col().gap(px(14.)).w_full().child(head);
        // A problem with the last sync, and what can be done about it.
        match &info.problem {
            Some(SyncProblem::Offline) => col = col.child(note("Offline. Unlisted tries again by itself.", p)),
            Some(SyncProblem::Server(e)) => col = col.child(error_text(e.clone(), p)),
            Some(SyncProblem::SessionExpired) => {
                col = col.child(error_text("The session ended. Enter your password to sign in again.", p).w_full());
                col = col.child(self.account_form(Some(&info.address.clone()), false, None, p, cx));
            }
            Some(SyncProblem::CannotDecrypt) => {
                col = col.child(
                    error_text(
                        "The copy in your account was encrypted with another password, so this computer cannot read it. Sign in again with your current password, or replace the account copy with what is on this computer.",
                        p,
                    )
                    .w_full(),
                );
                if self.account.relogin_open {
                    col = col.child(self.account_form(Some(&info.address.clone()), false, None, p, cx));
                } else if self.account.confirm_replace {
                    let yes = Self::act(cx, |this, _, cx| {
                        this.account.confirm_replace = false;
                        account::replace_server_copy(cx);
                        cx.notify();
                    });
                    let no = Self::act(cx, |this, _, cx| {
                        this.account.confirm_replace = false;
                        cx.notify();
                    });
                    col = col.child(para("The copy in your account is overwritten with this computer's settings, bookmarks and history. The old copy cannot be brought back.", p)).child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(button("account-replace-yes", "Replace it", ButtonKind::Danger, true, p, yes))
                            .child(button("account-replace-no", "Cancel", ButtonKind::Normal, true, p, no)),
                    );
                } else {
                    let ask = Self::act(cx, |this, _, cx| {
                        this.account.confirm_replace = true;
                        cx.notify();
                    });
                    let again = Self::act(cx, |this, _, cx| {
                        this.account.relogin_open = true;
                        cx.notify();
                    });
                    col = col.child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(button("account-sign-in-again", "Sign in again", ButtonKind::Primary, true, p, again))
                            .child(button("account-replace", "Replace the account copy", ButtonKind::Danger, true, p, ask)),
                    );
                }
            }
            None => {}
        }
        // What syncs.
        let switch = |id: &'static str, on: bool, f: fn(&mut veil_core::settings::Settings, bool)| toggle(id, on, true, p, set(move |s| f(s, !on)));
        let rows = div()
            .flex()
            .flex_col()
            .mt(px(6.))
            .border_t_1()
            .border_color(p.border)
            .child(row(p, "Settings", Some("Look, layout, search, privacy choices."), switch("account-sync-settings", st.sync_settings, |s, v| s.account.sync_settings = v)))
            .child(div().border_t_1().border_color(p.border).child(row(p, "Bookmarks", None, switch("account-sync-bookmarks", st.sync_bookmarks, |s, v| s.account.sync_bookmarks = v))))
            .child(div().border_t_1().border_color(p.border).child(row(
                p,
                "History",
                Some("The last 90 days. Private windows keep none."),
                switch("account-sync-history", st.sync_history, |s, v| s.account.sync_history = v),
            )));
        col = col.child(rows);
        // Sync now, sign out.
        if self.account.confirm_sign_out {
            let delete = self.account.delete_server_copy;
            let flip = Self::act(cx, |this, _, cx| {
                this.account.delete_server_copy = !this.account.delete_server_copy;
                cx.notify();
            });
            let out = Self::act(cx, move |this, _, cx| {
                this.account.confirm_sign_out = false;
                this.account.delete_server_copy = false;
                account::sign_out(cx, delete);
                cx.notify();
            });
            let back = Self::act(cx, |this, _, cx| {
                this.account.confirm_sign_out = false;
                this.account.delete_server_copy = false;
                cx.notify();
            });
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(note("Bookmarks, history and settings stay on this computer.", p))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(checkbox("account-delete-copy", delete, true, p, flip))
                            .child(div().text_size(px(13.)).text_color(p.text).child("Also delete the copy kept in my account")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(button("account-sign-out-yes", "Sign out", if delete { ButtonKind::Danger } else { ButtonKind::Primary }, true, p, out))
                            .child(button("account-sign-out-no", "Cancel", ButtonKind::Normal, true, p, back)),
                    ),
            );
        } else {
            let sync = Self::act(cx, |_, _, cx| account::sync_now(cx));
            let ask = Self::act(cx, |this, _, cx| {
                this.account.confirm_sign_out = true;
                cx.notify();
            });
            col = col.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .pt(px(4.))
                    .child(button("account-sync-now", "Sync now", ButtonKind::Primary, !info.syncing && st.any(), p, sync))
                    .child(button("account-sign-out", "Sign out", ButtonKind::Normal, true, p, ask)),
            );
        }
        col.into_any_element()
    }
}
