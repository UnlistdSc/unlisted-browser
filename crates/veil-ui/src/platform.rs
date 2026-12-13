//! Thin Win32 helpers. The only `unsafe` in veil-ui lives here.

use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Top-level HWND of a GPUI window.
pub fn hwnd_of(window: &Window) -> isize {
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => panic!("Unlisted requires a Win32 window"),
    }
}

/// Give keyboard focus to the top-level window (must run on the thread that owns it).
#[cfg(windows)]
pub fn focus_window(hwnd: isize) {
    use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::SetFocus};
    // SAFETY: `hwnd` is the GPUI window created on this (main) thread and alive for the
    // lifetime of its BrowserWindow. SetFocus validates the handle itself.
    unsafe {
        let _ = SetFocus(Some(HWND(hwnd as *mut _)));
    }
}

#[cfg(not(windows))]
pub fn focus_window(_hwnd: isize) {}

/// Post a pointer move far outside the client area to our own window, so GPUI re-runs its
/// hit test with nothing hovered (it keeps the last position when the pointer leaves).
#[cfg(windows)]
pub fn post_pointer_outside(hwnd: isize) {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE},
    };
    // Client coordinates (-10000, -10000) packed as two signed 16-bit words.
    let xy = (-10_000i16) as u16 as u32;
    let lparam = ((xy << 16) | xy) as isize;
    // SAFETY: `hwnd` is the GPUI window created on this (main) thread and alive for the
    // lifetime of its BrowserWindow; PostMessageW validates the handle and copies the values.
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_MOUSEMOVE, WPARAM(0), LPARAM(lparam));
    }
}

#[cfg(not(windows))]
pub fn post_pointer_outside(_hwnd: isize) {}

/// Local wall-clock time as `(hour, minute, second)`.
#[cfg(windows)]
pub fn local_time() -> (u32, u32, u32) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime has no preconditions and returns a plain struct by value.
    let t = unsafe { GetLocalTime() };
    (u32::from(t.wHour), u32::from(t.wMinute), u32::from(t.wSecond))
}

#[cfg(not(windows))]
pub fn local_time() -> (u32, u32, u32) {
    (0, 0, 0)
}

/// Local date: (day of the week, 0 = Sunday; day of the month; month 1-12).
#[cfg(windows)]
pub fn local_date() -> (u32, u32, u32) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime has no preconditions and returns a plain struct by value.
    let t = unsafe { GetLocalTime() };
    (u32::from(t.wDayOfWeek), u32::from(t.wDay), u32::from(t.wMonth))
}

#[cfg(not(windows))]
pub fn local_date() -> (u32, u32, u32) {
    (4, 1, 1)
}

/// Windows' regional settings show the time with a 24-hour clock (`sShortTime` has `H`).
/// Read at most once a minute by the new tab page's clock.
#[cfg(windows)]
pub fn clock_24h() -> bool {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 64];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `buf`/`size` describe a valid writable buffer for the call; key and value names
    // are static NUL-terminated wide strings.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Control Panel\International"),
            w!("sShortTime"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return true;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    pattern_is_24h(&String::from_utf16_lossy(&buf[..len]))
}

#[cfg(not(windows))]
pub fn clock_24h() -> bool {
    true
}

/// Windows' display language (the first preferred UI language, e.g. `it-IT`; not the regional
/// format), the default page translation target (D-036).
#[cfg(windows)]
pub fn user_locale() -> Option<String> {
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let mut buf = [0u16; 512];
    let mut count = 0u32;
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` UTF-16 units; `count` and `len` are valid out pointers.
    let r = unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len) };
    if r.is_err() || count == 0 {
        return None;
    }
    // A NUL-separated list: the first entry is the language Windows shows.
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end])).filter(|s| !s.is_empty())
}

#[cfg(not(windows))]
pub fn user_locale() -> Option<String> {
    None
}

/// A Windows time pattern (`HH:mm`, `h:mm tt`) uses a 24-hour clock.
pub fn pattern_is_24h(pattern: &str) -> bool {
    // Quoted literals ('h' as in "o'clock") are not part of the pattern.
    let mut quoted = false;
    for c in pattern.chars() {
        match c {
            '\'' => quoted = !quoted,
            'H' if !quoted => return true,
            'h' if !quoted => return false,
            _ => {}
        }
    }
    true
}

/// Why the system asks for no translucency, if it does (checked on theme change only).
#[cfg(windows)]
pub fn material_blocker() -> Option<&'static str> {
    use windows::Win32::{
        System::{
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW},
    };
    use windows::core::{BOOL, w};

    let mut anim = BOOL(1);
    // SAFETY: `anim` is a valid, writable BOOL that outlives the call, as
    // SPI_GETCLIENTAREAANIMATION requires.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut anim as *mut BOOL as *mut _), Default::default())
    };
    if ok.is_ok() && !anim.as_bool() {
        return Some("client-area animations are off");
    }

    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid out-pointer for the duration of the call.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag & 1 != 0 {
        return Some("battery saver is on");
    }

    let mut value: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value`/`size` are valid for the call; key and value names are static
    // NUL-terminated wide strings.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    if r.is_ok() && value == 0 {
        return Some("transparency effects are off");
    }
    None
}

#[cfg(not(windows))]
pub fn material_blocker() -> Option<&'static str> {
    Some("unsupported platform")
}

