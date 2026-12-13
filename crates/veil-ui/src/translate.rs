//! Page translation (D-036), app-level side: where the language packs are, which language
//! pages are translated into, and the pack downloads (one at a time per pack, shared by every
//! window). The per-tab offer and the bubble live in `browser_window/translate.rs`.
//!
//! Packs are downloaded only when the user asks for a translation that needs them (the bubble
//! says what will be downloaded and how large it is): `veil_translate::download` fetches the
//! gzipped files from Mozilla's model storage and checks the model's SHA-256.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{App, Global};
use veil_core::settings::Settings;
use veil_engine::TranslationModel;
use veil_translate::Model;

use crate::app::AppState;

#[derive(Default)]
struct Service {
    /// `None`: this build has no translation engine.
    models_dir: Option<PathBuf>,
    /// Running downloads by pack key (`Pack::key`).
    downloads: HashMap<String, Arc<Progress>>,
    /// The last failed download of each pack (shown in the bubble until retried).
    failed: HashMap<String, String>,
}

impl Global for Service {}

#[derive(Default)]
struct Progress {
    /// Fraction done, f32 bits.
    fraction: AtomicU32,
    cancel: AtomicBool,
    result: Mutex<Option<Result<(), String>>>,
}

/// Called once at startup; `models_dir` is `None` when the engine is not bundled.
pub(crate) fn init(cx: &mut App, models_dir: Option<PathBuf>) {
    cx.set_global(Service { models_dir, ..Default::default() });
}

fn svc(cx: &mut App) -> &mut Service {
    cx.default_global::<Service>()
}

/// Whether pages can be translated on this computer.
pub(crate) fn local_available(cx: &App) -> bool {
    cx.try_global::<Service>().is_some_and(|s| s.models_dir.is_some())
}

pub(crate) fn models_dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Service>().and_then(|s| s.models_dir.clone())
}

/// Windows' display language as a translation code, if VEIL can translate into it.
pub(crate) fn system_language() -> Option<String> {
    let tag = crate::platform::user_locale()?;
    let code = veil_translate::normalize(&tag)?;
    veil_translate::target_languages().contains(&code.as_str()).then_some(code)
}

/// The language pages are translated into.
pub(crate) fn target(settings: &Settings) -> String {
    let t = &settings.translate.target;
    if !t.is_empty() && (t == veil_translate::PIVOT || veil_translate::target_languages().contains(&t.as_str())) {
        return t.clone();
    }
    system_language().unwrap_or_else(|| veil_translate::PIVOT.to_owned())
}

/// What a translation from `from` into `to` needs.
#[derive(Clone)]
pub(crate) struct Pack {
    pub models: Vec<&'static Model>,
}

impl Pack {
    pub(crate) fn new(from: &str, to: &str) -> Option<Self> {
        veil_translate::plan(from, to).map(|models| Self { models })
    }

    pub(crate) fn key(&self) -> String {
        self.models.iter().map(|m| m.key()).collect::<Vec<_>>().join("+")
    }

    /// Models not on disk yet and about how much room they take once installed.
    pub(crate) fn missing(&self, cx: &App) -> (Vec<&'static Model>, u64) {
        let Some(dir) = models_dir(cx) else { return (self.models.clone(), 0) };
        let missing: Vec<&'static Model> = self.models.iter().copied().filter(|m| !veil_translate::installed(&dir, m)).collect();
        let size = missing.iter().map(|m| m.disk_size()).sum();
        (missing, size)
    }

    /// The engine's view of the pack (files as served under `models/<key>/`).
    pub(crate) fn engine_models(&self) -> Vec<TranslationModel> {
        self.models
            .iter()
            .map(|m| TranslationModel { key: m.key(), from: m.from.clone(), to: m.to.clone(), files: veil_translate::files(m) })
            .collect()
    }
}

/// Fraction done of the pack's running download.
pub(crate) fn downloading(cx: &App, key: &str) -> Option<f32> {
    let p = cx.try_global::<Service>()?.downloads.get(key)?;
    Some(f32::from_bits(p.fraction.load(Ordering::Relaxed)))
}

/// Why the pack's last download failed.
pub(crate) fn download_error(cx: &App, key: &str) -> Option<String> {
    cx.try_global::<Service>()?.failed.get(key).cloned()
}

pub(crate) fn cancel_download(cx: &mut App, key: &str) {
    if let Some(p) = svc(cx).downloads.get(key) {
        p.cancel.store(true, Ordering::Relaxed);
    }
}

