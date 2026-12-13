//! Appearance > Advanced: theme files and the full palette editor. Themes are data only:
//! nothing from a theme file is ever executed.
//!
//! Every edit is live: a change to the active theme is written to its custom theme file and
//! applied to every open window at once. Editing a built-in preset first forks it into a
//! custom theme ("<Preset> custom"), exactly as the old Save button did.

use std::io::Read;
use std::path::PathBuf;

use gpui::{
    AnyElement, App, Context, Div, Entity, IntoElement, ParentElement, PathPromptOptions, SharedString,
    Styled, Subscription, Window, div, prelude::*, px,
};
use veil_core::settings::Settings;
use veil_design::{Color, FontChoice, MAX_THEME_BYTES, Theme};

use super::controls::{Act, ButtonKind, Pal, button, error_text, label_small, note, row};
use super::theme_logic::{ColorField, ImportPlan, contrast_warning, is_preset_name, parse_hex_field, plan_import, set_color, theme_file_stem, unique_name};
use super::view::{SettingsView, new_input};
use crate::app;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::hsla;

pub(super) struct ThemesState {
    customs: Vec<Theme>,
    confirm_delete: Option<String>,
    pending_import: Option<(Theme, ImportPlan)>,
    /// (text, is_error)
    message: Option<(String, bool)>,
    /// The palette editor is expanded.
    palette_open: bool,
    palette_inputs: Vec<(ColorField, Entity<TextInput>)>,
    /// Tokens whose text isn't a valid #RRGGBB right now.
    palette_bad: Vec<ColorField>,
    palette_subs: Vec<Subscription>,
}

impl ThemesState {
    pub fn new(cx: &App) -> Self {
        Self {
            customs: app::list_custom_themes(cx),
            confirm_delete: None,
            pending_import: None,
            message: None,
            palette_open: false,
            palette_inputs: Vec::new(),
            palette_bad: Vec::new(),
            palette_subs: Vec::new(),
        }
    }

    pub fn editor_open(&self) -> bool {
        self.palette_open
    }

    pub fn customs(&self) -> &[Theme] {
        &self.customs
    }
}

/// Re-applies `base` as the active theme with the user's appearance overrides
/// (needed when the active theme's file changes but the setting does not).
fn apply_theme_now(cx: &mut App, base: &Theme) {
    let s = app::settings(cx).clone();
    let mut t = base.clone();
    t.typography.ui_font_size = f32::from(s.appearance.ui_font_size);
    if s.appearance.reduce_motion {
        t.motion.enabled = false;
    }
    crate::theme::set_theme(cx, t);
}

pub(super) fn export_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|h| PathBuf::from(h).join("Documents"))
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Reads and parses a theme file (at most 64 KiB, data only).
fn read_theme_file(path: &std::path::Path) -> Result<Theme, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut text = String::new();
    file.take(MAX_THEME_BYTES as u64 + 1).read_to_string(&mut text).map_err(|_| "The file is not valid UTF-8 text.".to_owned())?;
    if text.len() > MAX_THEME_BYTES {
        return Err("The file is larger than 64 KiB, which is more than a theme needs.".into());
    }
    Theme::from_toml(&text).map_err(|e| e.to_string())
}

pub(super) fn hex_of(c: Color) -> String {
    c.to_hex()
}

pub(super) fn font_label(f: &FontChoice) -> String {
    match f {
        FontChoice::System => "System (Segoe UI Variable)".into(),
        FontChoice::Inter => "Inter".into(),
        FontChoice::JetBrainsMono => "JetBrains Mono".into(),
        FontChoice::Geist => "Geist".into(),
        FontChoice::GeistMono => "Geist Mono".into(),
        FontChoice::HankenGrotesk => "Hanken Grotesk".into(),
        FontChoice::PlexMono => "IBM Plex Mono".into(),
        FontChoice::Custom(n) => n.clone(),
    }
}

/// Fonts offered in the picker: the bundled Hanken Grotesk, IBM Plex Mono, Geist, Geist Mono
/// and Inter plus System always; JetBrains Mono only when installed; the theme's current font
/// is always listed.
pub(super) fn font_options(current: &FontChoice, installed: &[String]) -> Vec<FontChoice> {
    let has = |n: &str| installed.iter().any(|f| f == n);
    let mut v = bundled_fonts();
    if has("JetBrains Mono") {
        v.push(FontChoice::JetBrainsMono);
    }
    if !v.contains(current) {
        v.push(current.clone());
    }
    v
}

