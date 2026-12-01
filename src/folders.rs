//! Folders on the dock.
//!
//! A folder made on the dock ("Add Item ▸ Folder…") belongs to the dock: it's
//! a real folder kept in "Folders" next to the config, holding shortcuts to
//! the apps, games and files added to it. A folder can also be linked
//! instead (Downloads, Documents…): the dock just shows what's in it.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::config::{self, expand_env};

/// Where the dock keeps the folders made on it.
pub fn dir() -> PathBuf {
    config::path()
        .parent()
        .map(|p| p.join("Folders"))
        .unwrap_or_else(|| PathBuf::from("Folders"))
}

/// Whether `path` is a folder the dock made (and so may add to and remove
/// from), rather than one linked from elsewhere.
pub fn is_owned(path: &str) -> bool {
    let path = expand_env(path).to_lowercase();
    let mut root = dir().to_string_lossy().to_lowercase();
    if !root.ends_with('\\') {
        root.push('\\');
    }
    path.starts_with(&root)
}

/// Makes a new, empty dock folder for `name` ("Games", or "Games (2)" if
/// that's taken) and returns its path.
pub fn create(name: &str) -> std::io::Result<PathBuf> {
    let root = dir();
    std::fs::create_dir_all(&root)?;
    let base = file_name(name);
    let mut path = root.join(&base);
    let mut n = 2;
    while path.exists() {
        path = root.join(format!("{base} ({n})"));
        n += 1;
    }
    std::fs::create_dir(&path)?;
    Ok(path)
}

/// `name` with the characters Windows doesn't allow in file names removed.
pub fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { ' ' } else { c })
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim().to_string();
    if clean.is_empty() { "Folder".into() } else { clean }
}

/// One thing in a folder.
pub struct Entry {
    pub name: String,
    pub path: String,
    pub modified: u64,
}

/// A folder's visible entries, skipping hidden and system files: first the
/// ones named in `order`, in that order, then the rest, folders first,
/// alphabetically. At most `max` of them.
pub fn list(dir: &str, order: &[String], max: usize) -> Vec<Entry> {
    let dir = expand_env(dir);
    let Ok(read) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    let mut list: Vec<(bool, Entry)> = read
        .filter_map(Result::ok)
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            if meta.file_attributes() & HIDDEN_OR_SYSTEM != 0 {
                return None;
            }
            let path = e.path();
            let entry = Entry {
                name: display_name(&path),
                path: path.to_string_lossy().into_owned(),
                modified: meta.last_write_time(),
            };
            Some((meta.is_dir(), entry))
        })
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
    if !order.is_empty() {
        let rank = |path: &str| {
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().to_lowercase());
            name.and_then(|n| order.iter().position(|o| o.to_lowercase() == n))
                .unwrap_or(usize::MAX)
        };
        // Stable, so unlisted files keep their usual order after the rest.
        list.sort_by_key(|e| rank(&e.1.path));
    }
    list.truncate(max);
    list.into_iter().map(|(_, e)| e).collect()
}

/// Shortcuts and programs show without their extension, like the Start menu.
pub fn display_name(path: &Path) -> String {
    let hide_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["lnk", "url", "exe", "appref-ms"].contains(&e.to_ascii_lowercase().as_str()));
    let name = if hide_ext { path.file_stem() } else { path.file_name() };
    name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
