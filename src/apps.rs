//! The apps installed on this PC, for picking one to add to the dock: every
//! app in the Start menu, Store apps included, the same list as Windows'
//! own "All apps".
//!
//! Desktop apps and games are added through their Start menu shortcut
//! (.lnk, or .url for games from launchers like Steam); the dock keeps a
//! copy, and can tell when they're running. Store apps, which have no
//! shortcut file, are added as `shell:AppsFolder\<app id>`, which Windows
//! knows how to start and draw.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use tiny_skia::Pixmap;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, KF_FLAG_DEFAULT,
    SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

#[derive(Clone)]
pub struct App {
    pub name: String,
    /// What the dock item runs: a .lnk file, or `shell:AppsFolder\<id>`.
    pub path: String,
}

pub enum Found {
    /// The whole list, sorted by name. Sent first, before any icons.
    List(Vec<App>),
    /// The icon of the app at this place in the list.
    Icon(usize, Pixmap),
}

/// Lists apps and then loads their icons (at `icon_px`) on a worker thread.
/// `wake` is called after each message so the window can redraw.
pub fn find(icon_px: u32, wake: impl Fn() + Send + 'static) -> Receiver<Found> {
    let (send, receive) = channel();
    let _ = std::thread::Builder::new().name("driftdock-apps".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let apps = list();
        if send.send(Found::List(apps.clone())).is_err() {
            return;
        }
        wake();
        for (i, app) in apps.iter().enumerate() {
            if let Some(pm) = crate::icons::file_icon(&app.path, icon_px) {
                if send.send(Found::Icon(i, pm)).is_err() {
                    return;
                }
                wake();
            }
        }
    });
    receive
}

fn list() -> Vec<App> {
    let shortcuts = start_menu_shortcuts();
    let mut apps: Vec<App> = match apps_folder() {
        Some(found) => found
            .into_iter()
            .map(|(name, id)| {
                // A desktop app's own shortcut, found by its name.
                let path = shortcuts
                    .get(&name.to_lowercase())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!(r"shell:AppsFolder\{id}"));
                App { name, path }
            })
            .collect(),
        // Without the shell's list, the Start menu's shortcuts still cover
        // the desktop apps.
        None => shortcuts
            .values()
            .map(|p| App {
                name: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                path: p.to_string_lossy().into_owned(),
            })
            .collect(),
    };
    apps.retain(|a| {
        let lower = a.name.to_lowercase();
        !a.name.trim().is_empty() && !lower.starts_with("uninstall") && !lower.contains("uninstaller")
    });
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.path.cmp(&b.path)));
    apps.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    apps
}

/// Everything in the shell's Apps folder: (display name, app id).
fn apps_folder() -> Option<Vec<(String, String)>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None).ok()?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems).ok()?;
        let mut found = Vec::new();
        loop {
            let mut one = [None];
            let mut got = 0;
            if items.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(item) = one[0].take() else { break };
            if let (Some(name), Some(id)) = (text(&item, SIGDN_NORMALDISPLAY), text(&item, SIGDN_PARENTRELATIVEPARSING)) {
                found.push((name, id));
            }
        }
        Some(found)
    }
}

fn text(item: &IShellItem, kind: SIGDN) -> Option<String> {
    unsafe {
        let p = item.GetDisplayName(kind).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Start menu shortcuts by lowercased name; the user's own come first.
fn start_menu_shortcuts() -> HashMap<String, PathBuf> {
    let var = |v: &str| std::env::var_os(v).map(PathBuf::from);
    let mut found = HashMap::new();
    for root in [var("APPDATA"), var("ProgramData")].into_iter().flatten() {
        collect(&root.join(r"Microsoft\Windows\Start Menu"), 8, &mut found);
    }
    found
}

fn collect(dir: &Path, depth: u32, out: &mut HashMap<String, PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => collect(&p, depth - 1, out),
            // .url: games from Steam and other launchers.
            Ok(t) if t.is_file()
                && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url")) =>
            {
                if let Some(stem) = p.file_stem() {
                    out.entry(stem.to_string_lossy().to_lowercase()).or_insert(p);
                }
            }
            _ => {}
        }
    }
}
