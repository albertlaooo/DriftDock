//! Settings and dock items, stored as TOML. Normally in
//! %APPDATA%\DriftDock\config.toml; in portable mode, DriftDock.toml next to
//! the program.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::{Rgba, Theme};

/// Which screen edge the dock sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Edge; 4] = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];

    pub fn label(self) -> &'static str {
        match self {
            Edge::Bottom => "Bottom",
            Edge::Top => "Top",
            Edge::Left => "Left",
            Edge::Right => "Right",
        }
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

/// What happens to icons under the mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HoverStyle {
    /// Smooth rounded bulge: the icon under the cursor grows most.
    #[default]
    #[serde(alias = "fish-eye")]
    Bubble,
    /// Several icons around the cursor at full size, then easing off.
    Plateau,
    /// Size falls off in a straight line from the cursor.
    Flat,
    /// Only the icon under the cursor grows.
    Zoom,
    /// Icon under the cursor rises without growing.
    Lift,
    None,
}

impl HoverStyle {
    pub const ALL: [HoverStyle; 6] = [
        HoverStyle::None,
        HoverStyle::Flat,
        HoverStyle::Bubble,
        HoverStyle::Plateau,
        HoverStyle::Zoom,
        HoverStyle::Lift,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HoverStyle::Bubble => "Zoom: Bubble",
            HoverStyle::Plateau => "Zoom: Plateau",
            HoverStyle::Flat => "Zoom: Flat",
            HoverStyle::Zoom => "Zoom: Single icon",
            HoverStyle::Lift => "Lift",
            HoverStyle::None => "None",
        }
    }

    pub fn zooms(self) -> bool {
        !matches!(self, HoverStyle::Lift | HoverStyle::None)
    }

    /// Spreads across neighbours (as opposed to one icon at a time).
    pub fn spreads(self) -> bool {
        matches!(self, HoverStyle::Bubble | HoverStyle::Plateau | HoverStyle::Flat)
    }
}

/// Which way the dock grows when icons zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ZoomAnchor {
    /// The dock widens evenly on both sides and stays centred.
    #[default]
    Center,
    /// The spot under the cursor stays still; icons are pushed away from it.
    Cursor,
}

impl ZoomAnchor {
    pub const ALL: [ZoomAnchor; 2] = [ZoomAnchor::Center, ZoomAnchor::Cursor];

    pub fn label(self) -> &'static str {
        match self {
            ZoomAnchor::Center => "Both sides evenly",
            ZoomAnchor::Cursor => "Away from the cursor",
        }
    }
}

/// Feedback when an icon is clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClickStyle {
    #[default]
    Bounce,
    Pulse,
    Flash,
    None,
}

impl ClickStyle {
    pub const ALL: [ClickStyle; 4] = [
        ClickStyle::None,
        ClickStyle::Bounce,
        ClickStyle::Pulse,
        ClickStyle::Flash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ClickStyle::Bounce => "Bounce",
            ClickStyle::Pulse => "Pulse",
            ClickStyle::Flash => "Flash",
            ClickStyle::None => "None",
        }
    }
}

/// How smoothly icons are scaled while zooming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Low,
    Average,
    #[default]
    High,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Low, Quality::Average, Quality::High];

    pub fn label(self) -> &'static str {
        match self {
            Quality::Low => "Low Quality (Faster)",
            Quality::Average => "Average Quality",
            Quality::High => "High Quality (Slower)",
        }
    }
}

/// How the dock stacks with other windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layering {
    #[default]
    Top,
    Normal,
    Bottom,
}

impl Layering {
    pub const ALL: [Layering; 3] = [Layering::Top, Layering::Normal, Layering::Bottom];

    pub fn label(self) -> &'static str {
        match self {
            Layering::Top => "Always on top",
            Layering::Normal => "Normal",
            Layering::Bottom => "Always on bottom",
        }
    }
}

/// How a folder's contents are shown when you click it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderView {
    #[default]
    Grid,
    List,
    Fan,
}

impl FolderView {
    pub const ALL: [FolderView; 3] = [FolderView::Grid, FolderView::List, FolderView::Fan];

