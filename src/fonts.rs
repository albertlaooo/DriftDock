//! Finds installed font files by family name, using the font list Windows
//! keeps in the registry (machine-wide and per-user installs).

use std::collections::BTreeSet;
use std::path::PathBuf;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumValueW,
    RegOpenKeyExW,
};
use windows::core::{PWSTR, w};

/// One face in a font file. `index` picks the face inside a .ttc collection.
#[derive(Debug, Clone)]
pub struct Face {
    pub name: String,
    pub path: PathBuf,
    pub index: u32,
}

const STYLE_WORDS: &[&str] = &[
    "regular", "bold", "italic", "oblique", "light", "semilight", "semibold", "demibold",
    "black", "thin", "medium", "extralight", "extrabold", "heavy", "condensed", "narrow",
];

fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("Fonts")
}

/// Every installed face listed in the registry.
pub fn faces() -> Vec<Face> {
    let mut faces = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        unsafe {
            let mut key = HKEY::default();
            let opened = RegOpenKeyExW(
                root,
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"),
                0,
                KEY_READ,
                &mut key,
            );
            if opened != ERROR_SUCCESS {
                continue;
            }
            let mut i = 0;
            loop {
                let mut name = [0u16; 512];
                let mut name_len = name.len() as u32;
                let mut data = [0u8; 2048];
                let mut data_len = data.len() as u32;
                let status = RegEnumValueW(
                    key,
                    i,
                    PWSTR(name.as_mut_ptr()),
                    &mut name_len,
                    None,
                    None,
                    Some(data.as_mut_ptr()),
                    Some(&mut data_len),
                );
                if status != ERROR_SUCCESS {
                    break;
                }
                i += 1;
                let name = String::from_utf16_lossy(&name[..name_len as usize]);
                let wide: Vec<u16> = data[..data_len as usize]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&c| c != 0)
                    .collect();
                let file = String::from_utf16_lossy(&wide);
                let lower = file.to_ascii_lowercase();
                if !(lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc")) {
                    continue;
                }
                let path = if file.contains('\\') {
                    PathBuf::from(file)
                } else {
                    fonts_dir().join(file)
                };
                // "Cambria & Cambria Math (TrueType)" lists two faces of one .ttc.
                let base = name.split(" (").next().unwrap_or(&name);
                for (index, face) in base.split(" & ").enumerate() {
                    faces.push(Face {
                        name: face.trim().to_string(),
                        path: path.clone(),
                        index: index as u32,
                    });
                }
            }
            let _ = RegCloseKey(key);
        }
    }
    faces
}

/// The family part of a face name: "Segoe UI Bold Italic" -> "Segoe UI".
fn family_of(name: &str) -> String {
    let mut words: Vec<&str> = name.split_whitespace().collect();
    while words.len() > 1
        && words
            .last()
            .is_some_and(|w| STYLE_WORDS.contains(&w.to_ascii_lowercase().as_str()))
    {
        words.pop();
    }
    words.join(" ")
}

/// Installed font families, sorted, for the settings font picker.
pub fn families() -> Vec<String> {
    faces()
        .iter()
        .map(|f| family_of(&f.name))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The best matching face for a family and style. Falls back to dropping
/// italic, then bold, so a family without a bold face still works.
pub fn find(family: &str, bold: bool, italic: bool) -> Option<Face> {
    let faces = faces();
    let lookup = |wanted: &str| {
        faces
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case(wanted))
            .cloned()
    };
    let mut candidates = Vec::new();
    match (bold, italic) {
        (true, true) => candidates.extend([format!("{family} Bold Italic"), format!("{family} Bold")]),
        (true, false) => candidates.push(format!("{family} Bold")),
        (false, true) => candidates.push(format!("{family} Italic")),
        (false, false) => {}
    }
    candidates.extend([family.to_string(), format!("{family} Regular")]);
    candidates.iter().find_map(|c| lookup(c))
}
