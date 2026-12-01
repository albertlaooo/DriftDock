//! How the settings window tells a running dock to pick up new settings.

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};
use windows::core::{PCWSTR, w};

/// Window class of the dock window.
pub const DOCK_CLASS: PCWSTR = w!("DriftDockWindow");
/// Posted to the dock window: reload config.toml.
pub const WM_RELOAD: u32 = WM_APP + 1;

/// Asks the running dock to reload its config. Returns false if no dock is running.
pub fn notify_dock_reload() -> bool {
    unsafe {
        match FindWindowW(DOCK_CLASS, PCWSTR::null()) {
            Ok(hwnd) if !hwnd.is_invalid() => {
                PostMessageW(hwnd, WM_RELOAD, WPARAM(0), LPARAM(0)).is_ok()
            }
            _ => false,
        }
    }
}
