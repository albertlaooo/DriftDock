//! Connected monitors, for choosing which one the dock sits on.

use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

#[derive(Debug, Clone, Copy)]
pub struct Monitor {
    pub handle: HMONITOR,
    /// Desktop area without the taskbar.
    pub work: RECT,
    pub bounds: RECT,
    pub primary: bool,
}

impl Monitor {
    pub fn label(&self, number: usize) -> String {
        let w = self.bounds.right - self.bounds.left;
        let h = self.bounds.bottom - self.bounds.top;
        let primary = if self.primary { ", main" } else { "" };
        format!("Monitor {number} ({w}×{h}{primary})")
    }
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        list.push(Monitor {
            handle: monitor,
            work: info.rcWork,
            bounds: info.rcMonitor,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    true.into()
}

pub fn list() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut list as *mut Vec<Monitor> as isize),
        );
    }
    list
}

/// The monitor for a setting: 0 = primary, n = the nth monitor. A monitor
/// that's been unplugged falls back to the primary.
pub fn pick(setting: u32) -> Option<Monitor> {
    let list = list();
    let chosen = (setting as usize)
        .checked_sub(1)
        .and_then(|i| list.get(i).copied());
    chosen
        .or_else(|| list.iter().find(|m| m.primary).copied())
        .or_else(|| list.first().copied())
}
