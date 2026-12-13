//! Narrow Win32 helpers for browser child windows.
//!
//! Safety invariants: every function takes an HWND obtained from
//! `BrowserHost::window_handle()` (or its ancestor) on the CEF UI thread, which
//! owns those windows. Win32 validates handles itself, so a stale handle yields an
//! error return, never undefined behaviour.

use std::ffi::c_void;

use veil_engine::PhysicalRect;
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{
            BI_BITFIELDS, BITMAPV5HEADER, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, HGDIOBJ, RGN_DIFF,
            SetWindowRgn,
        },
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_DIBV5,
        },
        UI::HiDpi::GetDpiForWindow,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GA_ROOT, GetAncestor, GetWindowRect, MB_ICONERROR, MB_OK,
            MessageBoxW, RegisterClassW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, ShowWindow,
            SetParent, WINDOW_EX_STYLE, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_POPUP, WS_VISIBLE,
        },
    },
    core::{HSTRING, w},
};

pub(crate) const WS_VISIBLE_BITS: u32 = WS_VISIBLE.0;

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub(crate) fn set_bounds(h: isize, r: PhysicalRect) {
    // SAFETY: see module docs; called on the owning (CEF UI) thread.
    let res = unsafe {
        SetWindowPos(hwnd(h), None, r.x, r.y, r.width.max(0), r.height.max(0), SWP_NOZORDER | SWP_NOACTIVATE)
    };
    if let Err(e) = res {
        tracing::debug!(%e, "SetWindowPos failed");
    }
}

pub(crate) fn set_visible(h: isize, visible: bool) {
    // SAFETY: see module docs.
    unsafe {
        let _ = ShowWindow(hwnd(h), if visible { SW_SHOWNA } else { SW_HIDE });
    }
}

/// Enables or disables mouse/keyboard input for the browser window and its descendants.
/// A disabled child is skipped by the system's mouse hit testing, so clicks fall through to
/// the parent (the VEIL UI window).
pub(crate) fn set_input_enabled(h: isize, enabled: bool) {
    // SAFETY: see module docs; EnableWindow only flips the window's input state.
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd(h), enabled);
    }
}

/// Clips the browser window to its full area minus `rects` (view-relative physical
/// px), so native UI drawn behind it shows through (popups, menus). An empty list
/// removes the clip.
pub(crate) fn set_occlusion(h: isize, rects: &[PhysicalRect]) {
    let hw = hwnd(h);
    if rects.is_empty() {
        // SAFETY: see module docs. A null region removes the clip; nothing to free.
        unsafe {
            SetWindowRgn(hw, None, true);
        }
        return;
    }
    // SAFETY: see module docs. Regions are created and combined locally; `tmp`
    // is always deleted. `result` is owned by the system after a successful
    // SetWindowRgn and must not be deleted then; on any failure it is deleted here.
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hw, &mut rc).is_err() {
            return;
        }
        let result = CreateRectRgn(0, 0, rc.right - rc.left, rc.bottom - rc.top);
        // Holes are rounded (12 DIP, at least every surface radius): the UI is composited
        // above this window, so outside a surface's rounded corners the page must stay
        // visible instead of leaving the window background (black) showing through.
        let d = (24 * GetDpiForWindow(hw).max(96) / 96) as i32;
        let mut ok = !result.is_invalid();
        if ok {
            for r in rects.iter().filter(|r| !r.is_empty()) {
                let tmp = CreateRoundRectRgn(r.x, r.y, r.x + r.width + 1, r.y + r.height + 1, d, d);
                if tmp.is_invalid() {
                    ok = false;
                    break;
                }
                let combined = CombineRgn(Some(result), Some(result), Some(tmp), RGN_DIFF).0 != 0;
                let _ = DeleteObject(HGDIOBJ(tmp.0));
                if !combined {
                    ok = false;
                    break;
                }
            }
        }
        if ok && SetWindowRgn(hw, Some(result), true) != 0 {
            return; // the system owns `result` now
        }
        if !result.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(result.0));
        }
        tracing::debug!("SetWindowRgn failed");
    }
}

