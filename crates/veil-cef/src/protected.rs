//! Protected content (DRM) and Chromium's component updater (D-038).
//!
//! Chromium's component updater downloads data and programs from Google on its own: the
//! Widevine CDM, but also optimisation hints, an on-device suggestion model and others
//! (D-038). VEIL runs it only when the profile turned protected content on:
//!
//! * **Off (default)**: `--disable-component-update`. Nothing is fetched, and a Widevine CDM
//!   downloaded earlier is not registered either (measured: Widevine then reports
//!   `NotSupportedError`). Renderers get [`DRM_OFF_SWITCH`]; when a page asks for Widevine
//!   (`navigator.requestMediaKeySystemAccess("com.widevine…")`) the renderer tells the browser
//!   ([`MSG_DRM`]) and the UI may point the user at the setting. The page still gets
//!   Chromium's own answer (not supported).
//! * **On**: the component updater runs (Widevine is fetched about a minute after start and
//!   kept up to date), with the optional features behind other components turned off
//!   ([`OPTIONAL_FEATURES`]). Security data components (certificate revocation, PKI metadata
//!   and the like) still update; see docs/SECURITY.md.
//!
//! The choice is read once at start: changing it needs a restart.

use cef::*;
use veil_engine::url_host;

/// Renderer switch: protected content is off in this browser process.
pub(crate) const DRM_OFF_SWITCH: &str = "veil-drm-off";
/// Renderer → browser: the frame's page asked for Widevine (no arguments).
pub(crate) const MSG_DRM: &str = "veil.drm";

/// Chromium features whose only job here would be fetching optional components or models.
/// Unknown names are ignored by Chromium.
pub(crate) const OPTIONAL_FEATURES: &str = "OptimizationHints,OptimizationHintsFetching,\
OptimizationGuideModelDownloading,OptimizationTargetPrediction,OptimizationGuideOnDeviceModel,\
OmniboxOnDeviceHeadProviderIncognito,OmniboxOnDeviceHeadProviderNonIncognito,OmniboxOnDeviceTailModel,\
SegmentationPlatformFeature";

/// Switches for the browser process (name without dashes, optional value).
pub(crate) fn browser_switches(protected_content: bool) -> Vec<(&'static str, Option<&'static str>)> {
    let mut out = vec![("disable-features", Some(OPTIONAL_FEATURES))];
    if !protected_content {
        out.push(("disable-component-update", None));
    }
    out
}

/// Wraps `navigator.requestMediaKeySystemAccess` in a Proxy that calls `notify` (once per
/// script context) when a Widevine key system is requested, then defers to the original.
const HOOK_JS: &str = r#"(function (notify) {
  'use strict';
  const proto = (typeof Navigator !== 'undefined') ? Navigator.prototype : null;
  if (!proto) return;
  const d = Object.getOwnPropertyDescriptor(proto, 'requestMediaKeySystemAccess');
  if (!d || typeof d.value !== 'function') return;
  let told = false;
  const wrapped = new Proxy(d.value, {
    apply(target, thisArg, args) {
      if (!told && typeof args[0] === 'string' && args[0].startsWith('com.widevine')) {
        told = true;
        try { notify(); } catch (e) {}
      }
      return Reflect.apply(target, thisArg, args);
    }
  });
  Object.defineProperty(proto, 'requestMediaKeySystemAccess', { ...d, value: wrapped });
})"#;

/// Renderer side: whether this renderer was started with [`DRM_OFF_SWITCH`].
fn drm_off() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| command_line_get_global().is_some_and(|cl| cl.has_switch(Some(&CefString::from(DRM_OFF_SWITCH))) == 1))
}

/// Renderer side: installs the hook in an http(s) frame when protected content is off.
pub(crate) fn install_hook(frame: &Frame, context: &mut V8Context) {
    if !drm_off() {
        return;
    }
    let url = crate::filter::userfree(frame.url());
    if !url.starts_with("http") {
        return;
    }
    let mut retval = None;
    let mut exception = None;
    let ok = context.eval(Some(&CefString::from(HOOK_JS)), Some(&CefString::from("")), 0, Some(&mut retval), Some(&mut exception));
    let Some(installer) = retval.filter(|v| ok == 1 && v.is_function() == 1) else {
        tracing::warn!(target: "veil_cef::protected", "protected-content hook did not compile");
        return;
    };
    let mut handler = DrmNotify::new();
    let Some(notify) = v8_value_create_function(Some(&CefString::from("notify")), Some(&mut handler)) else { return };
    let _ = installer.execute_function(None, Some(&[Some(notify)]));
}

wrap_v8_handler! {
    struct DrmNotify {}

    impl V8Handler {
        fn execute(
            &self,
            _name: Option<&CefString>,
            _object: Option<&mut V8Value>,
            _arguments: Option<&[Option<V8Value>]>,
            _retval: Option<&mut Option<V8Value>>,
            _exception: Option<&mut CefString>,
        ) -> ::std::os::raw::c_int {
            let Some(frame) = v8_context_get_current_context().and_then(|c| c.frame()) else { return 1 };
            if let Some(mut msg) = process_message_create(Some(&CefString::from(MSG_DRM))) {
                frame.send_process_message(ProcessId::BROWSER, Some(&mut msg));
            }
            1
        }
    }
}

/// Browser side: the host to report for a [`MSG_DRM`] from `browser`'s page, if any.
pub(crate) fn requesting_host(browser: &Browser) -> Option<String> {
    let top = browser.main_frame().map(|f| crate::filter::userfree(f.url()))?;
    if !top.starts_with("http") {
        return None;
    }
    url_host(&top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_updater_runs_only_with_protected_content() {
        let off = browser_switches(false);
        assert!(off.contains(&("disable-component-update", None)));
        let on = browser_switches(true);
        assert!(!on.iter().any(|(s, _)| *s == "disable-component-update"));
        for s in [off, on] {
            assert!(s.contains(&("disable-features", Some(OPTIONAL_FEATURES))));
        }
        assert!(!OPTIONAL_FEATURES.contains(' ') && !OPTIONAL_FEATURES.contains("Widevine"));
    }
}
