//! Applies [`PrivacyConfig`] as Chromium preferences on a `RequestContext`.
//! CEF UI thread only. Every pref is checked with `has_preference` /
//! `can_set_preference` and the outcome is logged (target `veil_cef::privacy`), so
//! a pref that this CEF build does not honour is visible, never silently assumed.
//!
//! Pref scopes (Chromium): cookie controls, WebRTC policy, HTTPS-only mode and
//! `extensions.block_external_extensions` are *profile* prefs, reachable through a
//! request context. `dns_over_https.*` are *local-state* (browser-wide) prefs in
//! Chromium; a request context normally cannot reach them, in which case the log
//! says `NOT APPLIED` and DoH stays at the system resolver.

use std::sync::Arc;

use cef::*;
use crate::engine::Shared;
use veil_engine::{DnsOverHttps, PrivacyConfig, WebRtcIpPolicy};

enum Pref {
    Bool(bool),
    Int(i32),
    Str(String),
}

fn set_pref(ctx: &RequestContext, label: &str, name: &str, value: Pref) -> bool {
    let cname = CefString::from(name);
    if ctx.has_preference(Some(&cname)) != 1 {
        tracing::warn!(target: "veil_cef::privacy", context = label, pref = name, "privacy pref NOT applied: unknown to this context");
        return false;
    }
    if ctx.can_set_preference(Some(&cname)) != 1 {
        tracing::warn!(target: "veil_cef::privacy", context = label, pref = name, "privacy pref NOT applied: not settable (managed or restricted)");
        return false;
    }
    let Some(mut v) = value_create() else { return false };
    let stored = match &value {
        Pref::Bool(b) => v.set_bool(*b as i32),
        Pref::Int(i) => v.set_int(*i),
        Pref::Str(s) => v.set_string(Some(&CefString::from(s.as_str()))),
    };
    if stored != 1 {
        return false;
    }
    // The error out-param must be a non-null cef_string_t: `CefString::default()`
    // is passed to CEF as a NULL pointer and CEF then rejects the call (rc=0, no
    // message). An allocated empty string works.
    let mut err = CefString::from("");
    let rc = ctx.set_preference(Some(&cname), Some(&mut v), Some(&mut err));
    // Read the value back: this is the proof that the pref took effect.
    let after = read_back(ctx, name);
    let expected = match &value {
        Pref::Bool(b) => format!("bool({})", i32::from(*b)),
        Pref::Int(i) => format!("int({i})"),
        Pref::Str(s) => format!("string({s})"),
    };
    if rc == 1 && after == expected {
        tracing::info!(target: "veil_cef::privacy", context = label, pref = name, value = %after, "privacy pref applied");
        true
    } else {
        tracing::warn!(target: "veil_cef::privacy", context = label, pref = name, rc, error = %err, read_back = %after, expected = %expected, "privacy pref NOT applied: set_preference failed or value did not stick");
        false
    }
}

fn describe(v: &Value) -> String {
    match v.get_type() {
        t if t == ValueType::BOOL => format!("bool({})", v.bool()),
        t if t == ValueType::INT => format!("int({})", v.int()),
        t if t == ValueType::STRING => format!("string({})", CefString::from(&v.string())),
        t => format!("{t:?}"),
    }
}

/// Current value of a pref, for verification and logs.
fn read_back(ctx: &RequestContext, name: &str) -> String {
    ctx.preference(Some(&CefString::from(name))).map(|v| describe(&v)).unwrap_or_else(|| "none".into())
}

fn webrtc_policy(p: WebRtcIpPolicy) -> &'static str {
    match p {
        WebRtcIpPolicy::Default => "default",
        WebRtcIpPolicy::DefaultPublicInterfaceOnly => "default_public_interface_only",
        WebRtcIpPolicy::DisableNonProxiedUdp => "disable_non_proxied_udp",
    }
}

wrap_request_context_handler! {
    // Applies the current privacy prefs once the context is fully initialized.
    pub(crate) struct ContextInit {
        shared: Arc<Shared>,
        label: String,
    }

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, request_context: Option<&mut RequestContext>) {
            if let Some(ctx) = request_context {
                let cfg = self.shared.privacy.lock().clone();
                apply(ctx, &cfg, &format!("{} (on_request_context_initialized)", self.label));
                crate::shields::new_context(ctx);
            }
        }
    }
}

/// Applies the whole configuration to one context.
pub(crate) fn apply(ctx: &RequestContext, cfg: &PrivacyConfig, label: &str) {
    set_pref(ctx, label, "https_only_mode_enabled", Pref::Bool(cfg.https_only));
    // 0 = allow all, 1 = block third-party cookies.
    set_pref(ctx, label, "profile.cookie_controls_mode", Pref::Int(i32::from(cfg.block_third_party_cookies)));
    set_pref(ctx, label, "webrtc.ip_handling_policy", Pref::Str(webrtc_policy(cfg.webrtc_ip_policy).into()));
    // S-1: refuse extensions side-loaded through the registry / external JSON
    // (does not affect the built-in PDF viewer, which is a component extension).
    set_pref(ctx, label, "extensions.block_external_extensions", Pref::Bool(true));

    let (mode, template) = match &cfg.dns_over_https {
        DnsOverHttps::Off => ("off", None),
        DnsOverHttps::Automatic { template } => ("automatic", Some(template.clone())),
        DnsOverHttps::Secure { template } => ("secure", Some(template.clone())),
    };
    let name = "dns_over_https.mode";
    let reachable = ctx.has_preference(Some(&CefString::from(name))) == 1;
    if !reachable && template.is_some() {
        tracing::warn!(target: "veil_cef::privacy", context = label, pref = name, "privacy pref NOT applied: DNS-over-HTTPS is a local-state pref, unreachable through a request context");
    } else if reachable {
        if let Some(t) = template {
            set_pref(ctx, label, "dns_over_https.templates", Pref::Str(t));
        }
        set_pref(ctx, label, name, Pref::Str(mode.into()));
    }
}