    pub fn label(self) -> &'static str {
        match self {
            FolderView::Grid => "Grid",
            FolderView::List => "List",
            FolderView::Fan => "Fan",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // ---- General
    /// Mark icons whose program has a window open.
    pub running_indicators: bool,
    /// Clicking an app that's already open brings its window forward.
    pub open_running: bool,
    /// Stop items being dragged around or off the dock. Hold Ctrl to override.
    pub lock_items: bool,
    /// Ctrl+Alt+R hides or shows the dock.
    pub hotkey: bool,
    /// Look for a newer release on GitHub when the dock starts, and once a
    /// day while it runs.
    pub check_updates: bool,

    // ---- Icons
    pub quality: Quality,
    /// Icon opacity at rest, 50-100 %.
    pub icon_opacity: u32,
    /// Icons become fully opaque as they zoom.
    pub zoom_opaque: bool,
    /// Icon size in pixels at 100% display scaling.
    pub icon_size: u32,
    pub hover_style: HoverStyle,
    /// Size of a fully zoomed icon, in pixels at 100% display scaling.
    pub zoom_size: u32,
    /// How many icons change size during the zoom.
    pub zoom_width: u32,
    /// How long the zoom takes to open or close, in milliseconds.
    pub zoom_ms: u32,
    /// Which way the dock grows as icons zoom.
    pub zoom_anchor: ZoomAnchor,
    /// Soft glow behind the hovered icon.
    pub hover_glow: bool,

    // ---- Position
    /// 0 = primary monitor, otherwise the monitor's number.
    pub monitor: u32,
    pub position: Edge,
    pub layering: Layering,
    /// Slides the dock along its edge, -100 % to 100 %.
    pub centering: i32,
    /// Distance from the screen edge, in pixels at 100% scaling.
    pub edge_offset: i32,

    // ---- Style
    /// Name of a built-in theme, or "Custom" to use [custom_theme].
    pub theme: String,
    /// Shelf opacity, 0-100 %.
    pub theme_opacity: u32,
    /// How much of the icons the shelf covers: 100 % wraps them completely
    /// with an even margin; lower values leave a thin strip along the edge.
    pub dock_size: u32,
    /// Shelf space past the first and last icon, as a percentage of the icon size.
    pub dock_padding: u32,
    /// Gap between icons in pixels at 100% display scaling.
    pub spacing: u32,
    pub labels: bool,
    pub label_font: String,
    /// Label text size in pixels at 100% scaling.
    pub label_size: u32,
    pub label_bold: bool,
    pub label_italic: bool,
    #[serde(with = "crate::theme::hex")]
    pub label_color: Rgba,
    #[serde(with = "crate::theme::hex")]
    pub label_outline: Rgba,
    pub label_outline_opacity: u32,
    #[serde(with = "crate::theme::hex")]
    pub label_shadow: Rgba,
    pub label_shadow_opacity: u32,
    /// Draw the theme's rounded bubble behind labels.
    pub label_background: bool,
    /// Every icon drawn as the same rounded square, like the Mac's dock.
    pub square_icons: bool,
    /// Default view for folders that don't choose their own.
    pub folder_view: FolderView,

    // ---- Behavior
    pub click_style: ClickStyle,
    /// Slide the dock away when the mouse leaves; bring it back by touching
    /// the screen edge under the dock.
    pub autohide: bool,
    /// How long hiding or showing takes, in milliseconds.
    pub autohide_ms: u32,
    /// How long to wait before hiding or showing, in milliseconds.
    pub hide_delay_ms: u32,
    /// With layering below "always on top": touching the edge brings the dock
    /// above other windows until the mouse leaves it.
    pub popup_on_mouseover: bool,
    pub popup_delay_ms: u32,

    /// Which version of the default look this file was written with. Files
    /// from before the classic look get it applied once on load.
    #[serde(default)]
    pub style_version: u32,
}

/// "Pop up on mouseover" is switched off for now: the dock ignores
/// [Settings::popup_on_mouseover] and the settings window greys it out.
/// Set this back to true to bring the feature back.
pub const POPUP_ON_MOUSEOVER_AVAILABLE: bool = false;

/// Current look version; see [Settings::apply_classic_look].
pub const STYLE_VERSION: u32 = 2;

/// The defaults are the owner's own setup.
impl Default for Settings {
    fn default() -> Self {
        Self {
            running_indicators: true,
            open_running: true,
            lock_items: false,
            hotkey: false,
            check_updates: true,
            quality: Quality::Average,
            icon_opacity: 100,
            zoom_opaque: true,
            icon_size: 48,
            hover_style: HoverStyle::Bubble,
            zoom_size: 83,
            zoom_width: 4,
            zoom_ms: 200,
            zoom_anchor: ZoomAnchor::Center,
            hover_glow: false,
            monitor: 0,
            position: Edge::Top,
            layering: Layering::Bottom,
            centering: 0,
            edge_offset: 10,
            theme: crate::theme::DEFAULT.to_string(),
            theme_opacity: 100,
            dock_size: 118,
            dock_padding: 18,
            spacing: 6,
            labels: true,
            label_font: "Tahoma".into(),
            label_size: 13,
            label_bold: false,
            label_italic: false,
            label_color: [255, 255, 255, 255],
            label_outline: [0, 0, 0, 255],
            label_outline_opacity: 0,
            label_shadow: [0, 0, 0, 255],
            label_shadow_opacity: 0,
            label_background: true,
            square_icons: false,
            folder_view: FolderView::Grid,
            click_style: ClickStyle::Bounce,
            autohide: false,
            autohide_ms: 222,
            hide_delay_ms: 600,
            popup_on_mouseover: false,
            popup_delay_ms: 207,
            style_version: STYLE_VERSION,
        }
    }
}

impl Settings {
    /// Resets the look (theme, sizes, zoom and labels) to the classic
    /// defaults, keeping items, position and behaviour.
    pub fn apply_classic_look(&mut self) {
        let d = Settings::default();
        self.theme = d.theme;
        self.theme_opacity = d.theme_opacity;
        self.dock_size = d.dock_size;
        self.dock_padding = d.dock_padding;
        self.spacing = d.spacing;
        self.quality = d.quality;
        if !self.hover_style.spreads() {
            self.hover_style = d.hover_style;
        }
        self.zoom_size = (self.icon_size + 64).min(256);
        self.zoom_width = d.zoom_width;
        self.zoom_ms = d.zoom_ms;
        self.zoom_anchor = d.zoom_anchor;
        self.hover_glow = d.hover_glow;
        self.labels = true;
        self.label_font = d.label_font;
        self.label_size = d.label_size;
        self.label_bold = d.label_bold;
        self.label_italic = d.label_italic;
        self.label_color = d.label_color;
        self.label_outline = d.label_outline;
        self.label_outline_opacity = d.label_outline_opacity;
        self.label_shadow = d.label_shadow;
        self.label_shadow_opacity = d.label_shadow_opacity;
        self.label_background = d.label_background;
        self.style_version = STYLE_VERSION;
    }

