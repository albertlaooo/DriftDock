//! Notices Show Desktop (Win+D, or the button at the end of the taskbar) and
//! finds where the dock has to go to stay in view while it's on.
//!
//! Show Desktop doesn't hide windows like the dock: Explorer lifts the desktop
//! above them. Windows has no call that says so, so the dock looks at the
//! stacking order itself. An invisible window (the sentinel) waits at the very
//! bottom, where only the desktop is lower; once the desktop is above it, Show
//! Desktop is on. The order is read afresh every time rather than kept track
//! of, so a missed change puts itself right at the next look.

use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GW_HWNDPREV, GWL_EXSTYLE, GetWindow,
    GetWindowLongW, HWND_BOTTOM, HWND_TOPMOST, IsWindowVisible, RegisterClassW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, WNDCLASSW, WS_DISABLED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("DriftDockSentinel");

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The invisible window at the bottom of the stacking order.
pub struct Sentinel {
    hwnd: HWND,
}

impl Sentinel {
    pub fn new(instance: HINSTANCE) -> Option<Sentinel> {
        let hwnd = unsafe {
            RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(wndproc),
                ..Default::default()
            });
            // Never shown: hidden windows have a place in the order too.
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!(""),
                WS_POPUP | WS_DISABLED,
                0,
                0,
                0,
                0,
                None,
                None,
                instance,
                None,
            )
            .ok()?
        };
        let sentinel = Sentinel { hwnd };
        sentinel.sink();
        Some(sentinel)
    }

    /// Back to the bottom, just above the desktop (below it during Show Desktop).
    pub fn sink(&self) {
        place(self.hwnd, HWND_BOTTOM);
    }

    /// The desktop's window while Show Desktop is on. None when it's off, or
    /// when there's no desktop to find (Explorer isn't running, or another
    /// program replaces it); the dock then keeps its usual place.
    pub fn raised_desktop(&self) -> Option<HWND> {
        desktop().filter(|&desktop| is_below(self.hwnd, CLASS, desktop))
    }
}

impl Drop for Sentinel {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The top-level window that holds the desktop icons. Which one that is
/// depends on the version of Windows: since 11 24H2 it's always "Progman",
/// before that they could move to a "WorkerW". Looking for the icons
/// themselves covers both.
fn desktop() -> Option<HWND> {
    let holds_icons = |hwnd: &HWND| unsafe {
        FindWindowExW(*hwnd, None, w!("SHELLDLL_DefView"), None).is_ok_and(|icons| !icons.is_invalid())
    };
    [w!("Progman"), w!("WorkerW")]
        .into_iter()
        .flat_map(|class| below(HWND::default(), class))
        .find(holds_icons)
        .filter(|&desktop| unsafe { IsWindowVisible(desktop) }.as_bool())
}

/// The top-level windows of a class below `from`, from the top down (all of
/// them if `from` is null).
fn below(from: HWND, class: PCWSTR) -> impl Iterator<Item = HWND> {
    let next = move |after: HWND| unsafe {
        FindWindowExW(None, after, class, None).ok().filter(|hwnd| !hwnd.is_invalid())
    };
    // The order can change along the way; never go round for good.
    std::iter::successors(next(from), move |&hwnd| next(hwnd)).take(1000)
}

/// Whether `hwnd`, a window of class `class`, is somewhere below `other`.
pub fn is_below(hwnd: HWND, class: PCWSTR, other: HWND) -> bool {
    below(other, class).any(|found| found == hwnd)
}

/// Lifts the dock above a raised desktop, but no higher than it has to go: to
/// the back of the always-on-top windows, so it doesn't cover the taskbar or
/// menus.
pub fn raise_over(dock: HWND, desktop: HWND) {
    place(dock, HWND_TOPMOST);
    let mut at = desktop;
    for _ in 0..1000 {
        match unsafe { GetWindow(at, GW_HWNDPREV) } {
            Ok(above) if !above.is_invalid() && above != dock => at = above,
            // Nothing else is always on top, so there's nothing to go behind.
            _ => return,
        }
        let on_top = unsafe { GetWindowLongW(at, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        // Windows can refuse a neighbour, such as one that just closed.
        if on_top && place(dock, at) {
            return;
        }
    }
}

/// Moves a window right behind `after` in the stacking order.
fn place(hwnd: HWND, after: HWND) -> bool {
    unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }.is_ok()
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
    use windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE;

    fn window(ex_style: WINDOW_EX_STYLE) -> HWND {
        unsafe { CreateWindowExW(ex_style, w!("Static"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.unwrap()
    }

    #[test]
    fn the_dock_goes_over_the_desktop_but_under_the_taskbar() {
        let class = w!("Static");
        let dock = window(WS_EX_TOOLWINDOW);
        let desktop = window(WS_EX_TOOLWINDOW);
        let taskbar = window(WS_EX_TOOLWINDOW | WS_EX_TOPMOST);
        place(dock, desktop);
        assert!(is_below(dock, class, desktop));

        raise_over(dock, desktop);
        assert!(!is_below(dock, class, desktop));
        assert!(is_below(desktop, class, dock));
        assert!(is_below(dock, class, taskbar));

        for hwnd in [dock, desktop, taskbar] {
            unsafe { DestroyWindow(hwnd) }.unwrap();
        }
    }
}
