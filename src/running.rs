//! Which programs have windows open, and bringing them forward.

use std::collections::HashSet;
use std::ffi::c_void;

use driftdock::config::expand_env;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE,
    SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows::core::{HSTRING, Interface, PWSTR};

/// The program an item really runs: the item itself for .exe files, or a
/// shortcut's target. Lowercased so it can be compared with running programs.
pub fn resolve_target(path: &str) -> Option<String> {
    let path = expand_env(path);
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".exe") {
        return Some(lower);
    }
    let target = read_shortcut(&path)?.program?.to_ascii_lowercase();
    target.ends_with(".exe").then_some(target)
}

/// What a shortcut points at and where its icon comes from.
struct Shortcut {
    /// The program it runs, if that's a file that exists.
    program: Option<String>,
    /// The file its icon is taken from: its own icon setting, or else what
    /// it points at.
    icon_file: String,
}

fn read_shortcut(path: &str) -> Option<Shortcut> {
    if !path.to_ascii_lowercase().ends_with(".lnk") {
        return None;
    }
    let text = |buf: &[u16]| {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        expand_env(&String::from_utf16_lossy(&buf[..len]))
    };
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let target = match link.GetPath(&mut buf, std::ptr::null_mut(), 0) {
            Ok(()) => text(&buf),
            Err(_) => String::new(),
        };
        let mut icon = [0u16; 1024];
        let mut index = 0;
        let icon = match link.GetIconLocation(&mut icon, &mut index) {
            Ok(()) => text(&icon),
            Err(_) => String::new(),
        };
        let icon_file = if icon.is_empty() { target.clone() } else { icon };
        // Shortcuts made by Windows Installer ("advertised" shortcuts) point
        // at an icon in the installer's cache, not the program; ask the
        // installer where the program really is.
        let program = msi_target(path).or_else(|| {
            (!target.is_empty() && std::path::Path::new(&target).is_file()).then_some(target)
        });
        Some(Shortcut { program, icon_file })
    }
}

/// The installed program behind a Windows Installer shortcut.
fn msi_target(path: &str) -> Option<String> {
    use windows::Win32::System::ApplicationInstallationAndServicing::{
        INSTALLSTATE_LOCAL, MsiGetComponentPathW, MsiGetShortcutTargetW,
    };
    use windows::core::PCWSTR;
    // Product and component codes are GUIDs: 38 characters and a nul.
    let mut product = [0u16; 39];
    let mut component = [0u16; 39];
    unsafe {
        let found = MsiGetShortcutTargetW(
            &HSTRING::from(path),
            PWSTR(product.as_mut_ptr()),
            PWSTR::null(),
            PWSTR(component.as_mut_ptr()),
        );
        if found != 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let state = MsiGetComponentPathW(
            PCWSTR(product.as_ptr()),
            PCWSTR(component.as_ptr()),
            PWSTR(buf.as_mut_ptr()),
            Some(&mut len),
        );
        if state != INSTALLSTATE_LOCAL {
            return None;
        }
        let program = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        std::path::Path::new(&program).is_file().then_some(program)
    }
}

impl Shortcut {
    fn icon_exists(&self) -> bool {
        !self.icon_file.is_empty() && std::path::Path::new(&self.icon_file).exists()
    }

    /// Nothing it points at is there any more: no program, no icon.
    fn dead(&self) -> bool {
        self.program.is_none() && !self.icon_exists()
    }
}

/// For a shortcut whose icon file is missing (so the shell would show a
/// blank page), the program to take the icon from instead.
pub fn icon_fallback(path: &str) -> Option<String> {
    let shortcut = read_shortcut(&expand_env(path))?;
    if shortcut.icon_exists() {
        return None;
    }
    shortcut.program
}

/// The dock keeps its own copy of each shortcut. When an app is updated its
/// installer rewrites the Start menu shortcut but not the dock's copy, which
/// can be left pointing at files the update removed (no icon, nothing to
/// run). This replaces such a dead copy with the working shortcut of the
/// same name from the Start menu or the desktop. True if it was replaced.
pub fn repair_shortcut(path: &str) -> bool {
    let path = std::path::PathBuf::from(expand_env(path));
    let dir = driftdock::config::shortcuts_dir();
    let ours = path.to_string_lossy().to_lowercase().starts_with(&dir.to_string_lossy().to_lowercase());
    if !ours || !read_shortcut(&path.to_string_lossy()).is_some_and(|s| s.dead()) {
        return false;
    }
    // "TeamViewer (2).lnk" was copied from "TeamViewer.lnk".
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match stem.rsplit_once(" (") {
        Some((base, n)) if n.strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok()) => base.to_string(),
        _ => stem,
    };
    let wanted = format!("{name}.lnk").to_lowercase();
    let var = |v: &str| std::env::var_os(v).map(std::path::PathBuf::from);
    let places = [
        var("APPDATA").map(|p| p.join(r"Microsoft\Windows\Start Menu")),
        var("ProgramData").map(|p| p.join(r"Microsoft\Windows\Start Menu")),
        var("USERPROFILE").map(|p| p.join("Desktop")),
        var("PUBLIC").map(|p| p.join("Desktop")),
    ];
    let mut found = Vec::new();
    for place in places.into_iter().flatten() {
        find_named(&place, &wanted, 6, &mut found);
    }
    let working = found
        .into_iter()
        .find(|p| read_shortcut(&p.to_string_lossy()).is_some_and(|s| !s.dead()));
    working.is_some_and(|src| std::fs::copy(src, &path).is_ok())
}

/// Files called `name` (lowercase) in `dir` and its folders.
fn find_named(dir: &std::path::Path, name: &str, depth: u32, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => find_named(&p, name, depth - 1, out),
            Ok(t) if t.is_file() && entry.file_name().to_string_lossy().to_lowercase() == name => out.push(p),
            _ => {}
        }
    }
}

/// Windows that show up as apps: visible, unowned, titled, not tool windows
/// and not hidden ("cloaked") background app frames.
fn app_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
                return true.into();
            }
            if GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
                return true.into();
            }
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return true.into();
            }
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..len]);
            if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
                return true.into();
            }
        }
        list.push(hwnd);
        true.into()
    }
    let mut list: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<HWND> as isize));
    }
    list
}

fn process_path(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase())
    }
}

/// Lowercased paths of every program with an app window open.
pub fn running_programs() -> HashSet<String> {
    app_windows().into_iter().filter_map(process_path).collect()
}

/// An app window belonging to `target` (a lowercased .exe path).
pub fn find_window(target: &str) -> Option<HWND> {
    app_windows()
        .into_iter()
        .find(|&hwnd| process_path(hwnd).as_deref() == Some(target))
}

/// Restores a window if it's minimised and brings it to the front.
pub fn activate(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}
