//! Putting shortcuts into a folder, so a dock folder can hold apps, games
//! and files of its own.

use std::path::{Path, PathBuf};

use driftdock::config::expand_env;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, SHParseDisplayName, ShellLink};
use windows::core::{HSTRING, Interface};

/// Puts a shortcut to `target` into `folder`, called `name`, and returns the
/// new file. A shortcut (.lnk or .url) is copied as it is; `shell:` paths
/// (Store apps) and anything else get a new shortcut pointing at them.
pub fn add_to_folder(folder: &Path, target: &str, name: &str) -> Result<PathBuf, String> {
    let target = expand_env(target);
    let ext = Path::new(&target)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .filter(|e| e == "lnk" || e == "url");
    let dest = free_name(folder, &file_name(name), ext.as_deref().unwrap_or("lnk"));
    if ext.is_some() {
        std::fs::copy(&target, &dest).map_err(|e| e.to_string())?;
        return Ok(dest);
    }
    let fail = |e: windows::core::Error| e.message();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        if target.to_ascii_lowercase().starts_with("shell:") {
            // A Store app has no file to point at, only its place in the shell.
            let mut pidl = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(target.as_str()), None, &mut pidl, 0, None).map_err(fail)?;
            let set = link.SetIDList(pidl);
            CoTaskMemFree(Some(pidl as *const _));
            set.map_err(fail)?;
        } else {
            link.SetPath(&HSTRING::from(target.as_str())).map_err(fail)?;
            if let Some(dir) = Path::new(&target).parent().filter(|d| d.is_dir()) {
                let _ = link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()));
            }
        }
        let file: IPersistFile = link.cast().map_err(fail)?;
        file.Save(&HSTRING::from(dest.as_os_str()), true).map_err(fail)?;
    }
    Ok(dest)
}

/// Moves a file to the Recycle Bin (so taking something out of a folder
/// can be undone), without asking. True if it went.
pub fn recycle(path: &str) -> bool {
    use windows::Win32::UI::Shell::{
        FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW,
    };
    // The list of files ends with an empty one: two nuls.
    let mut from: Vec<u16> = path.encode_utf16().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        ..Default::default()
    };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

/// `name` with the characters Windows doesn't allow in file names removed.
fn file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { ' ' } else { c })
        .collect();
    let clean = clean.trim().trim_end_matches('.').trim().to_string();
    if clean.is_empty() { "Shortcut".into() } else { clean }
}

/// `folder\name.ext`, or `name (2).ext` and so on if that's taken.
fn free_name(folder: &Path, name: &str, ext: &str) -> PathBuf {
    let mut dest = folder.join(format!("{name}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = folder.join(format!("{name} ({n}).{ext}"));
        n += 1;
    }
    dest
}