/// Device scale factor of a window (1.0 = 96 dpi).
pub(crate) fn scale_factor(h: isize) -> f64 {
    // SAFETY: see module docs. Returns 0 for an invalid window.
    let dpi = unsafe { GetDpiForWindow(hwnd(h)) };
    if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 }
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // WM_CLOSE (0x0010) is swallowed: the graveyard must outlive CEF's close request.
    if m == 0x0010 {
        return LRESULT(0);
    }
    // SAFETY: forwards the message to the system default procedure.
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Plain child window that hosts a docked DevTools browser. Chromium positions the
/// *root* of the window it is created in; giving it this container as direct
/// parent keeps it from touching the VEIL top-level window.
pub(crate) fn create_container(parent: isize, r: PhysicalRect) -> Option<isize> {
    // SAFETY: see module docs. The class uses the system default window procedure
    // and this module's instance; registering twice just fails harmlessly.
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let class = w!("VeilDevToolsHost");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            r.x,
            r.y,
            r.width.max(0),
            r.height.max(0),
            Some(hwnd(parent)),
            None,
            Some(hinst.into()),
            None,
        )
        .ok()
        .map(|h| h.0 as isize)
    }
}

/// Detaches `h` from the VEIL window tree: hides `container` and re-parents `h` under an
/// invisible top-level window of ours. CEF closes a child DevTools browser by posting
/// WM_CLOSE to the *root* of its window; with this root that message lands on our own
/// dummy window instead of quitting the browser window.
pub(crate) fn detach_to_graveyard(h: isize, container: Option<isize>) {
    static GRAVEYARD: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    use std::sync::atomic::Ordering::Relaxed;
    // SAFETY: see module docs; the graveyard is an invisible window of this module's class,
    // created once and living until process exit.
    unsafe {
        if let Some(c) = container {
            let _ = ShowWindow(hwnd(c), SW_HIDE);
        }
        let mut g = GRAVEYARD.load(Relaxed);
        if g == 0 {
            let Ok(hinst) = GetModuleHandleW(None) else { return };
            let class = w!("VeilDevToolsHost");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let Ok(w) = CreateWindowExW(
                WINDOW_EX_STYLE(0), class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None,
            ) else {
                return;
            };
            g = w.0 as isize;
            GRAVEYARD.store(g, Relaxed);
        }
        if let Err(e) = SetParent(hwnd(h), Some(hwnd(g))) {
            tracing::debug!(%e, "re-parenting DevTools window failed");
        }
    }
}

static HIDDEN_HOST: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

