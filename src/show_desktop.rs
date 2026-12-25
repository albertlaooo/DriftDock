//! Keeps the dock in view during Show Desktop (Win+D, or the button at the
//! end of the taskbar) and Peek.
//!
//! Show Desktop doesn't hide windows like the dock: Explorer lifts the desktop
//! above them. A program in the background isn't allowed to lift its own
//! windows after it (Windows ignores that, and still reports success), and a
//! dock started at sign-in is in the background until it's first clicked. So
//! the dock belongs to the desktop's window instead: Windows itself always
//! keeps a window above its owner, wherever that goes.

use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXCLUDED_FROM_PEEK, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GET_WINDOW_CMD, GW_HWNDNEXT, GW_HWNDPREV, GW_OWNER, GWL_EXSTYLE, GWLP_HWNDPARENT,
    GetClassNameW, GetWindow, GetWindowLongW, GetWindowThreadProcessId, HWND_TOP, IsWindowVisible,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WS_EX_TOPMOST,
};
use windows::core::{PCWSTR, w};

/// The top-level window that holds the desktop icons, or None when there's
/// no desktop (Explorer isn't running, or another program replaces it).
///
/// Which one that is depends on the version of Windows: since 11 24H2 it's
/// always "Progman", before that they could move to a "WorkerW". Looking for
/// the icons themselves covers both.
pub fn desktop() -> Option<HWND> {
    let holds_icons = |hwnd: &HWND| unsafe {
        FindWindowExW(*hwnd, None, w!("SHELLDLL_DefView"), None).is_ok_and(|icons| !icons.is_invalid())
    };
    let windows = |class: PCWSTR| {
        let next = move |after: HWND| unsafe {
            FindWindowExW(None, after, class, None).ok().filter(|hwnd| !hwnd.is_invalid())
        };
        // The order can change along the way; never go round for good.
        std::iter::successors(next(HWND::default()), move |&hwnd| next(hwnd)).take(1000)
    };
    [w!("Progman"), w!("WorkerW")]
        .into_iter()
        .flat_map(windows)
        .find(holds_icons)
        .filter(|&desktop| unsafe { IsWindowVisible(desktop) }.as_bool())
}

/// Makes a window belong to the desktop's, or to none.
pub fn attach(hwnd: HWND, desktop: Option<HWND>) {
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.ok().filter(|owner| !owner.is_invalid());
    if owner != desktop {
        unsafe {
            // For a top-level window this sets the owner, not the parent.
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, desktop.unwrap_or_default().0 as isize);
        }
    }
}

/// Whether Show Desktop is on: the desktop is above windows that are
/// normally above it.
pub fn is_on(desktop: HWND) -> bool {
    walk(desktop, GW_HWNDNEXT).any(is_app)
}

/// Whether the dock is above the desktop with no other window in between.
pub fn sits_on(dock: HWND, desktop: HWND) -> bool {
    walk(dock, GW_HWNDNEXT).find(|&hwnd| hwnd == desktop || is_app(hwnd)) == Some(desktop)
}

pub fn is_below(hwnd: HWND, other: HWND) -> bool {
    walk(other, GW_HWNDNEXT).any(|found| found == hwnd)
}

/// Puts the dock right above the desktop, below every other window.
pub fn settle(dock: HWND, desktop: HWND) {
    let above = walk(desktop, GW_HWNDPREV).find(|&hwnd| !is_ours(hwnd));
    // Behind a window that's always on top, the dock would become so too.
    let on_top = |hwnd: &HWND| unsafe { GetWindowLongW(*hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    let after = above.filter(|hwnd| !on_top(hwnd)).unwrap_or(HWND_TOP);
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let _ = SetWindowPos(dock, after, 0, 0, 0, 0, flags);
    }
}

/// The top-level windows after `from` in the stacking order, one way or the other.
fn walk(from: HWND, way: GET_WINDOW_CMD) -> impl Iterator<Item = HWND> {
    let next = move |hwnd: HWND| unsafe { GetWindow(hwnd, way) }.ok().filter(|hwnd| !hwnd.is_invalid());
    std::iter::successors(next(from), move |&hwnd| next(hwnd)).take(10_000)
}

fn is_ours(hwnd: HWND) -> bool {
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        process == GetCurrentProcessId()
    }
}

/// A window the user could see, other than the dock's own and the desktop's.
fn is_app(hwnd: HWND) -> bool {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_ours(hwnd) {
        return false;
    }
    let mut cloaked = 0u32;
    let mut class = [0u16; 16];
    let class = unsafe {
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut core::ffi::c_void,
            size_of::<u32>() as u32,
        );
        let len = GetClassNameW(hwnd, &mut class) as usize;
        String::from_utf16_lossy(&class[..len])
    };
    cloaked == 0 && !matches!(class.as_str(), "Progman" | "WorkerW")
}

/// Keeps a window in view during Peek (resting the mouse on the Show Desktop
/// button), which otherwise fades every window out.
pub fn exclude_from_peek(hwnd: HWND) {
    let on: BOOL = true.into();
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_EXCLUDED_FROM_PEEK,
            &on as *const _ as *const core::ffi::c_void,
            size_of::<BOOL>() as u32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE};

    /// Empty but shown: hidden windows don't have to follow their owner.
    fn window() -> HWND {
        unsafe {
            let style = WS_POPUP | WS_VISIBLE;
            CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), w!(""), style, 0, 0, 0, 0, None, None, None, None)
        }
        .unwrap()
    }

    #[test]
    fn the_dock_follows_the_desktop() {
        // Each new window opens above the last.
        let (desktop, dock, app) = (window(), window(), window());
        attach(dock, Some(desktop));
        assert!(is_below(dock, app));
        assert!(is_below(desktop, dock));

        // Show Desktop: the desktop goes above the app, and so does the dock.
        unsafe { SetWindowPos(desktop, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }.unwrap();
        assert!(is_below(app, desktop));
        assert!(!is_below(dock, desktop));

        attach(dock, None);
        for hwnd in [desktop, app, dock] {
            unsafe { DestroyWindow(hwnd) }.unwrap();
        }
    }
}
