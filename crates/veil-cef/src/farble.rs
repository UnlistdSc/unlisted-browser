//! Fingerprinting protection (Shields, D-033), renderer-process side.
//!
//! When a frame's script context is created, before any page script runs, a small script
//! wraps the APIs fingerprinting scripts read:
//! * canvas (`toDataURL`, `toBlob`, `getImageData`, `OffscreenCanvas.convertToBlob`) and
//!   WebGL `readPixels`: a few pixels change by one bit;
//! * audio (`AudioBuffer.getChannelData`/`copyFromChannel`,
//!   `AnalyserNode.getFloatFrequencyData`): samples are scaled by a tiny factor;
//! * `navigator.hardwareConcurrency`: a value between 2 and the real count.
//!
//! The variation comes from a per-session seed and the site's host: stable on one site for
//! the session (sites keep working, repeated reads agree), different across sites and
//! sessions (no stable cross-site identifier). Strict also reports a generic graphics card
//! and 4 processors. Not covered: workers (their contexts are not script contexts of a frame),
//! fonts, screen size, user agent.
//!
//! The configuration comes from the browser process: the `veil-fp` switch at launch, then
//! `veil.fp` process messages when it changes. It holds only the seed and per-host levels.

use std::sync::RwLock;

use cef::*;
use veil_engine::url_host;

use crate::shields::{FP_MESSAGE, FP_SWITCH};
use crate::translate;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FpConfig {
    seed: u64,
    default: u8,
    sites: Vec<(String, u8)>,
}

impl FpConfig {
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.splitn(3, '|');
        let seed = u64::from_str_radix(parts.next()?, 16).ok()?;
        let default = parts.next()?.parse::<u8>().ok().filter(|l| *l <= 2)?;
        let sites = parts
            .next()
            .unwrap_or("")
            .split(',')
            .filter_map(|item| {
                let (h, l) = item.split_once('=')?;
                Some((h.to_string(), l.parse::<u8>().ok().filter(|l| *l <= 2)?))
            })
            .collect();
        Some(Self { seed, default, sites })
    }

    fn level(&self, host: &str) -> u8 {
        self.sites
            .iter()
            .filter(|(h, _)| host == h || host.strip_suffix(h.as_str()).is_some_and(|r| r.ends_with('.')))
            .max_by_key(|(h, _)| h.len())
            .map_or(self.default, |(_, l)| *l)
    }
}

static CONFIG: RwLock<Option<FpConfig>> = RwLock::new(None);

fn config() -> Option<FpConfig> {
    if let Some(c) = CONFIG.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(c);
    }
    let cl = command_line_get_global()?;
    let raw = crate::filter::userfree(cl.switch_value(Some(&CefString::from(FP_SWITCH))));
    let parsed = FpConfig::parse(&raw)?;
    *CONFIG.write().unwrap_or_else(|e| e.into_inner()) = Some(parsed.clone());
    Some(parsed)
}

/// 32-bit seed for one host (FNV-1a over the session seed and the host).
fn site_seed(seed: u64, host: &str) -> u32 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in seed.to_le_bytes().iter().chain(host.as_bytes()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (h ^ (h >> 32)) as u32
}

const SCRIPT: &str = include_str!("farble.js");

fn script(seed: u32, strict: bool) -> String {
    format!("(function(SEED,STRICT){{{SCRIPT}}})({seed},{strict});")
}

wrap_render_process_handler! {
    pub(crate) struct VeilRenderer {}

    impl RenderProcessHandler {
        fn on_context_created(
            &self,
            browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            context: Option<&mut V8Context>,
        ) {
            let (Some(frame), Some(context)) = (frame, context) else { return };
            if frame.is_main() == 1 && crate::filter::userfree(frame.url()).starts_with(ENGINE_PREFIX) {
                add_engine_reply(context);
                return;
            }
            // Protected content off (D-038): notice pages that ask for Widevine.
            crate::protected::install_hook(frame, context);
            // Sound, typed text: keeps the tab awake (D-039).
            crate::activity::install_hook(frame, context);
            let Some(cfg) = config() else { return };
            // The top-level page's site decides; a frame whose top level is in another
            // process (or a blank frame) falls back to its own address.
            let top = browser.and_then(|b| b.main_frame()).map(|f| crate::filter::userfree(f.url()));
            let own = crate::filter::userfree(frame.url());
            let host = top.as_deref().and_then(url_host).or_else(|| url_host(&own));
            let Some(host) = host else { return };
            let page = top.as_deref().filter(|u| u.starts_with("http")).unwrap_or(&own);
            if !page.starts_with("http") {
                return;
            }
            let level = cfg.level(&host);
            if level == 0 {
                return;
            }
            let code = script(site_seed(cfg.seed, &host), level == 2);
            let mut retval = None;
            let mut exception = None;
            let ok = context.eval(
                Some(&CefString::from(code.as_str())),
                Some(&CefString::from("")),
                0,
                Some(&mut retval),
                Some(&mut exception),
            );
            if ok != 1 {
                tracing::warn!(target: "veil_cef::shields", "fingerprinting protection script failed");
            }
        }

        fn on_process_message_received(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _source_process: ProcessId,
            message: Option<&mut ProcessMessage>,
        ) -> ::std::os::raw::c_int {
            let Some(message) = message else { return 0 };
            let name = crate::filter::userfree(message.name());
            if name == translate::MSG_PAGE {
                if let Some(frame) = frame {
                    run_page_script(frame, message);
                }
                return 1;
            }
            if name != FP_MESSAGE {
                return 0;
            }
            let raw = message.argument_list().map(|a| crate::filter::userfree(a.string(0))).unwrap_or_default();
            if let Some(cfg) = FpConfig::parse(&raw) {
                *CONFIG.write().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
            }
            1
        }
    }
}

