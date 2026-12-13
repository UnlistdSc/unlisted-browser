//! Site icons kept on this computer, so tabs that have not loaded yet (restored or sleeping
//! tabs) and the new tab page's tiles show the site's icon instead of a letter.
//!
//! One small file per site in `favicons/` of the profile folder: the icon the page itself
//! declared, as the engine downloaded it for the tab (≤ 64 px, raw RGBA after an 8-byte size
//! header). No extra network request is ever made for it. Private windows never write here.
//! Clearing the browsing history deletes the folder.
//!
//! UI thread only (a thread-local memo in front of the files).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, RenderImage};

use crate::app::AppState;

const DIR: &str = "favicons";
/// Sites remembered in memory at most (the files stay).
const MEMO_MAX: usize = 512;

thread_local! {
    /// Host -> icon (`None`: no file for it).
    static MEMO: RefCell<HashMap<String, Option<Arc<RenderImage>>>> = RefCell::new(HashMap::new());
}

fn dir(cx: &App) -> Option<PathBuf> {
    cx.try_global::<AppState>().and_then(|s| s.settings_path.parent().map(|d| d.join(DIR)))
}

/// The key of a web address: its host without `www.`, only for http(s).
pub(crate) fn key(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = host.split(':').next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    // A file name of letters, digits, dots and hyphens; never empty, never starting with a dot.
    let ok = !host.is_empty()
        && host.len() <= 200
        && !host.starts_with('.')
        && !host.contains("..")
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    ok.then_some(host)
}

/// A GPUI image from straight RGBA (GPUI paints BGRA).
pub(crate) fn render_image(w: u32, h: u32, rgba: &[u8]) -> Option<Arc<RenderImage>> {
    if w == 0 || h == 0 || w > 256 || h > 256 || rgba.len() != (w * h * 4) as usize {
        return None;
    }
    let mut bgra = rgba.to_vec();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buf = image::RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buf)])))
}

fn encode(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + rgba.len());
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.extend_from_slice(rgba);
    out
}

fn decode(bytes: &[u8]) -> Option<(u32, u32, &[u8])> {
    let w = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
    let h = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    let px = bytes.get(8..)?;
    (w > 0 && h > 0 && w <= 256 && h <= 256 && px.len() == (w * h * 4) as usize).then_some((w, h, px))
}

fn memo_put(host: String, icon: Option<Arc<RenderImage>>) {
    MEMO.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() >= MEMO_MAX && !m.contains_key(&host) {
            m.clear();
        }
        m.insert(host, icon);
    });
}

/// Keeps the icon a page of `url` showed (normal windows only; the caller checks).
pub(crate) fn store(cx: &App, url: &str, w: u32, h: u32, rgba: &[u8]) {
    let (Some(host), Some(dir)) = (key(url), dir(cx)) else { return };
    let Some(img) = render_image(w, h, rgba) else { return };
    memo_put(host.clone(), Some(img));
    let bytes = encode(w, h, rgba);
    let _ = std::thread::Builder::new().name("veil-favicon-save".into()).spawn(move || {
        if std::fs::create_dir_all(&dir).is_ok() {
            let path = dir.join(format!("{host}.icon"));
            if let Err(e) = std::fs::write(&path, bytes) {
                tracing::debug!("favicon not saved: {e}");
            }
        }
    });
}

/// The kept icon of `url`'s site, if any (the file is read once, then remembered).
pub(crate) fn get(cx: &App, url: &str) -> Option<Arc<RenderImage>> {
    let host = key(url)?;
    if let Some(hit) = MEMO.with(|m| m.borrow().get(&host).cloned()) {
        return hit;
    }
    let icon = dir(cx)
        .and_then(|d| std::fs::read(d.join(format!("{host}.icon"))).ok())
        .and_then(|b| decode(&b).and_then(|(w, h, px)| render_image(w, h, px)));
    memo_put(host, icon.clone());
    icon
}

/// Deletes every kept icon (Clear browsing data, history).
pub(crate) fn clear(cx: &App) {
    MEMO.with(|m| m.borrow_mut().clear());
    if let Some(d) = dir(cx)
        && d.exists()
        && let Err(e) = std::fs::remove_dir_all(&d)
    {
        tracing::warn!("could not delete the site icons: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_files() {
        assert_eq!(key("https://www.GitHub.com/x?y").as_deref(), Some("github.com"));
        assert_eq!(key("http://a.b.example.org:8080/").as_deref(), Some("a.b.example.org"));
        assert_eq!(key("https://user@host.com/").as_deref(), Some("host.com"));
        assert_eq!(key("unlisted://settings"), None);
        assert_eq!(key("https://../etc"), None);
        assert_eq!(key("https://.hidden/"), None);
        assert!(key("https://bad host/").is_none());
        assert!(key("https://a\\b/").is_none());
        let px = vec![7u8; 2 * 3 * 4];
        let enc = encode(2, 3, &px);
        assert_eq!(decode(&enc), Some((2, 3, &px[..])));
        assert_eq!(decode(&enc[..10]), None);
    }
}