/// The embedded faces, design-system defaults first, plus the system font.
fn bundled_fonts() -> Vec<FontChoice> {
    vec![
        FontChoice::HankenGrotesk,
        FontChoice::PlexMono,
        FontChoice::Geist,
        FontChoice::GeistMono,
        FontChoice::Inter,
        FontChoice::System,
    ]
}

/// The preset a custom theme was forked from ("Name custom 2" -> "Name"), else the first
/// preset of the same brightness.
pub(super) fn base_preset(t: &Theme) -> Theme {
    let presets = veil_design::presets();
    let lower = t.name.to_lowercase();
    if let Some(p) = presets.iter().find(|p| p.name.eq_ignore_ascii_case(&t.name)) {
        return p.clone();
    }
    if let Some(p) = presets.iter().find(|p| {
        let n = p.name.to_lowercase();
        lower.strip_prefix(&n).is_some_and(|rest| rest.starts_with(" custom"))
    }) {
        return p.clone();
    }
    presets.iter().find(|p| p.appearance == t.appearance).cloned().unwrap_or_else(veil_design::obsidian)
}

impl SettingsView {
    fn say(&mut self, text: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.themes.message = Some((text.into(), is_error));
        cx.notify();
    }

    fn refresh_customs(&mut self, cx: &mut Context<Self>) {
        self.themes.customs = app::list_custom_themes(cx);
    }

    pub(super) fn close_theme_editor(&mut self, cx: &mut Context<Self>) {
        self.themes.palette_open = false;
        self.themes.palette_inputs.clear();
        self.themes.palette_subs.clear();
        self.themes.palette_bad.clear();
        cx.notify();
    }

    /// The active theme as stored: a preset, else the custom theme file of that name.
    pub(super) fn active_theme(&self, cx: &App) -> Theme {
        let active = app::settings(cx).theme.clone();
        veil_design::presets()
            .into_iter()
            .chain(self.themes.customs.iter().cloned())
            .find(|t| t.name.eq_ignore_ascii_case(&active))
            .unwrap_or_else(veil_design::obsidian)
    }