    /// Zoomed size as a multiple of the resting size.
    pub fn zoom_factor(&self) -> f32 {
        if self.hover_style.zooms() {
            (self.zoom_size as f32 / self.icon_size.max(1) as f32).clamp(1.0, 4.0)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemKind {
    /// A program, shortcut, document or URL.
    #[default]
    App,
    /// A folder whose contents open in a popup.
    Folder,
    /// A divider line between groups of icons.
    Separator,
    /// The Recycle Bin; its icon follows whether it's empty or full.
    RecycleBin,
    /// Opens DriftDock's settings.
    Settings,
    /// Quits DriftDock.
    Quit,
}

impl ItemKind {
    pub fn label(self) -> &'static str {
        match self {
            ItemKind::App => "App or file",
            ItemKind::Folder => "Folder",
            ItemKind::Separator => "Separator",
            ItemKind::RecycleBin => "Recycle Bin",
            ItemKind::Settings => "Dock Settings",
            ItemKind::Quit => "Quit",
        }
    }

    fn is_app(&self) -> bool {
        *self == ItemKind::App
    }
}

/// Window state for a launched program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    #[default]
    Normal,
    Maximized,
    Minimized,
}

impl RunMode {
    pub const ALL: [RunMode; 3] = [RunMode::Normal, RunMode::Maximized, RunMode::Minimized];