// ---- page translation (D-036), renderer side ---------------------------------------------

const ENGINE_PREFIX: &str = "veil-translate://engine/";

/// `veil.tr.page [op, job, payload]`: runs `translate_page.js` in the frame and answers with
/// `veil.tr.page.reply [op, job, result]`.
fn run_page_script(frame: &mut Frame, message: &ProcessMessage) {
    let Some(args) = message.argument_list() else { return };
    let op = crate::filter::userfree(args.string(0));
    let job = crate::filter::userfree(args.string(1));
    let payload = crate::filter::userfree(args.string(2));
    if !matches!(op.as_str(), "detect" | "collect" | "apply" | "restore") || job.parse::<u64>().is_err() {
        return;
    }
    // `payload` is JSON built by the browser process (serde_json): a valid JS expression.
    let code = format!("{}\n('{op}', {payload})", translate::PAGE_JS);
    let result = match frame.v8_context() {
        Some(ctx) if ctx.enter() == 1 => {
            let mut retval = None;
            let mut exception = None;
            let ok = ctx.eval(Some(&CefString::from(code.as_str())), Some(&CefString::from("")), 0, Some(&mut retval), Some(&mut exception));
            let out = match retval {
                Some(v) if ok == 1 && v.is_string() == 1 => crate::filter::userfree(v.string_value()),
                _ => {
                    let why = exception.map(|e| crate::filter::userfree(e.message())).unwrap_or_else(|| "script failed".into());
                    serde_json::json!({ "error": why }).to_string()
                }
            };
            ctx.exit();
            out
        }
        _ => serde_json::json!({ "error": "the page has no script context" }).to_string(),
    };
    let Some(mut reply) = process_message_create(Some(&CefString::from(translate::MSG_PAGE_REPLY))) else { return };
    if let Some(a) = reply.argument_list() {
        a.set_string(0, Some(&CefString::from(op.as_str())));
        a.set_string(1, Some(&CefString::from(job.as_str())));
        a.set_string(2, Some(&CefString::from(result.as_str())));
    }
    frame.send_process_message(ProcessId::BROWSER, Some(&mut reply));
}

/// Adds `window.veilEngineReply(json)` to the translation engine page only.
fn add_engine_reply(context: &mut V8Context) {
    let Some(global) = context.global() else { return };
    let name = CefString::from("veilEngineReply");
    let mut handler = EngineReply::new();
    let Some(mut func) = v8_value_create_function(Some(&name), Some(&mut handler)) else { return };
    global.set_value_bykey(Some(&name), Some(&mut func), V8Propertyattribute::default());
}

wrap_v8_handler! {
    struct EngineReply {}

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let text = arguments
                .and_then(|a| a.first().cloned().flatten())
                .filter(|v| v.is_string() == 1)
                .map(|v| crate::filter::userfree(v.string_value()));
            let Some(text) = text else { return 1 };
            let Some(frame) = v8_context_get_current_context().and_then(|c| c.frame()) else { return 1 };
            if !crate::filter::userfree(frame.url()).starts_with(ENGINE_PREFIX) {
                return 1;
            }
            if let Some(mut msg) = process_message_create(Some(&CefString::from(translate::MSG_ENGINE))) {
                if let Some(a) = msg.argument_list() {
                    a.set_string(0, Some(&CefString::from(text.as_str())));
                }
                frame.send_process_message(ProcessId::BROWSER, Some(&mut msg));
            }
            1
        }
    }
}

pub(crate) fn new_handler() -> RenderProcessHandler {
    VeilRenderer::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_parsing_and_lookup() {
        let c = FpConfig::parse("00000000000000ab|1|a.example=0,b.a.example=2").unwrap();
        assert_eq!(c.seed, 0xab);
        assert_eq!((c.level("x.example"), c.level("a.example"), c.level("www.a.example"), c.level("c.b.a.example")), (1, 0, 0, 2));
        assert_eq!(FpConfig::parse("ff|2|").unwrap().sites, vec![]);
        assert!(FpConfig::parse("zz|1|").is_none());
        assert!(FpConfig::parse("ff|7|").is_none());
        assert!(FpConfig::parse("").is_none());
    }

    #[test]
    fn seeds_differ_by_site_and_session() {
        assert_eq!(site_seed(1, "a.example"), site_seed(1, "a.example"));
        assert_ne!(site_seed(1, "a.example"), site_seed(1, "b.example"));
        assert_ne!(site_seed(1, "a.example"), site_seed(2, "a.example"));
        assert!(script(5, true).starts_with("(function(SEED,STRICT){"));
    }
}