/// Downloads the pack's missing models on a background thread; every window hears when it
/// ends (`BrowserWindow::translate_pack_ready`).
pub(crate) fn download(cx: &mut App, pack: &Pack) {
    let key = pack.key();
    let Some(dir) = models_dir(cx) else { return };
    if svc(cx).downloads.contains_key(&key) {
        return;
    }
    let (missing, _) = pack.missing(cx);
    let progress = Arc::new(Progress::default());
    svc(cx).failed.remove(&key);
    svc(cx).downloads.insert(key.clone(), progress.clone());
    let p2 = progress.clone();
    let spawned = std::thread::Builder::new().name("veil-translate-download".into()).spawn(move || {
        let n = missing.len().max(1) as f32;
        let mut result = Ok(());
        for (i, m) in missing.iter().enumerate() {
            let files = veil_translate::files(m).len().max(1) as f32;
            let p3 = p2.clone();
            let r = veil_translate::download(
                &dir,
                m,
                move |file, done, total| {
                    let part = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                    let f = (i as f32 + (file as f32 + part.min(1.0)) / files) / n;
                    p3.fraction.store(f.to_bits(), Ordering::Relaxed);
                },
                &p2.cancel,
            );
            if let Err(e) = r {
                tracing::warn!(target: "veil_ui::translate", model = %m.key(), error = %e, "language pack download failed");
                result = Err(e.to_string());
                break;
            }
        }
        *p2.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
    });
    if let Err(e) = spawned {
        svc(cx).downloads.remove(&key);
        svc(cx).failed.insert(key, e.to_string());
        return;
    }
    cx.refresh_windows();
    // Poll at 10 Hz while the download runs.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let finished = cx.update(|cx| {
                let result = progress.result.lock().unwrap_or_else(|e| e.into_inner()).take();
                match result {
                    Some(r) => {
                        svc(cx).downloads.remove(&key);
                        let ok = r.is_ok();
                        if let Err(e) = r
                            && !progress.cancel.load(Ordering::Relaxed)
                        {
                            svc(cx).failed.insert(key.clone(), e);
                        }
                        let windows = cx.global::<AppState>().windows.clone();
                        for w in windows {
                            let k = key.clone();
                            let _ = w.update(cx, |bw, _, cx| bw.translate_pack_ready(&k, ok, cx));
                        }
                        cx.refresh_windows();
                        true
                    }
                    None => {
                        cx.refresh_windows();
                        false
                    }
                }
            });
            if finished.unwrap_or(true) {
                break;
            }
        }
    })
    .detach();
}

/// Installed packs with their size on disk (Settings).
pub(crate) fn installed(cx: &App) -> Vec<(&'static Model, u64)> {
    models_dir(cx).map(|d| veil_translate::installed_models(&d)).unwrap_or_default()
}

pub(crate) fn remove(cx: &mut App, m: &Model) {
    if let Some(d) = models_dir(cx)
        && let Err(e) = veil_translate::remove(&d, m)
    {
        tracing::warn!(target: "veil_ui::translate", model = %m.key(), error = %e, "removing a language pack failed");
    }
    cx.refresh_windows();
}

/// Google Translate's web proxy for `page` (the "Google Translate" engine).
pub(crate) fn google_url(page: &str, to: &str) -> String {
    // Google's codes: zh-TW for traditional Chinese, the rest as the models name them.
    let tl = match to {
        "zh_hant" => "zh-TW",
        "zh" => "zh-CN",
        other => other,
    };
    let mut u = url::Url::parse("https://translate.google.com/translate").expect("static URL");
    u.query_pairs_mut().append_pair("sl", "auto").append_pair("tl", tl).append_pair("u", page);
    u.to_string()
}

/// Human size, e.g. "23.9 MB".
pub(crate) fn size_label(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb >= 10.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_proxy_address() {
        let u = google_url("https://example.com/a?b=1&c=2", "it");
        assert_eq!(u, "https://translate.google.com/translate?sl=auto&tl=it&u=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1%26c%3D2");
        assert!(google_url("https://x.y/", "zh_hant").contains("tl=zh-TW"));
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size_label(23_900_000), "24 MB");
        assert_eq!(size_label(2_200_000), "2.2 MB");
    }

    #[test]
    fn packs_go_through_english() {
        let p = Pack::new("de", "it").expect("de-it via en");
        assert_eq!(p.key(), "de-en+en-it");
        assert_eq!(p.engine_models().len(), 2);
        assert!(Pack::new("en", "it").is_some_and(|p| p.models.len() == 1));
    }
}