/// Configure the DWM system backdrop of a top-level window.
/// `mica`: Mica main-window backdrop with the frame extended over the client area;
/// otherwise the backdrop is reset to none. Failures (older Windows) are ignored: the
/// window then simply stays opaque-looking.
#[cfg(windows)]
pub fn set_dwm_backdrop(hwnd: isize, mica: bool, dark: bool) {
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE},
        UI::Controls::MARGINS,
    };
    let hwnd = HWND(hwnd as *mut _);
    let dark_mode: i32 = i32::from(dark);
    // DWMWA_USE_IMMERSIVE_DARK_MODE = 20, DWMWA_SYSTEMBACKDROP_TYPE = 38;
    // DWMSBT_NONE = 1, DWMSBT_MAINWINDOW (Mica) = 2.
    let backdrop: i32 = if mica { 2 } else { 1 };
    let m = if mica { -1 } else { 0 };
    let margins = MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m };
    // SAFETY: `hwnd` is the live top-level GPUI window owned by this thread; the attribute
    // pointers reference i32 locals that outlive each call with the matching size.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(20),
            &dark_mode as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(38),
            &backdrop as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        // Read back to confirm DWM accepted the backdrop (logged once per change).
        let mut got: i32 = -1;
        let r = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(38),
            &mut got as *mut i32 as *mut _,
            std::mem::size_of::<i32>() as u32,
        );
        tracing::info!(requested = backdrop, applied = got, ok = r.is_ok(), "DWM system backdrop");
    }
}

#[cfg(not(windows))]
pub fn set_dwm_backdrop(_hwnd: isize, _mica: bool, _dark: bool) {}

/// True when Windows "Show animations" is off (reduced motion).
#[cfg(windows)]
pub fn os_reduced_motion() -> bool {
    use windows::core::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut anim = BOOL(1);
    // SAFETY: `anim` is a valid, writable BOOL that outlives the call.
    let ok = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut anim as *mut BOOL as *mut _), Default::default())
    };
    ok.is_ok() && !anim.as_bool()
}

#[cfg(not(windows))]
pub fn os_reduced_motion() -> bool {
    false
}

/// Capture (or release) the mouse for the top-level window so a drag keeps delivering
/// move/up events while the pointer is over a child (engine) window.
#[cfg(windows)]
pub fn capture_mouse(hwnd: isize, on: bool) {
    use windows::Win32::{
        Foundation::HWND,
        UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture},
    };
    // SAFETY: `hwnd` is this thread's live top-level GPUI window; both calls only affect
    // mouse capture of that window.
    unsafe {
        if on {
            let _ = SetCapture(HWND(hwnd as *mut _));
        } else {
            let _ = ReleaseCapture();
        }
    }
}

#[cfg(not(windows))]
pub fn capture_mouse(_hwnd: isize, _on: bool) {}

#[cfg(test)]
mod clock_tests {
    #[test]
    fn time_patterns() {
        assert!(super::pattern_is_24h("HH:mm"));
        assert!(super::pattern_is_24h("H.mm"));
        assert!(!super::pattern_is_24h("h:mm tt"));
        assert!(super::pattern_is_24h("'h'HH:mm"));
    }
}

/// Physical memory in use, in percent (Windows' own "memory load"), if it can be read.
#[cfg(windows)]
pub fn memory_load() -> Option<u32> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `status` is a valid, writable MEMORYSTATUSEX with `dwLength` set, as required.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.dwMemoryLoad)
}

#[cfg(not(windows))]
pub fn memory_load() -> Option<u32> {
    None
}

/// A message to the receiver each time the user toggles Windows "Show animations" (the
/// client-area animation setting) while the browser runs; `None` where there is no such setting.
///
/// Windows broadcasts `WM_SETTINGCHANGE` to top-level windows only, and GPUI's own windows do
/// not report this one, so a hidden top-level window (never shown) of ours receives it on the
/// UI thread's message loop. No polling. Call once, from the UI thread.
#[cfg(windows)]
pub fn watch_animation_setting() -> Option<async_channel::Receiver<()>> {
    use std::sync::OnceLock;
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, WPARAM},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, RegisterClassW, SPI_SETCLIENTAREAANIMATION, WM_SETTINGCHANGE, WNDCLASSW, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
        core::w,
    };

    static TX: OnceLock<async_channel::Sender<()>> = OnceLock::new();

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_SETTINGCHANGE
            && wparam.0 == SPI_SETCLIENTAREAANIMATION.0 as usize
            && let Some(tx) = TX.get()
        {
            let _ = tx.try_send(());
        }
        // SAFETY: the arguments are this window procedure's own, passed on unchanged.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    if TX.get().is_some() {
        return None;
    }
    let (tx, rx) = async_channel::bounded(1);
    let class = w!("UnlistedSettingWatcher");
    let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: class, ..Default::default() };
    // SAFETY: `wc` is fully initialised and its class name is a static string; the window is a
    // zero-size popup that is never shown, created on the calling (UI) thread, which runs the
    // message loop that delivers its messages, and lives until the process ends.
    let made = unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None)
    };
    if made.is_err() {
        return None;
    }
    let _ = TX.set(tx);
    Some(rx)
}

#[cfg(not(windows))]
pub fn watch_animation_setting() -> Option<async_channel::Receiver<()>> {
    None
}
