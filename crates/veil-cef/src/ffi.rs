//! Small FFI helpers over CEF C types that the safe wrapper does not expose
//! correctly.

use cef::{CefString, CefStringList, sys};

/// First entry of a borrowed CEF string list (the wrapper's `clone().into_iter()`
/// yields nothing for lists handed to callbacks).
pub(crate) fn first_string(list: &mut CefStringList) -> Option<String> {
    strings(list, 1).into_iter().next()
}

/// Up to `max` entries of a CEF string list.
pub(crate) fn strings(list: &mut CefStringList, max: usize) -> Vec<String> {
    let raw: *mut sys::_cef_string_list_t = list.into();
    let mut out = Vec::new();
    if raw.is_null() {
        return out;
    }
    // SAFETY: `raw` points to a live CEF string list (borrowed from a callback or owned
    // by `list`); `cef_string_list_value` copies entry `i` into `value`, which we convert
    // and then free with `cef_string_utf16_clear`.
    unsafe {
        let n = sys::cef_string_list_size(raw).min(max);
        for i in 0..n {
            let mut value: sys::cef_string_t = std::mem::zeroed();
            if sys::cef_string_list_value(raw, i, &mut value) == 0 {
                continue;
            }
            out.push(CefString::from(std::ptr::from_ref(&value)).to_string());
            sys::cef_string_utf16_clear(&mut value);
        }
    }
    out
}