unsafe extern "system" fn hidden_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // WM_DESTROY (0x0002): CEF closed the engine view through this root (WM_CLOSE, handled by
    // the default procedure); the next engine gets a new window.
    if m == 0x0002 {
        let _ = HIDDEN_HOST.compare_exchange(h.0 as isize, 0, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
    }
    // SAFETY: forwards the message to the system default procedure.
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// An invisible top-level window of ours (never shown) that hosts the hidden page
/// translation engine view (D-036). Closing the view (WM_CLOSE to this root) destroys it.
pub(crate) fn hidden_host() -> Option<isize> {
    use std::sync::atomic::Ordering::Relaxed;
    let h = HIDDEN_HOST.load(Relaxed);
    if h != 0 {
        return Some(h);
    }
    // SAFETY: see module docs; registers this module's class (twice is harmless) and creates
    // a plain WS_POPUP window that is never shown.
    unsafe {
        let hinst = GetModuleHandleW(None).ok()?;
        let class = w!("VeilTranslateHost");
        let wc = WNDCLASSW { lpfnWndProc: Some(hidden_proc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let w = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WS_POPUP, 0, 0, 16, 16, None, None, Some(hinst.into()), None)
            .ok()?;
        HIDDEN_HOST.store(w.0 as isize, Relaxed);
        Some(w.0 as isize)
    }
}

/// Screen rectangle of a window as (left, top, right, bottom).
pub(crate) fn window_rect(h: isize) -> Option<(i32, i32, i32, i32)> {
    let mut rc = RECT::default();
    // SAFETY: see module docs; `rc` is a valid out pointer for the call.
    unsafe { GetWindowRect(hwnd(h), &mut rc).ok()? };
    Some((rc.left, rc.top, rc.right, rc.bottom))
}

/// Moves a window back to `rect` if it is somewhere else (safety net for the
/// top-level window).
pub(crate) fn restore_window_rect(h: isize, rect: (i32, i32, i32, i32)) -> bool {
    if window_rect(h) == Some(rect) {
        return false;
    }
    // SAFETY: see module docs.
    let res = unsafe {
        SetWindowPos(hwnd(h), None, rect.0, rect.1, rect.2 - rect.0, rect.3 - rect.1, SWP_NOZORDER | SWP_NOACTIVATE)
    };
    if let Err(e) = res {
        tracing::debug!(%e, "restoring window rect failed");
    }
    true
}

/// Puts a straight-alpha BGRA bitmap (top-down rows) on the clipboard as CF_DIBV5.
pub(crate) fn copy_image_to_clipboard(owner: isize, width: i32, height: i32, bgra: &[u8]) -> bool {
    let (Ok(w), Ok(h)) = (usize::try_from(width), usize::try_from(height)) else { return false };
    if w == 0 || h == 0 || bgra.len() != w * h * 4 {
        return false;
    }
    let header_size = std::mem::size_of::<BITMAPV5HEADER>();
    // SAFETY: see module docs. The global block is sized for header + pixels and
    // written only within bounds while locked. After a successful SetClipboardData
    // the clipboard owns the block; on every failure path it is freed here.
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, header_size + bgra.len()) else { return false };
        let p = GlobalLock(hmem).cast::<u8>();
        if p.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        let header = BITMAPV5HEADER {
            bV5Size: header_size as u32,
            bV5Width: width,
            bV5Height: height, // positive = bottom-up
            bV5Planes: 1,
            bV5BitCount: 32,
            bV5Compression: BI_BITFIELDS,
            bV5SizeImage: bgra.len() as u32,
            bV5RedMask: 0x00FF_0000,
            bV5GreenMask: 0x0000_FF00,
            bV5BlueMask: 0x0000_00FF,
            bV5AlphaMask: 0xFF00_0000,
            bV5CSType: 0x7352_4742, // LCS_sRGB
            bV5Intent: 4,           // LCS_GM_IMAGES
            ..Default::default()
        };
        std::ptr::copy_nonoverlapping(std::ptr::from_ref(&header).cast::<u8>(), p, header_size);
        let pixels = p.add(header_size);
        for row in 0..h {
            let src = &bgra[(h - 1 - row) * w * 4..][..w * 4];
            std::ptr::copy_nonoverlapping(src.as_ptr(), pixels.add(row * w * 4), w * 4);
        }
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(Some(hwnd(owner))).is_err() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(u32::from(CF_DIBV5.0), Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(hmem));
        }
        ok
    }
}

pub(crate) fn root_window(h: isize) -> isize {
    // SAFETY: see module docs. GetAncestor on an invalid handle returns null.
    unsafe { GetAncestor(hwnd(h), GA_ROOT).0 as isize }
}

/// Destroy the browser's own window. CEF responds by destroying the browser,
/// which leads to `on_before_close`. Must run on the CEF UI thread, outside any
/// CEF callback (callers post a task).
pub(crate) fn destroy(h: isize) {
    // SAFETY: see module docs.
    if let Err(e) = unsafe { DestroyWindow(hwnd(h)) } {
        tracing::warn!(%e, "DestroyWindow on browser window failed");
    }
}

pub(crate) fn fatal_message(text: &str) {
    tracing::error!("{text}");
    // SAFETY: plain modal message box with owned, NUL-terminated strings.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Unlisted"), MB_OK | MB_ICONERROR);
    }
}

/// Waits until process `pid` has exited, at most `timeout_ms`. Used by a VEIL restart
/// (`--veil-wait-pid`, D-038): the old instance must be gone before this one's engine starts,
/// or CEF's process singleton would hand our command line to it. A process that is already
/// gone (or not ours to open) returns at once.
pub(crate) fn wait_for_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: OpenProcess with SYNCHRONIZE only; the handle is closed below on every path.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else { return };
    // SAFETY: `handle` is a valid process handle owned by this function.
    unsafe {
        let _ = WaitForSingleObject(handle, timeout_ms);
        let _ = CloseHandle(handle);
    }
}