    /// Applies `f` to the active theme and makes the result live in every window. A built-in
    /// preset is forked into a custom theme first; a custom theme is changed in place.
    pub(super) fn edit_theme(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Theme)) {
        self.refresh_customs(cx);
        let mut theme = self.active_theme(cx);
        let forked = is_preset_name(&theme.name);
        if forked {
            theme.name = unique_name(&format!("{} custom", theme.name), &self.themes.customs);
        }
        f(&mut theme);
        let theme = theme.validate();
        if let Err(e) = app::save_custom_theme(cx, &theme) {
            return self.say(e, true, cx);
        }
        self.refresh_customs(cx);
        if forked {
            let name = theme.name.clone();
            app::update_settings(cx, |s| s.theme = name);
        } else {
            apply_theme_now(cx, &theme);
        }
        self.themes.message = None;
        self.sync_theme_inputs(window, cx);
        cx.notify();
    }

    /// Re-reads every theme-driven text field (accent hex, palette hexes) from the active
    /// theme, except the one being typed in.
    pub(super) fn sync_theme_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.active_theme(cx);
        let accent = hex_of(t.palette.accent);
        let input = self.look.accent_input.clone();
        if !input.read(cx).is_focused(window) && !input.read(cx).text().eq_ignore_ascii_case(&accent) {
            input.update(cx, |i, cx| i.set_text(&accent, cx));
        }
        for (field, input) in self.themes.palette_inputs.clone() {
            let want = if field.is_auto(&t) { String::new() } else { hex_of(field.get(&t)) };
            if !input.read(cx).is_focused(window) && !input.read(cx).text().eq_ignore_ascii_case(&want) {
                input.update(cx, |i, cx| i.set_text(&want, cx));
            }
        }
        self.themes.palette_bad.clear();
    }

    // ---- palette editor ------------------------------------------------------

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.active_theme(cx);
        let mut inputs = Vec::new();
        let mut subs = Vec::new();
        for (_, fields) in ColorField::GROUPS {
            for &field in fields {
                let input = new_input(window, cx, if field.is_optional() { "auto" } else { "#RRGGBB" });
                let text = if field.is_auto(&t) { String::new() } else { hex_of(field.get(&t)) };
                input.update(cx, |i, cx| i.set_text(&text, cx));
                subs.push(cx.subscribe_in(&input, window, move |this, _, ev: &TextInputEvent, window, cx| {
                    if let TextInputEvent::Changed(text) = ev {
                        this.palette_text(field, text, window, cx);
                    }
                }));
                inputs.push((field, input));
            }
        }
        self.themes.palette_inputs = inputs;
        self.themes.palette_subs = subs;
        self.themes.palette_bad.clear();
        self.themes.palette_open = true;
        cx.notify();
    }

    /// A palette field changed: valid hex writes the token, empty clears an optional one.
    fn palette_text(&mut self, field: ColorField, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.active_theme(cx);
        let trimmed = text.trim();
        if trimmed.is_empty() && field.is_optional() {
            self.themes.palette_bad.retain(|f| *f != field);
            if !field.is_auto(&cur) {
                self.edit_theme(window, cx, move |t| field.clear(t));
            }
            return;
        }
        match parse_hex_field(trimmed) {
            Ok(c) => {
                self.themes.palette_bad.retain(|f| *f != field);
                if field.is_auto(&cur) || field.get(&cur) != c {
                    self.edit_theme(window, cx, move |t| set_color(t, field, c));
                }
            }
            Err(_) => {
                if !self.themes.palette_bad.contains(&field) {
                    self.themes.palette_bad.push(field);
                }
                cx.notify();
            }
        }
    }

    // ---- section ---------------------------------------------------------------

    pub(super) fn item_advanced(&mut self, _st: &Settings, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let active = self.active_theme(cx);
        let is_custom = !is_preset_name(&active.name);
        let open = self.themes.palette_open;
        let toggle = Self::act(cx, move |this, window, cx| {
            if this.themes.palette_open {
                this.close_theme_editor(cx);
            } else {
                this.open_palette(window, cx);
            }
        });
        let mut col = div().flex().flex_col().child(row(
            p,
            "Palette",
            Some("Every colour of the active theme, applied as you type."),
            button("palette-toggle", if open { "Hide" } else { "Edit" }, ButtonKind::Normal, true, p, toggle),
        ));

        if open {
            let mut list = div().flex().flex_col().gap(px(2.)).pb(px(8.));
            for (title, fields) in ColorField::GROUPS {
                list = list.child(div().pt(px(8.)).pb(px(2.)).child(label_small(title, p)));
                for &field in fields {
                    let Some((_, input)) = self.themes.palette_inputs.iter().find(|(f, _)| *f == field) else { continue };
                    let bad = self.themes.palette_bad.contains(&field);
                    let auto = field.is_auto(&active);
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_h(px(30.))
                            .child(div().w(px(160.)).text_size(px(13.)).text_color(p.text).child(field.label()))
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .flex_none()
                                    .rounded(px(veil_design::radius::CONTROL))
                                    .border_1()
                                    .border_color(if bad { p.danger } else { p.border })
                                    .bg(hsla(field.get(&active)))
                                    .opacity(if auto { 0.55 } else { 1.0 }),
                            )
                            .child(div().w(px(104.)).child(input.clone()))
                            .when(bad, |d| d.child(error_text("Use #RRGGBB.", p))),
                    );
                }
            }
            col = col.child(list);
            if let Some(w) = contrast_warning(&active) {
                col = col.child(div().pb(px(8.)).child(error_text(w, p)));
            }
        }

        let export = Self::act(cx, |this, _, cx| this.export_theme(cx));
        let import = Self::act(cx, |this, _, cx| this.import_theme(cx));
        col = col.child(row(
            p,
            "Theme file",
            Some("Share a theme as a small data file."),
            div()
                .flex()
                .gap(px(8.))
                .child(button("theme-import", "Import\u{2026}", ButtonKind::Normal, true, p, import))
                .child(button("theme-export", "Export\u{2026}", ButtonKind::Normal, true, p, export)),
        ).border_t_1().border_color(p.border));

        let dup = {
            let t = active.clone();
            Self::act(cx, move |this, _, cx| this.duplicate_theme(&t, cx))
        };
        let base = base_preset(&active);
        let reset_label = format!("Reset to {}", base.name);
        let reset = {
            let base = base.clone();
            Self::act(cx, move |this, window, cx| {
                let base = base.clone();
                this.edit_theme(window, cx, move |t| {
                    let keep = t.name.clone();
                    *t = base;
                    t.name = keep;
                });
            })
        };
        let del = {
            let name = active.name.clone();
            Self::act(cx, move |this, _, cx| {
                this.themes.confirm_delete = Some(name.clone());
                this.themes.message = None;
                cx.notify();
            })
        };
        let mut buttons = div()
            .flex()
            .gap(px(8.))
            .child(button("theme-dup", "Duplicate", ButtonKind::Normal, true, p, dup));
        if is_custom {
            buttons = buttons
                .child(button("theme-reset", &reset_label, ButtonKind::Normal, true, p, reset))
                .child(button("theme-del", "Delete", ButtonKind::Normal, true, p, del));
        }
        col = col.child(row(p, "This theme", Some(&active.name), buttons).border_t_1().border_color(p.border));

        if let Some(name) = self.themes.confirm_delete.clone() {
            let run = Self::act(cx, {
                let name = name.clone();
                move |this, _, cx| this.delete_theme(&name, cx)
            });
            let cancel = Self::act(cx, |this, _, cx| {
                this.themes.confirm_delete = None;
                cx.notify();
            });
            col = col.child(Self::bar(p, format!("Delete the theme \"{name}\"? This can't be undone."), "Delete", run, cancel));
        }
        if let Some((theme, plan)) = self.themes.pending_import.clone() {
            let (message, label, final_name) = match &plan {
                ImportPlan::Overwrite(existing) => (
                    format!("A custom theme named \"{existing}\" already exists. Replace it?"),
                    "Replace".to_owned(),
                    theme.name.clone(),
                ),
                ImportPlan::Rename { suggested, reason } => {
                    (format!("{reason} Import it as \"{suggested}\" instead?"), "Import".to_owned(), suggested.clone())
                }
                ImportPlan::Save => (String::new(), String::new(), theme.name.clone()),
            };
            let run = Self::act(cx, move |this, _, cx| {
                let mut t = theme.clone();
                t.name = final_name.clone();
                this.finish_import(t, cx);
            });
            let cancel = Self::act(cx, |this, _, cx| {
                this.themes.pending_import = None;
                cx.notify();
            });
            col = col.child(Self::bar(p, message, &label, run, cancel));
        }
        if let Some((text, is_err)) = self.themes.message.clone() {
            col = col.child(div().py(px(8.)).child(if is_err { error_text(text, p) } else { note(text, p) }));
        }
        col.into_any_element()
    }

    /// Confirmation line: message left, Cancel and the action right. Flat, no card.
    fn bar(p: &Pal, message: String, label: &str, run: Act, cancel: Act) -> Div {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .py(px(8.))
            .border_t_1()
            .border_color(p.border)
            .child(div().min_w_0().text_size(px(13.)).text_color(p.text).child(SharedString::from(message)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(8.))
                    .child(button("bar-cancel", "Cancel", ButtonKind::Normal, true, p, cancel))
                    .child(button("bar-run", label, ButtonKind::Danger, true, p, run)),
            )
    }

    // ---- actions ---------------------------------------------------------------

    fn duplicate_theme(&mut self, t: &Theme, cx: &mut Context<Self>) {
        self.refresh_customs(cx);
        let name = unique_name(&format!("{} copy", t.name), &self.themes.customs);
        let mut copy = t.clone();
        copy.name = name.clone();
        match app::save_custom_theme(cx, &copy) {
            Ok(()) => {
                self.refresh_customs(cx);
                self.say(format!("Duplicated as \"{name}\"."), false, cx);
            }
            Err(e) => self.say(e, true, cx),
        }
    }

    fn delete_theme(&mut self, name: &str, cx: &mut Context<Self>) {
        self.themes.confirm_delete = None;
        if app::settings(cx).theme.eq_ignore_ascii_case(name) {
            // Leave the theme being deleted first: fall back to the preset it came from.
            let base = self.themes.customs.iter().find(|t| t.name.eq_ignore_ascii_case(name)).map(base_preset).unwrap_or_else(veil_design::obsidian);
            app::update_settings(cx, |s| s.theme = base.name.clone());
        }
        match app::delete_custom_theme(cx, name) {
            Ok(()) => self.say(format!("Deleted \"{name}\"."), false, cx),
            Err(e) => self.say(e, true, cx),
        }
        self.refresh_customs(cx);
        cx.notify();
    }

    fn export_theme(&mut self, cx: &mut Context<Self>) {
        let theme = self.active_theme(cx);
        let text = match theme.to_toml() {
            Ok(t) => t,
            Err(e) => return self.say(e.to_string(), true, cx),
        };
        let suggested = format!("{}.toml", theme_file_stem(&theme.name));
        let rx = cx.prompt_for_new_path(&export_dir(), Some(&suggested));
        cx.spawn(async move |this, cx| {
            let outcome = match rx.await {
                Ok(Ok(Some(mut path))) => {
                    if path.extension().is_none() {
                        path.set_extension("toml");
                    }
                    Some(std::fs::write(&path, text).map(|()| path).map_err(|e| e.to_string()))
                }
                Ok(Err(e)) => Some(Err(e.to_string())),
                _ => None,
            };
            if let Some(outcome) = outcome {
                this.update(cx, |this, cx| match outcome {
                    Ok(path) => {
                        crate::toast::show(cx, "Theme exported", crate::toast::ToastKind::Success, None);
                        this.say(format!("Exported to {}.", path.display()), false, cx)
                    }
                    Err(e) => this.say(format!("Export failed: {e}"), true, cx),
                })
                .ok();
            }
        })
        .detach();
    }

    fn import_theme(&mut self, cx: &mut Context<Self>) {
        self.themes.pending_import = None;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import theme".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let parsed = read_theme_file(&path);
            this.update(cx, |this, cx| match parsed {
                Err(e) => this.say(format!("Could not import: {e}"), true, cx),
                Ok(theme) => this.plan_import_of(theme, cx),
            })
            .ok();
        })
        .detach();
    }

    fn plan_import_of(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.themes.message = None;
        self.refresh_customs(cx);
        match plan_import(&theme, &self.themes.customs) {
            ImportPlan::Save => self.finish_import(theme, cx),
            plan => {
                self.themes.pending_import = Some((theme, plan));
                cx.notify();
            }
        }
    }

    fn finish_import(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.themes.pending_import = None;
        let name = theme.name.clone();
        match app::save_custom_theme(cx, &theme) {
            Ok(()) => {
                if app::settings(cx).theme.eq_ignore_ascii_case(&name) {
                    apply_theme_now(cx, &theme);
                }
                self.refresh_customs(cx);
                crate::toast::show(cx, format!("Theme \"{name}\" imported"), crate::toast::ToastKind::Success, None);
                self.say(format!("Imported \"{name}\"."), false, cx);
            }
            Err(e) => self.say(format!("Could not import: {e}"), true, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_only_when_installed() {
        let bundled = bundled_fonts();
        let none: Vec<String> = vec!["Segoe UI".into()];
        assert_eq!(font_options(&FontChoice::System, &none), bundled);
        let some: Vec<String> = vec!["JetBrains Mono".into()];
        assert_eq!(font_options(&FontChoice::System, &some).len(), bundled.len() + 1);
        // A theme's current font stays visible even when not installed.
        let mut custom = bundled.clone();
        custom.push(FontChoice::Custom("Foo".into()));
        assert_eq!(font_options(&FontChoice::Custom("Foo".into()), &none), custom);
    }

    #[test]
    fn base_of_a_fork() {
        let obs = veil_design::obsidian();
        let mut fork = obs.clone();
        fork.name = "Obsidian custom 2".into();
        assert_eq!(base_preset(&fork).name, obs.name);
        assert_eq!(base_preset(&obs).name, obs.name);
        fork.name = "Mine".into();
        assert_eq!(base_preset(&fork).appearance, obs.appearance);
    }
}