    pub fn label(self) -> &'static str {
        match self {
            RunMode::Normal => "Normal",
            RunMode::Maximized => "Maximized",
            RunMode::Minimized => "Minimized",
        }
    }

    fn is_normal(&self) -> bool {
        *self == RunMode::Normal
    }
}

/// Per-item override of "open running application instance".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenRunning {
    #[default]
    Global,
    Always,
    Never,
}

impl OpenRunning {
    pub const ALL: [OpenRunning; 3] = [OpenRunning::Global, OpenRunning::Always, OpenRunning::Never];

    pub fn label(self) -> &'static str {
        match self {
            OpenRunning::Global => "Use Global Setting",
            OpenRunning::Always => "Always",
            OpenRunning::Never => "Never",
        }
    }

    fn is_global(&self) -> bool {
        *self == OpenRunning::Global
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DockItem {
    #[serde(default, skip_serializing_if = "ItemKind::is_app")]
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Program, shortcut, folder, document or URL. %VARS% are expanded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
    /// Working folder for the program. Empty = the program's own folder.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub start_in: String,
    #[serde(default, skip_serializing_if = "RunMode::is_normal")]
    pub run: RunMode,
    #[serde(default, skip_serializing_if = "OpenRunning::is_global")]
    pub open_running: OpenRunning,
    /// Optional custom icon (.png, .ico, .exe ...). Defaults to the path's own icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Folders only: overrides the default folder view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<FolderView>,
    /// Folders only: file names in the order they were dragged into in the
    /// popup. Files not listed follow, folders first, A to Z.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}

impl DockItem {
    pub fn new(kind: ItemKind, name: &str, path: &str) -> Self {
        Self {
            kind,
            name: name.into(),
            path: path.into(),
            args: String::new(),
            start_in: String::new(),
            run: RunMode::Normal,
            open_running: OpenRunning::Global,
            icon: None,
            view: None,
            order: Vec::new(),
        }
    }

    /// An app or folder item for a dropped or picked path.
    pub fn from_path(path: &str) -> Self {
        let p = Path::new(path);
        let name = p
            .file_stem()
            .or_else(|| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        let kind = if p.is_dir() { ItemKind::Folder } else { ItemKind::App };
        Self::new(kind, &name, path)
    }

    /// Like `from_path`, for a path being added to the dock: a shortcut is
    /// copied into the dock's own folder first, so the item keeps working if
    /// the original is deleted or moved.
    pub fn adopt(path: &str) -> Self {
        let mut item = Self::from_path(path);
        item.path = keep_shortcut(path);
        item
    }

    pub fn separator() -> Self {
        Self::new(ItemKind::Separator, "", "")
    }

    /// A special item (Recycle Bin, Dock Settings, Quit) with its usual name.
    pub fn special(kind: ItemKind) -> Self {
        Self::new(kind, kind.label(), "")
    }

    pub fn is_separator(&self) -> bool {
        self.kind == ItemKind::Separator
    }

    /// Kinds that launch something from `path`.
    pub fn has_path(&self) -> bool {
        matches!(self.kind, ItemKind::App | ItemKind::Folder)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub settings: Settings,
    /// Colours used when settings.theme = "Custom".
    pub custom_theme: Theme,
    pub items: Vec<DockItem>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            custom_theme: Theme::default(),
            items: vec![
                DockItem::new(ItemKind::App, "File Explorer", r"%SystemRoot%\explorer.exe"),
                DockItem::new(ItemKind::App, "Command Prompt", r"%SystemRoot%\System32\cmd.exe"),
                DockItem::new(ItemKind::App, "Notepad", r"%SystemRoot%\System32\notepad.exe"),
                DockItem::new(ItemKind::App, "Task Manager", r"%SystemRoot%\System32\Taskmgr.exe"),
                DockItem::new(ItemKind::App, "Control Panel", r"%SystemRoot%\System32\control.exe"),
                DockItem::separator(),
                DockItem::special(ItemKind::Settings),
                DockItem::special(ItemKind::RecycleBin),
            ],
        }
    }
}

impl Config {
    pub fn theme(&self) -> Theme {
        crate::theme::resolve(&self.settings.theme, &self.custom_theme)
    }
}

const HEADER: &str = "# DriftDock settings.\n\
# Right-click the dock and choose \"Dock Settings...\" to change these in a window.\n\
# Edits made here are picked up the next time the dock starts or settings change.\n\n";

/// Where the dock keeps its own copies of shortcuts added to it: a
/// "Shortcuts" folder next to the config.
pub fn shortcuts_dir() -> PathBuf {
    path()
        .parent()
        .map(|p| p.join("Shortcuts"))
        .unwrap_or_else(|| PathBuf::from("Shortcuts"))
}

fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
}

fn in_dir(path: &Path, dir: &Path) -> bool {
    let (p, d) = (path.to_string_lossy().to_lowercase(), dir.to_string_lossy().to_lowercase());
    p.starts_with(&d)
}

/// Copies a shortcut (.lnk or .url) into `shortcuts_dir` and returns the
/// copy's path. Anything else, or a shortcut that's already there or can't
/// be copied, comes back unchanged.
pub fn keep_shortcut(path: &str) -> String {
    let src = PathBuf::from(expand_env(path));
    let dir = shortcuts_dir();
    if !is_shortcut(&src) || !src.is_file() || in_dir(&src, &dir) {
        return path.to_string();
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return path.to_string();
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = src.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut dest = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    match std::fs::copy(&src, &dest) {
        Ok(_) => dest.to_string_lossy().into_owned(),
        Err(_) => path.to_string(),
    }
}

/// Gives every shortcut item its own copy (items added before copies were
/// made), and deletes copies no item uses any more. True if items changed.
pub fn adopt_shortcuts(config: &mut Config) -> bool {
    let mut changed = false;
    for item in &mut config.items {
        if item.kind == ItemKind::App && !item.path.is_empty() {
            let kept = keep_shortcut(&item.path);
            if kept != item.path {
                item.path = kept;
                changed = true;
            }
        }
    }
    let used: Vec<String> = config
        .items
        .iter()
        .map(|i| expand_env(&i.path).to_lowercase())
        .collect();
    if let Ok(read) = std::fs::read_dir(shortcuts_dir()) {
        for entry in read.filter_map(Result::ok) {
            let p = entry.path();
            if is_shortcut(&p) && !used.contains(&p.to_string_lossy().to_lowercase()) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
    changed
}

/// Where the dock keeps its own copies of custom icons: an "Icons" folder
/// next to the config, so an icon still shows after its original is deleted.
pub fn icons_dir() -> PathBuf {
    path()
        .parent()
        .map(|p| p.join("Icons"))
        .unwrap_or_else(|| PathBuf::from("Icons"))
}

/// Picture files a custom icon can be copied as-is from. Anything else
/// (.exe, .dll, .lnk) has its icon drawn out by the dock and saved as a PNG.
pub fn is_image(path: &Path) -> bool {
    const IMAGES: [&str; 9] = ["png", "ico", "jpg", "jpeg", "bmp", "gif", "webp", "tif", "tiff"];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMAGES.iter().any(|i| e.eq_ignore_ascii_case(i)))
}

/// Whether `path` is one of the dock's own icon copies.
pub fn is_kept_icon(path: &str) -> bool {
    in_dir(Path::new(&expand_env(path)), &icons_dir())
}

/// Writes `bytes` into `icons_dir` as `<stem>.<ext>` and returns its path.
/// A file there with the same name and the same bytes is reused, so picking
/// the same icon twice doesn't pile up copies.
pub fn store_icon(stem: &str, ext: &str, bytes: &[u8]) -> Option<String> {
    let dir = icons_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let mut dest = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        if std::fs::read(&dest).is_ok_and(|b| b == bytes) {
            return Some(dest.to_string_lossy().into_owned());
        }
        dest = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    std::fs::write(&dest, bytes).ok()?;
    Some(dest.to_string_lossy().into_owned())
}

/// Copies a picture chosen as a custom icon into `icons_dir` and returns the
/// copy's path. Anything that isn't a picture, is already a copy, or can't be
/// copied comes back unchanged.
pub fn keep_icon(path: &str) -> String {
    let src = PathBuf::from(expand_env(path));
    if !is_image(&src) || !src.is_file() || is_kept_icon(path) {
        return path.to_string();
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = src.extension().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    std::fs::read(&src)
        .ok()
        .and_then(|bytes| store_icon(&stem, &ext, &bytes))
        .unwrap_or_else(|| path.to_string())
}

/// Deletes icon copies no item uses any more.
pub fn prune_icons(config: &Config) {
    let used: Vec<String> = config
        .items
        .iter()
        .filter_map(|i| i.icon.as_deref())
        .map(|p| expand_env(p).to_lowercase())
        .collect();
    if let Ok(read) = std::fs::read_dir(icons_dir()) {
        for entry in read.filter_map(Result::ok) {
            let p = entry.path();
            if p.is_file() && !used.contains(&p.to_string_lossy().to_lowercase()) {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// Where the config lives in portable mode: next to the program.
pub fn portable_path() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("DriftDock.toml"))
}

fn appdata_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("DriftDock")
        .join("config.toml")
}

pub fn is_portable() -> bool {
    portable_path().is_some_and(|p| p.exists())
}

pub fn path() -> PathBuf {
    match portable_path().filter(|p| p.exists()) {
        Some(p) => p,
        None => appdata_path(),
    }
}

/// Moves the config between %APPDATA% and the program's folder.
pub fn set_portable(portable: bool) -> Result<(), String> {
    let portable_file = portable_path().ok_or("can't find the program folder")?;
    let (from, to) = if portable {
        (appdata_path(), portable_file)
    } else {
        (portable_file, appdata_path())
    };
    if from == to || !from.exists() {
        return if portable {
            std::fs::write(&to, format!("{HEADER}{}", toml::to_string_pretty(&load()).unwrap_or_default()))
                .map_err(|e| e.to_string())
        } else {
            Ok(())
        };
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::copy(&from, &to).map_err(|e| format!("couldn't write {}: {e}", to.display()))?;
    std::fs::remove_file(&from).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load() -> Config {
    let path = path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(mut config) => {
                // Written before the classic look? Apply it once.
                let restyle = config.settings.style_version < STYLE_VERSION;
                if restyle {
                    config.settings.apply_classic_look();
                }
                // The "Mac Style" theme is now called "Default".
                let renamed = config.settings.theme.eq_ignore_ascii_case(crate::theme::OLD_MAC_NAME);
                if renamed {
                    config.settings.theme = crate::theme::DEFAULT.to_string();
                }
                // Written by an older version? Re-save so new settings show up in the file.
                if restyle || renamed || missing_settings(&text) {
                    save(&config);
                }
                config
            }
            Err(err) => {
                eprintln!("config error in {}: {err}", path.display());
                // Keep the user's broken file so saving defaults doesn't destroy it.
                let _ = std::fs::copy(&path, path.with_extension("toml.bak"));
                Config::default()
            }
        },
        Err(_) => {
            let config = Config::default();
            save(&config);
            config
        }
    }
}

/// True if the file's [settings] table lacks any key that Settings has.
fn missing_settings(text: &str) -> bool {
    let Ok(file) = text.parse::<toml::Table>() else {
        return false;
    };
    let Ok(toml::Value::Table(defaults)) = toml::Value::try_from(Settings::default()) else {
        return false;
    };
    let present = file.get("settings").and_then(|v| v.as_table());
    defaults
        .keys()
        .any(|key| present.is_none_or(|table| !table.contains_key(key)))
        || !file.contains_key("custom_theme")
}

pub fn save(config: &Config) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match toml::to_string_pretty(config) {
        Ok(text) => {
            if let Err(err) = std::fs::write(&path, format!("{HEADER}{text}")) {
                eprintln!("could not save {}: {err}", path.display());
            }
        }
        Err(err) => eprintln!("could not serialise config: {err}"),
    }
}

/// Expands `%NAME%` environment variables. Unknown names are left as-is.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) if !name.is_empty() => out.push_str(&value),
                    _ => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
