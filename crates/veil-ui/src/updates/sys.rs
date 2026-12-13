//! Win32 helpers for the update card window: make it an owned window of a browser window
//! (always above its owner, minimises/hides with it) and keep it in the owner's bottom-right
//! corner. Platform module: the only `unsafe` of the updates feature.

#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, GetWindowRect, IsIconic, IsWindow, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
    },
};

/// Makes `owner` the owner window of `card` (not a parent: the card keeps its own top level).
#[cfg(windows)]
pub fn set_owner(card: isize, owner: isize) {
    // SAFETY: both handles come from live GPUI windows created on this thread; the calls
    // validate handles themselves and only change the owner relationship.
    unsafe {
        if IsWindow(Some(HWND(card as *mut _))).as_bool() && IsWindow(Some(HWND(owner as *mut _))).as_bool() {
            SetWindowLongPtrW(HWND(card as *mut _), GWLP_HWNDPARENT, owner);
        }
    }
}

/// Moves `card` to the bottom-right corner of `owner`, `margin` logical pixels inside it.
/// Returns false when either window no longer exists. Does nothing while `owner` is minimised.
#[cfg(windows)]
pub fn follow(card: isize, owner: isize, margin: f32) -> bool {
    let (card, owner) = (HWND(card as *mut _), HWND(owner as *mut _));
    // SAFETY: handles are validated with IsWindow first; the RECTs are valid out pointers.
    unsafe {
        if !IsWindow(Some(card)).as_bool() || !IsWindow(Some(owner)).as_bool() {
            return false;
        }
        if IsIconic(owner).as_bool() {
            return true;
        }
        let (mut c, mut o) = (RECT::default(), RECT::default());
        if GetWindowRect(card, &mut c).is_err() || GetWindowRect(owner, &mut o).is_err() {
            return true;
        }
        // The card's physical width over its logical width is the monitor scale.
        let scale = (c.right - c.left) as f32 / super::card::CARD_W;
        let m = (margin * scale).round() as i32;
        let (x, y) = (o.right - (c.right - c.left) - m, o.bottom - (c.bottom - c.top) - m);
        if x != c.left || y != c.top {
            let _ = SetWindowPos(card, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    true
}

#[cfg(not(windows))]
pub fn set_owner(_card: isize, _owner: isize) {}

#[cfg(not(windows))]
pub fn follow(_card: isize, _owner: isize, _margin: f32) -> bool {
    true
}
