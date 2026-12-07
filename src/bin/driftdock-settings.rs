//! DriftDock's settings window. Every change is saved to the config and the
//! running dock is told to reload, so edits show up on the dock right away.
//! "Undo changes" puts everything back the way it was when the window opened.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// The dock's own icon loader, so the previews show the real icons.
#[allow(dead_code)]
#[path = "../builtin.rs"]
mod builtin;
#[allow(dead_code)]
#[path = "../icons.rs"]
mod icons;

#[path = "../running.rs"]
#[allow(dead_code)]
mod running;

#[path = "../apps.rs"]
mod apps;

#[path = "../shortcut.rs"]
#[allow(dead_code)]
mod shortcut;

use std::collections::HashMap;
use std::f32::consts::PI;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Id, Layout, Margin, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use driftdock::config::{
    self, ClickStyle, Config, DockItem, Edge, FolderView, HoverStyle, ItemKind, Layering,
    OpenRunning, Quality, RunMode, Settings, ZoomAnchor,
};
use driftdock::theme::{self, Rgba, Theme};
use driftdock::{autostart, folders, fonts, ipc, monitors, update};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW, SW_RESTORE,
    SetForegroundWindow, ShowWindow,
};
use windows::core::{HSTRING, PCWSTR};

const TITLE: &str = "DriftDock Settings";
/// Wait this long after the last edit before saving, so dragging a slider
/// doesn't rewrite the file on every frame.
const SAVE_DELAY: Duration = Duration::from_millis(150);

/// Where donations go. The installer's finish page links to Ko-fi too
/// (installer\driftdock.iss), so change it there as well.
const KOFI_URL: &str = "https://ko-fi.com/albertlaooo";
const SPONSORS_URL: &str = "https://github.com/sponsors/albertlaooo";
/// Ko-fi's own coral, so its button is recognised at a glance.
const KOFI: Color32 = Color32::from_rgb(255, 94, 91);
/// GitHub Sponsors' pink, for its heart.
const SPONSOR_PINK: Color32 = Color32::from_rgb(219, 97, 162);

// ---- colours ----------------------------------------------------------------

const BG: Color32 = Color32::from_rgb(20, 22, 26);
const SIDEBAR: Color32 = Color32::from_rgb(17, 19, 23);
const CARD: Color32 = Color32::from_rgb(28, 31, 37);
const BORDER: Color32 = Color32::from_rgb(42, 46, 54);
const DIVIDER: Color32 = Color32::from_rgb(38, 42, 49);
const FIELD: Color32 = Color32::from_rgb(20, 22, 26);
const TEXT: Color32 = Color32::from_rgb(232, 234, 237);
const SUBTLE: Color32 = Color32::from_rgb(197, 202, 211);
const MUTED: Color32 = Color32::from_rgb(154, 161, 173);
const FAINT: Color32 = Color32::from_rgb(111, 118, 130);
const ACCENT: Color32 = Color32::from_rgb(124, 196, 255);
const ACCENT_DEEP: Color32 = Color32::from_rgb(30, 58, 82);
const ON_ACCENT: Color32 = Color32::from_rgb(11, 18, 32);
const PICKED: Color32 = Color32::from_rgb(30, 42, 56);
const NAV_PICKED: Color32 = Color32::from_rgb(31, 35, 42);
const SEG_PICKED: Color32 = Color32::from_rgb(42, 52, 66);
const WALLPAPER: Color32 = Color32::from_rgb(23, 54, 59);
const WALLPAPER_EDGE: Color32 = Color32::from_rgb(47, 81, 87);
const DANGER_BG: Color32 = Color32::from_rgb(42, 23, 25);
const DANGER_EDGE: Color32 = Color32::from_rgb(91, 44, 51);
const DANGER_TEXT: Color32 = Color32::from_rgb(255, 180, 189);
const GOOD: Color32 = Color32::from_rgb(95, 211, 141);

/// Width of the controls column in a settings row that holds a slider.
const SLIDER_W: f32 = 290.0;

fn main() -> eframe::Result {
    // The shell's icon loader needs COM on this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    // "--autostart on|off": turn "Run at startup" on or off and quit, with no
    // window. The installer uses it, so the sign-in task is made the same way
    // as from the General page.
    if let Some(state) = arg("--autostart") {
        let result = match state.as_str() {
            "on" => autostart::set_enabled(true),
            "off" => autostart::set_enabled(false),
            _ => Err(format!("--autostart takes on or off, not {state}")),
        };
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // "--check-updates on|off": turn "Check for updates automatically" on or
    // off and quit, with no window. The installer uses it for its checkbox.
    if let Some(state) = arg("--check-updates") {
        let on = match state.as_str() {
            "on" => true,
            "off" => false,
            _ => {
                eprintln!("--check-updates takes on or off, not {state}");
                std::process::exit(1);
            }
        };
        let mut config = driftdock::config::load();
        config.settings.check_updates = on;
        driftdock::config::save(&config);
        return Ok(());
    }
    // "--screenshot <file.png> [--page <name>]": draw ~120 frames, save a
    // picture of the window and quit, without taking focus.
    let shot = arg("--screenshot").map(std::path::PathBuf::from);
    // The picker alone, in a small window of its own (from the dock's
    // right-click menu), adding at place N on the dock (or the end):
    //   "--add-app [--at N]"       one app onto the dock
    //   "--new-folder [--at N]"    a new dock folder, named and filled
    //   "--add-app --into <dir>"   apps and files into that dock folder
    let at = arg("--at").and_then(|n| n.parse().ok());
    let add_app = if args.iter().any(|a| a == "--new-folder") {
        Some(Standalone { purpose: Purpose::NewFolder, at })
    } else if args.iter().any(|a| a == "--add-app") {
        let purpose = arg("--into").map_or(Purpose::Dock, |dir| Purpose::Folder(dir.into()));
        Some(Standalone { purpose, at })
    } else {
        None
    };
    if shot.is_none() && add_app.is_none() && focus_existing() {
        return Ok(());
    }
    // "--item N" opens the Items page on item N (from "Icon Settings...").
    let item = arg("--item").and_then(|n| n.parse().ok());
    let page = arg("--page").and_then(|name| Page::from_name(&name));
    // "--scroll N" (with --screenshot): scroll the page down N pixels first.
    let scroll: Option<f32> = arg("--scroll").and_then(|n| n.parse().ok());

    // "--size WxH" (with --screenshot): a taller window shows whole pages.
    let size = arg("--size")
        .and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?])))
        .unwrap_or(if add_app.is_some() { [540.0, 620.0] } else { [1000.0, 740.0] });
    let title = match add_app.as_ref().map(|s| &s.purpose) {
        Some(Purpose::Folder(dir)) => format!(
            "Add to {}",
            dir.file_name().map_or_else(|| dir.to_string_lossy(), |n| n.to_string_lossy())
        ),
        Some(Purpose::NewFolder) => "New dock folder".to_string(),
        Some(Purpose::Dock) => "Add an app to the dock".to_string(),
        None => TITLE.to_string(),
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_icon(window_icon())
        .with_title(&title)
        .with_inner_size(size)
        .with_min_inner_size(if add_app.is_some() { [420.0, 420.0] } else { [820.0, 560.0] });
    if shot.is_some() {
        viewport = viewport.with_active(false);
        #[cfg(windows)]
        {
            viewport = viewport.with_window_level(egui::WindowLevel::AlwaysOnBottom);
        }
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let quiet = shot.is_some();
    let result = eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            setup_style(&cc.egui_ctx);
            let mut app = SettingsApp::new(item);
            if let Some(page) = page {
                app.page = page;
            }
            if let Some(standalone) = add_app {
                app.picker.open(&cc.egui_ctx, standalone.purpose.clone());
                app.standalone = Some(standalone);
            }
            app.shot = shot.map(|p| (p, 0));
            app.shot_scroll = scroll;
            Ok(Box::new(app))
        }),
    );
    // There's no console to print to, so without this a window that can't be
    // made (no OpenGL 2, as in some virtual machines) would just never appear.
    if let Err(e) = &result
        && !quiet
    {
        let text = format!("The settings window couldn't open.\n\n{e}");
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(text),
                &HSTRING::from("DriftDock"),
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
            );
        }
    }
    result
}

/// Saves an egui screenshot as a PNG.
fn save_png(image: &egui::ColorImage, path: &std::path::Path) -> Result<(), String> {
    let [w, h] = image.size;
    let mut pm = tiny_skia::Pixmap::new(w as u32, h as u32).ok_or("empty picture")?;
    for (d, c) in pm.data_mut().chunks_exact_mut(4).zip(&image.pixels) {
        let [r, g, b, a] = c.to_array();
        d.copy_from_slice(&[r, g, b, a]);
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    pm.save_png(path).map_err(|e| e.to_string())
}

/// If the settings window is already open, brings it forward.
fn focus_existing() -> bool {
    unsafe {
        match FindWindowW(PCWSTR::null(), &HSTRING::from(TITLE)) {
            Ok(hwnd) if !hwnd.is_invalid() => {
                let _ = ShowWindow(hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(hwnd);
                true
            }
            _ => false,
        }
    }
}

/// The title bar and taskbar icon (made by `cargo run --example make_icon`).
fn window_icon() -> std::sync::Arc<egui::IconData> {
    let png = include_bytes!("../../assets/driftdock-64.png");
    let icon = match tiny_skia::Pixmap::decode_png(png) {
        Ok(pm) => egui::IconData {
            rgba: pm
                .pixels()
                .iter()
                .flat_map(|p| {
                    let c = p.demultiply();
                    [c.red(), c.green(), c.blue(), c.alpha()]
                })
                .collect(),
            width: pm.width(),
            height: pm.height(),
        },
        Err(_) => egui::IconData::default(),
    };
    std::sync::Arc::new(icon)
}

fn file_mtime() -> Option<SystemTime> {
    std::fs::metadata(config::path()).and_then(|m| m.modified()).ok()
}

// ---- pages ------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Items,
    Appearance,
    Animation,
    Placement,
    General,
    About,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::General,
        Page::Items,
        Page::Appearance,
        Page::Animation,
        Page::Placement,
        Page::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Items => "Items",
            Page::Appearance => "Appearance",
            Page::Animation => "Animation",
            Page::Placement => "Placement",
            Page::General => "General",
            Page::About => "About",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Page::Items => "What's on the dock. Drag items in the list to reorder them.",
            Page::Appearance => "Theme, shelf, icon size and labels",
            Page::Animation => "How icons zoom under the mouse and react when clicked",
            Page::Placement => "Where the dock sits and when it shows",
            Page::General => "Startup, open apps and shortcuts",
            Page::About => "Version and where your settings live",
        }
    }

    /// Page names, including the old ones, for `--page`.
    fn from_name(name: &str) -> Option<Page> {
        let name = name.to_ascii_lowercase();
        let page = match name.as_str() {
            "icons" | "style" => Page::Appearance,
            "behavior" | "behaviour" => Page::Animation,
            "position" => Page::Placement,
            _ => return Page::ALL.into_iter().find(|p| p.label().eq_ignore_ascii_case(&name)),
        };
        Some(page)
    }
}

/// Words that find a setting from the sidebar's search box.
const SEARCH: &[(&str, Page)] = &[
    ("Add an app, file or folder", Page::Items),
    ("Folder view (grid, list, fan)", Page::Items),
    ("Theme", Page::Appearance),
    ("Shelf opacity", Page::Appearance),
    ("Shelf height", Page::Appearance),
    ("End padding", Page::Appearance),
    ("Icon spacing", Page::Appearance),
    ("Icon size", Page::Appearance),
    ("Icon opacity", Page::Appearance),
    ("Square icons", Page::Appearance),
    ("Quality", Page::Appearance),
    ("Labels, font and colours", Page::Appearance),
    ("Zoom on hover", Page::Animation),
    ("Zoomed size", Page::Animation),
    ("Zoom reach", Page::Animation),
    ("Animation speed", Page::Animation),
    ("Glow", Page::Animation),
    ("Launch effect (bounce, pulse, flash)", Page::Animation),
    ("Screen edge", Page::Placement),
    ("Monitor", Page::Placement),
    ("Layering (always on top)", Page::Placement),
    ("Centering", Page::Placement),
    ("Distance from edge", Page::Placement),
    ("Auto-hide", Page::Placement),
    ("Pop up on mouseover", Page::Placement),
    ("Run at startup", Page::General),
    ("Portable mode", Page::General),
    ("Running indicators", Page::General),
    ("Switch to open apps", Page::General),
    ("Lock items", Page::General),
    ("Show and hide shortcut (Ctrl+Alt+R)", Page::General),
    ("Check for updates automatically", Page::General),
    ("Check for updates now", Page::General),
    ("Settings file", Page::About),
    ("Save configuration", Page::About),
    ("Support DriftDock (donate)", Page::About),
    ("Ko-fi (buy me a coffee)", Page::About),
    ("GitHub Sponsors", Page::About),
];

// ---- app state --------------------------------------------------------------

struct SettingsApp {
    config: Config,
    /// What's on disk; differences from `config` are pending saves.
    saved: Config,
    /// The config when the window opened, restored by "Undo changes".
    original: Config,
    page: Page,
    selected: Option<usize>,
    autostart: bool,
    portable: bool,
    message: Option<String>,
    dirty_since: Option<Instant>,
    mtime: Option<SystemTime>,
    last_file_check: Instant,
    monitors: Vec<String>,
    font_families: Vec<String>,
    search: String,
    /// Icons as textures, keyed like the dock's icon cache.
    textures: HashMap<String, Option<egui::TextureHandle>>,
    /// An item being dragged in the Items list.
    list_drag: Option<usize>,
    /// `--screenshot`: where to save the picture, and frames drawn so far.
    shot: Option<(std::path::PathBuf, u32)>,
    shot_scroll: Option<f32>,
    /// The "Add app" search dialog.
    picker: AppPicker,
    /// Set when the window is only the "Add an app" search (`--add-app`).
    standalone: Option<Standalone>,
    /// A "Check now" running in the background.
    update_check: Option<std::sync::mpsc::Receiver<Result<update::Status, String>>>,
    /// What the last "Check now" found.
    update_result: Option<Result<update::Status, String>>,
    /// An update being downloaded; the answer is whether its installer started.
    update_install: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// Why the last "Install" didn't work.
    update_install_error: Option<String>,
}

/// What the "Add an app" picker is adding to.
#[derive(Clone, Default, PartialEq)]
enum Purpose {
    /// One app, straight onto the dock.
    #[default]
    Dock,
    /// A new dock folder: its name, and any apps to start it with.
    NewFolder,
    /// More apps and files for this dock folder.
    Folder(std::path::PathBuf),
}

/// A button pressed in a dock folder's editor, done once it's drawn.
enum FolderAction {
    AddApps(String),
    AddFiles(String),
    Explore(String),
}

/// The window when it's only the picker (`--add-app`, `--new-folder`).
struct Standalone {
    purpose: Purpose,
    /// Where on the dock a new item goes; the end when not given.
    at: Option<usize>,
}

/// The "Add an app" picker: installed apps, searchable by name. Adding to
/// the dock takes one; a folder takes as many as are ticked, plus files.
/// The list is found once, the first time it opens, and kept while the
/// window is open.
#[derive(Default)]
struct AppPicker {
    open: bool,
    purpose: Purpose,
    query: String,
    /// The new folder's name (`Purpose::NewFolder`).
    folder_name: String,
    /// None until the list has been found.
    apps: Option<Vec<apps::App>>,
    icons: Vec<Option<egui::TextureHandle>>,
    loading: Option<std::sync::mpsc::Receiver<apps::Found>>,
    /// Apps ticked so far, in the order they were ticked.
    ticked: Vec<apps::App>,
    /// Files added with "Add files…", listed above the apps.
    files: Vec<(apps::App, Option<egui::TextureHandle>)>,
    /// The highlighted row, moved with the arrow keys.
    highlight: usize,
    /// The first field takes the keyboard when the picker opens.
    focus: bool,
}

/// Size icons in the picker are loaded at, in pixels.
const PICKER_ICON_PX: u32 = 48;

/// A row in the picker's list.
#[derive(Clone, Copy)]
enum Row {
    /// One of the files added with "Add files…".
    File(usize),
    /// An installed app, by its place in `apps`.
    App(usize),
}

/// What happened in the picker this frame.
enum Picked {
    Nothing,
    /// The app to put on the dock.
    One(apps::App),
    /// What goes in the folder (`Purpose::NewFolder` or `Purpose::Folder`).
    Many(Vec<apps::App>),
    /// "Browse for a file…" (`Purpose::Dock`).
    Browse,
    Cancel,
}

impl AppPicker {
    fn open(&mut self, ctx: &egui::Context, purpose: Purpose) {
        *self = AppPicker {
            open: true,
            purpose,
            focus: true,
            apps: self.apps.take(),
            icons: std::mem::take(&mut self.icons),
            loading: self.loading.take(),
            ..Default::default()
        };
        if self.apps.is_none() && self.loading.is_none() {
            let ctx = ctx.clone();
            self.loading = Some(apps::find(PICKER_ICON_PX, move || ctx.request_repaint()));
        }
    }

    /// Takes several (for a folder) rather than one.
    fn many(&self) -> bool {
        self.purpose != Purpose::Dock
    }

    fn title(&self) -> String {
        match &self.purpose {
            Purpose::Dock => "Add an app to the dock".into(),
            Purpose::NewFolder => "New folder".into(),
            Purpose::Folder(dir) => format!("Add to {}", dir.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
        }
    }

    /// Takes in whatever the finder has sent since the last frame.
    fn receive(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.loading else { return };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok(apps::Found::List(list)) => {
                    self.icons = vec![None; list.len()];
                    self.apps = Some(list);
                }
                Ok(apps::Found::Icon(i, pm)) => {
                    if let Some(slot) = self.icons.get_mut(i) {
                        *slot = Some(texture_of(ctx, &format!("app-{i}"), &pm));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.loading = None;
            self.apps.get_or_insert_with(Vec::new);
        }
    }

    /// Places in the list of the apps matching the search: every word typed
    /// must appear in the name. Names starting with the search come first.
    fn matches(&self) -> Vec<usize> {
        let Some(apps) = &self.apps else { return Vec::new() };
        let query = self.query.trim().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut hits: Vec<usize> = (0..apps.len())
            .filter(|&i| {
                let name = apps[i].name.to_lowercase();
                words.iter().all(|w| name.contains(w))
            })
            .collect();
        if !query.is_empty() {
            hits.sort_by_key(|&i| !apps[i].name.to_lowercase().starts_with(&query));
        }
        hits
    }

    fn is_ticked(&self, app: &apps::App) -> bool {
        self.ticked.iter().any(|t| t.path == app.path)
    }

    /// Ticks or unticks a row. Unticking a file takes it off the list.
    fn toggle(&mut self, row: Row) {
        match row {
            Row::File(k) => {
                if k < self.files.len() {
                    self.files.remove(k);
                }
            }
            Row::App(i) => {
                let Some(app) = self.apps.as_ref().and_then(|a| a.get(i)).cloned() else { return };
                if self.is_ticked(&app) {
                    self.ticked.retain(|t| t.path != app.path);
                } else {
                    self.ticked.push(app);
                }
            }
        }
    }

    /// Everything chosen for a folder: the files, then the ticked apps.
    fn chosen(&self) -> Vec<apps::App> {
        self.files.iter().map(|(f, _)| f.clone()).chain(self.ticked.iter().cloned()).collect()
    }

    /// Draws the picker inside the settings window as a dialog. Anything but
    /// `Picked::Nothing` means it has closed.
    fn show(&mut self, ctx: &egui::Context) -> Picked {
        let mut outcome = Picked::Nothing;
        let modal = egui::Modal::new(Id::unique("add-app"))
            .frame(
                egui::Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(12)
                    .inner_margin(Margin::same(18)),
            )
            .show(ctx, |ui| {
                ui.set_width(460.0);
                // Room for the heading, fields and buttons in a short window.
                let room = if self.purpose == Purpose::NewFolder { 370.0 } else { 300.0 };
                let list_height = (ctx.content_rect().height() - room).clamp(140.0, 340.0);
                outcome = self.body(ui, list_height);
            });
        if matches!(outcome, Picked::Nothing) && modal.should_close() {
            outcome = Picked::Cancel;
        }
        if !matches!(outcome, Picked::Nothing) {
            self.open = false;
        }
        outcome
    }

    /// The picker's contents: heading, fields, the list and the buttons.
    /// `list_height` is how tall the list may be.
    fn body(&mut self, ui: &mut Ui, list_height: f32) -> Picked {
        let ctx = ui.ctx().clone();
        self.receive(&ctx);
        let many = self.many();
        let hits = self.matches();
        let rows: Vec<Row> = (0..self.files.len()).map(Row::File).chain(hits.iter().map(|&i| Row::App(i))).collect();
        self.highlight = self.highlight.min(rows.len().saturating_sub(1));
        let mut outcome = Picked::Nothing;
        let mut clicked: Option<Row> = None;
        let (down, up, enter) = ctx.input(|i| {
            (i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::Enter))
        });
        let moved = down || up;
        if down {
            self.highlight = (self.highlight + 1).min(rows.len().saturating_sub(1));
        }
        if up {
            self.highlight = self.highlight.saturating_sub(1);
        }

        ui.label(RichText::new(self.title()).size(18.0).family(semibold()).color(TEXT));
        ui.add_space(2.0);
        let about = match self.purpose {
            Purpose::Dock => "Everything installed on this PC, from the Start menu and the Store.",
            Purpose::NewFolder => "Name the folder and tick what goes in it. You can add more later from its right-click menu.",
            Purpose::Folder(_) => "Tick the apps to add. Each goes in the folder as a shortcut.",
        };
        ui.label(RichText::new(about).size(12.5).color(MUTED));
        ui.add_space(12.0);

        let mut name_focused = false;
        if self.purpose == Purpose::NewFolder {
            field_label(ui, "Name");
            let name = ui.add(
                egui::TextEdit::singleline(&mut self.folder_name)
                    .align(Align2::LEFT_CENTER)
                    .hint_text("Games, Work, Tools…")
                    .desired_width(f32::INFINITY),
            );
            if self.focus {
                name.request_focus();
                self.focus = false;
            }
            name_focused = name.has_focus() || name.lost_focus();
            ui.add_space(8.0);
        }

        // Search box, like the sidebar's.
        let search = egui::Frame::new()
            .fill(FIELD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 2))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    search_glyph(ui);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .align(Align2::LEFT_CENTER)
                            .hint_text("Search apps")
                            .frame(egui::Frame::NONE)
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner
            })
            .inner;
        if self.focus {
            search.request_focus();
            self.focus = false;
        }
        if search.changed() {
            self.highlight = self.files.len();
        }
        ui.add_space(10.0);

        let mut hover_row = None;
        match &self.apps {
            None => {
                ui.allocate_ui(vec2(ui.available_width(), list_height), |ui| {
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new("Finding your apps…").size(13.0).color(MUTED));
                    });
                    ui.set_min_height(list_height - 12.0);
                });
            }
            Some(apps) => {
                egui::ScrollArea::vertical()
                    .max_height(list_height)
                    .min_scrolled_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if rows.is_empty() {
                            ui.add_space(12.0);
                            ui.label(RichText::new("No apps match. Try another name, or browse for the file.").size(13.0).color(MUTED));
                        }
                        for (n, row) in rows.iter().enumerate() {
                            let (app, tex, ticked) = match *row {
                                Row::File(k) => (&self.files[k].0, self.files[k].1.as_ref(), true),
                                Row::App(i) => (&apps[i], self.icons.get(i).and_then(|t| t.as_ref()), self.is_ticked(&apps[i])),
                            };
                            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                            if response.hovered() && !moved {
                                hover_row = Some(n);
                            }
                            let lit = n == self.highlight;
                            if lit && moved {
                                response.scroll_to_me(None);
                            }
                            let p = ui.painter();
                            if lit {
                                p.rect_filled(rect, 8, NAV_PICKED);
                            }
                            let mut x = rect.left() + 10.0;
                            if many {
                                let bx = Rect::from_center_size(pos2(x + 8.0, rect.center().y), vec2(16.0, 16.0));
                                paint_tick_box(p, bx, ticked);
                                x += 26.0;
                            }
                            let icon = Rect::from_center_size(pos2(x + 14.0, rect.center().y), vec2(26.0, 26.0));
                            paint_icon(p, icon, tex, &app.name, 1.0);
                            let label = match row {
                                Row::File(_) => format!("{}  ·  file", app.name),
                                Row::App(_) => app.name.clone(),
                            };
                            p.text(
                                pos2(x + 38.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(14.0),
                                if lit || ticked { Color32::WHITE } else { SUBTLE },
                            );
                            if response.clicked() {
                                clicked = Some(*row);
                            }
                        }
                    });
            }
        }
        if let Some(n) = hover_row {
            self.highlight = n;
        }

        ui.add_space(12.0);
        let count = self.files.len() + self.ticked.len();
        ui.horizontal(|ui| {
            if many {
                if button(ui, "Add files…").clicked() {
                    self.add_files(&ctx);
                }
            } else if button(ui, "Browse for a file…").clicked() {
                outcome = Picked::Browse;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match self.purpose {
                    Purpose::Dock => {}
                    Purpose::NewFolder => {
                        let label = match count {
                            0 => "Create folder".to_string(),
                            1 => "Create with 1 item".to_string(),
                            n => format!("Create with {n} items"),
                        };
                        if primary_button(ui, &label).clicked() {
                            outcome = Picked::Many(self.chosen());
                        }
                    }
                    Purpose::Folder(_) => {
                        let label = if count == 1 { "Add 1 item".to_string() } else { format!("Add {count} items") };
                        if ui.add_enabled_ui(count > 0, |ui| primary_button(ui, &label)).inner.clicked() {
                            outcome = Picked::Many(self.chosen());
                        }
                    }
                }
                if button(ui, "Cancel").clicked() {
                    outcome = Picked::Cancel;
                }
            });
        });

        // Enter picks the highlighted app, or (for a folder) ticks it. In
        // the name box it does nothing, so typing a name doesn't tick.
        if enter && clicked.is_none() && !name_focused {
            clicked = rows.get(self.highlight).copied();
        }
        if let Some(row) = clicked {
            if many {
                self.toggle(row);
            } else if let Row::App(i) = row {
                if let Some(app) = self.apps.as_ref().and_then(|a| a.get(i)) {
                    outcome = Picked::One(app.clone());
                }
            }
        }
        outcome
    }

    /// "Add files…": any files, each added to the folder as a shortcut.
    fn add_files(&mut self, ctx: &egui::Context) {
        let Some(paths) = rfd::FileDialog::new().set_title("Add files to the folder").pick_files() else { return };
        for p in paths {
            let path = p.to_string_lossy().into_owned();
            if self.files.iter().any(|(f, _)| f.path == path) {
                continue;
            }
            let name = folders::display_name(&p);
            let tex = icons::file_icon(&path, PICKER_ICON_PX).map(|pm| texture_of(ctx, &format!("file-{path}"), &pm));
            self.files.push((apps::App { name, path }, tex));
        }
    }
}

/// A pixmap as an egui texture.
fn texture_of(ctx: &egui::Context, name: &str, pm: &tiny_skia::Pixmap) -> egui::TextureHandle {
    let image = egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
    ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
}

/// A check box, ticked or not.
fn paint_tick_box(p: &egui::Painter, r: Rect, ticked: bool) {
    if ticked {
        p.rect_filled(r, 4, ACCENT);
        let pts = [pos2(r.left() + 3.5, r.center().y), pos2(r.left() + 6.8, r.bottom() - 4.0), pos2(r.right() - 3.5, r.top() + 4.0)];
        p.line_segment([pts[0], pts[1]], Stroke::new(2.0, ON_ACCENT));
        p.line_segment([pts[1], pts[2]], Stroke::new(2.0, ON_ACCENT));
    } else {
        p.rect_stroke(r, 4, Stroke::new(1.5, MUTED), StrokeKind::Inside);
    }
}

impl apps::App {
    /// A dock item for this app.
    fn dock_item(&self) -> DockItem {
        let mut item = DockItem::adopt(&self.path);
        item.name = self.name.clone();
        item
    }
}

/// Puts a shortcut to each of `list` in `dir`. Returns the new files' names,
/// in order, or what went wrong with the ones that failed.
fn add_all(dir: &std::path::Path, list: &[apps::App]) -> (Vec<String>, Vec<String>) {
    let mut added = Vec::new();
    let mut failed = Vec::new();
    for app in list {
        match shortcut::add_to_folder(dir, &app.path, &app.name) {
            Ok(file) => added.extend(file.file_name().map(|n| n.to_string_lossy().into_owned())),
            Err(err) => failed.push(format!("{}: {err}", app.name)),
        }
    }
    (added, failed)
}

/// The magnifying glass drawn in search boxes.
fn search_glyph(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    ui.painter().circle_stroke(r.center() - vec2(1.0, 1.0), 5.0, Stroke::new(1.6, MUTED));
    ui.painter().line_segment([r.center() + vec2(2.5, 2.5), r.center() + vec2(6.0, 6.0)], Stroke::new(1.6, MUTED));
}

impl SettingsApp {
    fn new(item: Option<usize>) -> Self {
        let config = config::load();
        let selected = item.filter(|&i| i < config.items.len());
        Self {
            saved: config.clone(),
            original: config.clone(),
            page: if selected.is_some() { Page::Items } else { Page::General },
            selected: selected.or(if config.items.is_empty() { None } else { Some(0) }),
            config,
            autostart: autostart::is_enabled(),
            portable: config::is_portable(),
            message: None,
            dirty_since: None,
            mtime: file_mtime(),
            last_file_check: Instant::now(),
            monitors: monitors::list()
                .iter()
                .enumerate()
                .map(|(i, m)| m.label(i + 1))
                .collect(),
            font_families: fonts::families(),
            search: String::new(),
            textures: HashMap::new(),
            list_drag: None,
            shot: None,
            shot_scroll: None,
            picker: AppPicker::default(),
            standalone: None,
            update_check: None,
            update_result: None,
            update_install: None,
            update_install_error: None,
        }
    }

    /// Starts a "Check now" on another thread; [Self::poll_update_check]
    /// picks up the answer.
    fn start_update_check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::check());
            ctx.request_repaint();
        });
        self.update_check = Some(rx);
        self.update_result = None;
    }

    /// Downloads and starts an update's installer on another thread.
    fn start_update_install(&mut self, ctx: &egui::Context, installer: update::Installer) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::install(&installer));
            ctx.request_repaint();
        });
        self.update_install = Some(rx);
        self.update_install_error = None;
    }

    fn poll_update_install(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.update_install else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("the download stopped unexpectedly".into()),
        };
        self.update_install = None;
        match result {
            // The installer is running and will replace this program; get
            // out of its way (pending changes are saved on close).
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(e) => self.update_install_error = Some(e),
        }
    }

    fn poll_update_check(&mut self) {
        if let Some(rx) = &self.update_check {
            match rx.try_recv() {
                Ok(result) => {
                    self.update_result = Some(result);
                    self.update_check = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.update_result = Some(Err("the check stopped unexpectedly".into()));
                    self.update_check = None;
                }
            }
        }
    }

    /// Picks up changes the dock made (drag-and-drop, right-click menu).
    fn reload_if_changed_on_disk(&mut self) {
        if self.dirty_since.is_some() || self.last_file_check.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_file_check = Instant::now();
        let mtime = file_mtime();
        if mtime != self.mtime {
            self.mtime = mtime;
            self.config = config::load();
            self.saved = self.config.clone();
            if self.selected.is_some_and(|i| i >= self.config.items.len()) {
                self.selected = None;
            }
        }
    }

    fn save_now(&mut self) {
        config::save(&self.config);
        self.saved = self.config.clone();
        self.mtime = file_mtime();
        self.dirty_since = None;
        self.message = if ipc::notify_dock_reload() {
            None
        } else {
            Some("Saved. The dock isn't running; changes apply when it starts.".into())
        };
    }

    fn save_if_dirty(&mut self, ctx: &egui::Context) {
        if self.config == self.saved {
            self.dirty_since = None;
            return;
        }
        let since = *self.dirty_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= SAVE_DELAY {
            self.save_now();
        } else {
            ctx.request_repaint_after(SAVE_DELAY);
        }
    }

    /// An item's icon as a texture, loaded once.
    fn texture(&mut self, ctx: &egui::Context, item: &DockItem) -> Option<egui::TextureHandle> {
        let square = self.config.settings.square_icons;
        let key = icons::cache_key(item, 64, 128, false, square);
        self.textures
            .entry(key.clone())
            .or_insert_with(|| {
                // Kept on disk too, so the window opens quickly next time.
                let icon = icons::from_disk(item, 64, 128, false, square).or_else(|| {
                    let icon = icons::for_item(item, 64, 128, square)?;
                    icons::to_disk(item, 64, 128, false, square, &icon);
                    Some(icon)
                })?;
                let pm = &icon.large;
                let image = egui::ColorImage::from_rgba_premultiplied(
                    [pm.width() as usize, pm.height() as usize],
                    pm.data(),
                );
                Some(ctx.load_texture(key, image, egui::TextureOptions::LINEAR))
            })
            .clone()
    }
}

impl SettingsApp {
    /// The whole window as the picker (`--add-app`, `--new-folder`). Once
    /// something is added, the window closes.
    fn standalone_picker(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut outcome = Picked::Nothing;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(CARD).inner_margin(Margin::same(18)))
            .show(ui, |ui| {
                if let Some(message) = &self.message {
                    ui.label(RichText::new(message).size(12.5).color(Color32::from_rgb(255, 140, 140)));
                    ui.add_space(6.0);
                }
                // Leaves room for the heading, fields and buttons.
                let room = if self.picker.purpose == Purpose::NewFolder { 250.0 } else { 180.0 };
                let list_height = (ui.available_height() - room).max(120.0);
                outcome = self.picker.body(ui, list_height);
            });
        if let Some((path, frames)) = self.shot.as_mut() {
            *frames += 1;
            if *frames == 120 {
                let path = path.clone();
                let done = ctx.clone();
                let callback = egui::ScreenshotCallback::new(move |image| {
                    if let Err(err) = save_png(&image, &path) {
                        eprintln!("could not save {}: {err}", path.display());
                    }
                    done.send_viewport_cmd(egui::ViewportCommand::Close);
                    done.request_repaint();
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            }
            ctx.request_repaint();
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            outcome = Picked::Cancel;
        }
        match outcome {
            Picked::Nothing => {}
            Picked::Cancel => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            picked => {
                let at = self.standalone.as_ref().and_then(|s| s.at).unwrap_or(usize::MAX);
                let purpose = self.picker.purpose.clone();
                let name = self.picker.folder_name.clone();
                match self.apply_pick(purpose, &name, picked, at) {
                    Ok(true) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Ok(false) => {}
                    Err(err) => self.message = Some(err),
                }
            }
        }
    }

    /// Adds what was picked: an app to the dock at `at`, a new folder there,
    /// or shortcuts to an existing folder. Ok(true) once something was
    /// added; Ok(false) if nothing was (a file dialog cancelled). An error
    /// says what couldn't be added; the rest still is.
    fn apply_pick(&mut self, purpose: Purpose, folder_name: &str, picked: Picked, at: usize) -> Result<bool, String> {
        let at = at.min(self.config.items.len());
        match (purpose, picked) {
            (Purpose::Dock, Picked::One(app)) => {
                self.config.items.insert(at, app.dock_item());
                self.selected = Some(at);
            }
            (Purpose::Dock, Picked::Browse) => {
                let Some(p) = rfd::FileDialog::new()
                    .add_filter("Programs and shortcuts", &["exe", "lnk", "url", "bat", "cmd"])
                    .add_filter("All files", &["*"])
                    .pick_file()
                else {
                    return Ok(false);
                };
                self.config.items.insert(at, DockItem::adopt(&p.to_string_lossy()));
                self.selected = Some(at);
            }
            (Purpose::NewFolder, Picked::Many(list)) => {
                let name = folder_name.trim();
                let name = if name.is_empty() { "New Folder" } else { name };
                let dir = folders::create(name).map_err(|e| format!("Couldn't make the folder: {e}"))?;
                let (added, failed) = add_all(&dir, &list);
                let mut item = DockItem::from_path(&dir.to_string_lossy());
                item.kind = ItemKind::Folder;
                item.name = name.to_string();
                // Shown in the order they were picked.
                item.order = added;
                self.config.items.insert(at, item);
                self.selected = Some(at);
                if self.standalone.is_some() {
                    self.save_now();
                }
                if !failed.is_empty() {
                    return Err(format!("The folder was made, but some couldn't be added: {}", failed.join("; ")));
                }
                return Ok(true);
            }
            (Purpose::Folder(dir), Picked::Many(list)) => {
                let (added, failed) = add_all(&dir, &list);
                // A folder arranged by hand keeps the new ones at its end.
                let path = dir.to_string_lossy().to_lowercase();
                if let Some(item) = self
                    .config
                    .items
                    .iter_mut()
                    .find(|i| config::expand_env(&i.path).to_lowercase() == path && !i.order.is_empty())
                {
                    item.order.extend(added);
                }
                // The dock redraws the folder's icon with what's in it now.
                if self.config == self.saved {
                    ipc::notify_dock_reload();
                } else if self.standalone.is_some() {
                    self.save_now();
                }
                if !failed.is_empty() {
                    return Err(format!("Some couldn't be added: {}", failed.join("; ")));
                }
                return Ok(true);
            }
            _ => return Ok(false),
        }
        if self.standalone.is_some() {
            self.save_now();
        }
        Ok(true)
    }
}

impl eframe::App for SettingsApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.reload_if_changed_on_disk();
        let ctx = ui.ctx().clone();
        if self.standalone.is_some() {
            self.standalone_picker(ui);
            return;
        }
        // Closing with the window's X keeps the changes, like Done.
        if ctx.input(|i| i.viewport().close_requested()) && self.config != self.saved {
            self.save_now();
        }

        egui::Panel::bottom("footer")
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(20, 12)))
            .show_separator_line(true)
            .show(ui, |ui| self.footer(ui));

        egui::Panel::left("pages")
            .exact_size(232.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(12, 16)))
            .show(ui, |ui| self.sidebar(ui));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG))
            .show(ui, |ui| {
                let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = self.shot_scroll {
                    area = area.vertical_scroll_offset(y);
                }
                area.show(ui, |ui| {
                    egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 24, bottom: 32 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.header(ui);
                        match self.page {
                            Page::Items => self.items(ui),
                            Page::Appearance => self.appearance(ui),
                            Page::Animation => self.animation(ui),
                            Page::Placement => self.placement(ui),
                            Page::General => self.general(ui),
                            Page::About => self.about(ui),
                        }
                    });
                });
            });

        if let Some((path, frames)) = self.shot.as_mut() {
            *frames += 1;
            if *frames == 120 {
                let path = path.clone();
                let done = ctx.clone();
                let callback = egui::ScreenshotCallback::new(move |image| {
                    if let Err(err) = save_png(&image, &path) {
                        eprintln!("could not save {}: {err}", path.display());
                    }
                    done.send_viewport_cmd(egui::ViewportCommand::Close);
                    done.request_repaint();
                });
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(callback));
            } else if *frames > 400 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            // Keep drawing even though the window isn't focused.
            ctx.request_repaint();
            return;
        }
        self.save_if_dirty(&ctx);
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

// ---- style --------------------------------------------------------------------

fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// A dark, Windows 11-like look, in Segoe UI when it's installed.
fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
    let load = |file: &str| std::fs::read(format!(r"{dir}\Fonts\{file}")).ok();
    if let Some(regular) = load("segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".into(), std::sync::Arc::new(egui::FontData::from_owned(regular)));
        if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
            list.insert(0, "segoe".into());
        }
    }
    let mut bold_list = Vec::new();
    if let Some(bold) = load("seguisb.ttf") {
        fonts
            .font_data
            .insert("segoe-semibold".into(), std::sync::Arc::new(egui::FontData::from_owned(bold)));
        bold_list.push("segoe-semibold".to_string());
    }
    bold_list.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(semibold(), bold_list);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = CARD;
    v.selection.bg_fill = ACCENT_DEEP;
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.slider_trailing_fill = true;
    v.hyperlink_color = ACCENT;
    let radius = CornerRadius::same(8);
    for (w, fill, stroke) in [
        (&mut v.widgets.noninteractive, CARD, DIVIDER),
        (&mut v.widgets.inactive, FIELD, BORDER),
        (&mut v.widgets.hovered, Color32::from_rgb(32, 36, 43), Color32::from_rgb(70, 78, 90)),
        (&mut v.widgets.active, Color32::from_rgb(36, 41, 49), ACCENT),
        (&mut v.widgets.open, FIELD, ACCENT),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0, stroke);
        w.corner_radius = radius;
        w.fg_stroke = Stroke::new(1.0, TEXT);
    }
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    // The slider's knob and filled part use these.
    v.widgets.inactive.bg_fill = ACCENT;
    v.widgets.hovered.bg_fill = Color32::from_rgb(160, 214, 255);
    v.widgets.active.bg_fill = Color32::from_rgb(180, 224, 255);
    ctx.set_visuals(v);
    ctx.global_style_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.slider_width = 200.0;
        style.spacing.combo_width = 240.0;
        use egui::TextStyle;
        style.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(TextStyle::Heading, FontId::new(26.0, semibold()));
    });
}

fn rgba(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

fn faded(c: Color32, alpha: f32) -> Color32 {
    c.gamma_multiply(alpha.clamp(0.0, 1.0))
}

// ---- building blocks -----------------------------------------------------------

fn section_title(ui: &mut Ui, title: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(title).size(13.0).family(semibold()).color(SUBTLE));
    ui.add_space(2.0);
}

/// Rows of settings in one rounded card, with lines between them.
struct Rows<'a> {
    ui: &'a mut Ui,
    count: usize,
}

impl Rows<'_> {
    /// A setting: its name and an optional line about it on the left, the
    /// control (`control_w` wide) on the right.
    fn row(
        &mut self,
        title: &str,
        hint: Option<&str>,
        enabled: bool,
        control_w: f32,
        control: impl FnOnce(&mut Ui),
    ) {
        let ui = &mut *self.ui;
        if self.count > 0 {
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, DIVIDER));
        }
        self.count += 1;
        egui::Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
            // Measure the words first, so the row's height is known and the
            // words and the control can both be centred in it.
            const CONTROL_H: f32 = 36.0;
            let width = ui.available_width();
            let text_w = (width - control_w - 16.0).max(120.0);
            let alpha = if enabled { 1.0 } else { 0.4 };
            let title_g = ui.painter().layout(title.to_string(), FontId::proportional(14.0), faded(TEXT, alpha), text_w);
            let hint_g = hint.map(|h| ui.painter().layout(h.to_string(), FontId::proportional(12.0), faded(MUTED, alpha), text_w));
            let text_h = title_g.size().y + hint_g.as_ref().map_or(0.0, |g| 2.0 + g.size().y);
            let row_h = text_h.max(CONTROL_H);
            let (row, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
            let text_top = row.top() + (row_h - text_h) / 2.0;
            let title_h = title_g.size().y;
            ui.painter().galley(pos2(row.left(), text_top), title_g, TEXT);
            if let Some(g) = hint_g {
                ui.painter().galley(pos2(row.left(), text_top + title_h + 2.0), g, MUTED);
            }
            let control_rect = Rect::from_min_size(
                pos2(row.right() - control_w, row.top() + (row_h - CONTROL_H) / 2.0),
                vec2(control_w, CONTROL_H),
            );
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(control_rect).layout(Layout::right_to_left(Align::Center)),
                |ui| {
                    if !enabled {
                        ui.disable();
                    }
                    control(ui);
                },
            );
        });
    }

    /// A free-form row (anything that isn't name + control).
    fn custom(&mut self, add: impl FnOnce(&mut Ui)) {
        let ui = &mut *self.ui;
        if self.count > 0 {
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, DIVIDER));
        }
        self.count += 1;
        egui::Frame::new().inner_margin(Margin::symmetric(18, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    }
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Rows)) {
    egui::Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut rows = Rows { ui, count: 0 };
            add(&mut rows);
        });
}

/// An on/off switch.
fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.12);
    let enabled = ui.is_enabled();
    let alpha = if enabled { 1.0 } else { 0.4 };
    let track = if *on { ACCENT } else { FIELD };
    let edge = if *on { ACCENT } else if response.hovered() { SUBTLE } else { Color32::from_rgb(90, 96, 107) };
    let p = ui.painter();
    p.rect_filled(rect, 12, faded(track, alpha));
    p.rect_stroke(rect, 12, Stroke::new(1.0, faded(edge, alpha)), StrokeKind::Inside);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    let knob = if *on { ON_ACCENT } else { SUBTLE };
    p.circle_filled(pos2(x, rect.center().y), if response.hovered() { 8.5 } else { 8.0 }, faded(knob, alpha));
    response
}

/// A slider with its value (and unit) to the right. Call inside a row's
/// right-to-left control area.
fn slider<T: egui::emath::Numeric + std::fmt::Display>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    unit: &str,
) {
    let text = match unit {
        "%" => format!("{value}%"),
        "" => format!("{value}"),
        unit => format!("{value} {unit}"),
    };
    ui.add_sized([62.0, 20.0], egui::Label::new(RichText::new(text).size(13.0).color(SUBTLE)));
    rail_slider(ui, value, range, 0.0, SLIDER_W - 74.0);
}

/// A slider drawn in the window's colours: a dark track, the accent up to
/// the knob, and a light knob. Drag or click it, or use the arrow keys.
/// `step` 0 means whole numbers for integers and smooth for decimals.
fn rail_slider<T: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
    step: f64,
    width: f32,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 24.0), sense);
    let (lo, hi) = (range.start().to_f64(), range.end().to_f64());
    let step = if step > 0.0 { step } else if T::INTEGRAL { 1.0 } else { 0.0 };
    let snap = |v: f64| {
        let v = if step > 0.0 { lo + ((v - lo) / step).round() * step } else { v };
        v.clamp(lo.min(hi), hi.max(lo))
    };
    let rail = Rect::from_center_size(rect.center(), vec2(width - 18.0, 4.0));
    let set = |value: &mut T, v: f64, response: &mut egui::Response| {
        let new = T::from_f64(snap(v));
        if new != *value {
            *value = new;
            response.mark_changed();
        }
    };
    if let Some(pos) = response.interact_pointer_pos() {
        let t = ((pos.x - rail.left()) / rail.width()).clamp(0.0, 1.0) as f64;
        set(value, lo + t * (hi - lo), &mut response);
        response.request_focus();
    }
    if response.has_focus() {
        let nudge = if step > 0.0 { step } else { (hi - lo) / 100.0 };
        let (left, right) = ui.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp),
            )
        });
        let now = value.to_f64();
        if left {
            set(value, now - nudge, &mut response);
        }
        if right {
            set(value, now + nudge, &mut response);
        }
    }
    let t = if hi > lo { ((value.to_f64() - lo) / (hi - lo)).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let x = rail.left() + t * rail.width();
    let alpha = if enabled { 1.0 } else { 0.4 };
    let p = ui.painter();
    p.rect_filled(rail, 2, faded(Color32::from_rgb(58, 63, 73), alpha));
    p.rect_filled(Rect::from_min_max(rail.min, pos2(x, rail.max.y)), 2, faded(ACCENT, alpha));
    let hot = enabled && (response.hovered() || response.dragged() || response.has_focus());
    let r = if hot { 9.0 } else { 8.0 };
    p.circle_filled(pos2(x, rail.center().y), r, faded(Color32::from_rgb(228, 242, 255), alpha));
    p.circle_stroke(pos2(x, rail.center().y), r, Stroke::new(if hot { 3.0 } else { 2.0 }, faded(ACCENT, alpha)));
    if response.has_focus() {
        p.circle_stroke(pos2(x, rail.center().y), r + 3.0, Stroke::new(1.0, faded(ACCENT, 0.6)));
    }
    response
}

fn text_w(ui: &Ui, text: &str, size: f32) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(size), TEXT)
        .size()
        .x
}

/// Width a segmented control needs for these labels.
fn segmented_w<T>(ui: &Ui, options: &[(T, &str)]) -> f32 {
    options.iter().map(|(_, l)| text_w(ui, l, 13.0) + 28.0).sum::<f32>() + 8.0
}

/// A row of buttons where exactly one is picked.
fn segmented<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let widths: Vec<f32> = options.iter().map(|(_, l)| text_w(ui, l, 13.0) + 28.0).collect();
    let total = widths.iter().sum::<f32>() + 8.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 36.0), Sense::hover());
    let enabled = ui.is_enabled();
    let alpha = if enabled { 1.0 } else { 0.45 };
    ui.painter().rect_filled(rect, 8, FIELD);
    ui.painter().rect_stroke(rect, 8, Stroke::new(1.0, faded(BORDER, alpha)), StrokeKind::Inside);
    let mut x = rect.left() + 4.0;
    let mut changed = false;
    for (i, ((option, label), w)) in options.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(*w, rect.height() - 8.0));
        x += w;
        let response = ui.interact(r, ui.scope_id().with(("seg", i, label)), Sense::click());
        if response.clicked() && *value != *option {
            *value = *option;
            changed = true;
        }
        let picked = *value == *option;
        if picked {
            ui.painter().rect_filled(r, 6, faded(SEG_PICKED, alpha));
        } else if response.hovered() && enabled {
            ui.painter().rect_filled(r, 6, Color32::from_rgb(30, 33, 40));
        }
        let color = if picked { TEXT } else { MUTED };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *label, FontId::proportional(13.0), faded(color, alpha));
    }
    changed
}

/// A picture card that can be picked: draws its frame and returns where to
/// draw the picture, the label's spot, and whether it was clicked.
fn picker_card(ui: &mut Ui, rect: Rect, id: Id, picked: bool) -> (egui::Response, bool) {
    let response = ui.interact(rect, id, Sense::click());
    let fill = if picked { PICKED } else if response.hovered() { Color32::from_rgb(33, 37, 44) } else { CARD };
    let edge = if picked { ACCENT } else { BORDER };
    ui.painter().rect_filled(rect, 10, fill);
    ui.painter().rect_stroke(rect, 10, Stroke::new(1.0, edge), StrokeKind::Inside);
    let clicked = response.clicked();
    (response, clicked)
}

/// Lays out `n` equal cards per line, `height` tall, and calls `draw` for each.
fn card_grid(ui: &mut Ui, count: usize, per_line: usize, height: f32, mut draw: impl FnMut(&mut Ui, usize, Rect)) {
    let gap = 10.0;
    let w = (ui.available_width() - gap * (per_line as f32 - 1.0)) / per_line as f32;
    let lines = count.div_ceil(per_line);
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), lines as f32 * (height + gap) - gap), Sense::hover());
    for i in 0..count {
        let (col, line) = (i % per_line, i / per_line);
        let r = Rect::from_min_size(
            pos2(area.left() + col as f32 * (w + gap), area.top() + line as f32 * (height + gap)),
            vec2(w, height),
        );
        draw(ui, i, r);
    }
}

/// "Folders open as" with the Grid / List / Fan switch, right to left as
/// it sits at the end of the Items toolbar.
fn folder_view_choice(ui: &mut Ui, view: &mut FolderView) {
    let views = [(FolderView::Grid, "Grid"), (FolderView::List, "List"), (FolderView::Fan, "Fan")];
    if ui.layout().main_dir() == egui::Direction::RightToLeft {
        segmented(ui, view, &views);
        ui.label(RichText::new("Folders open as").size(13.0).color(MUTED));
    } else {
        ui.label(RichText::new("Folders open as").size(13.0).color(MUTED));
        segmented(ui, view, &views);
    }
}

fn button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).color(TEXT))
            .fill(FIELD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .min_size(vec2(0.0, 34.0)),
    )
}

/// Opens a web page in the default browser.
fn open_url(url: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
}

/// A coffee cup with a handle, `size` points tall, centred on `c`. (Segoe UI
/// has no cup glyph.)
fn paint_cup(p: &egui::Painter, c: Pos2, size: f32, color: Color32) {
    let w = size * 0.62;
    let h = size * 0.6;
    let body = Rect::from_min_size(pos2(c.x - size * 0.42, c.y - h * 0.35), vec2(w, h));
    let round = (size * 0.18) as u8;
    p.rect_filled(body, CornerRadius { nw: 1, ne: 1, sw: round, se: round }, color);
    p.circle_stroke(pos2(body.right() + size * 0.02, body.top() + h * 0.4), size * 0.16, Stroke::new(size * 0.1, color));
    // Two wisps of steam.
    for dx in [0.3, 0.62] {
        let x = body.left() + w * dx;
        p.line_segment([pos2(x, body.top() - size * 0.08), pos2(x, body.top() - size * 0.3)], Stroke::new(size * 0.08, color));
    }
}

/// The Ko-fi button: Ko-fi's coral with a cup, so it's recognised at a glance.
fn kofi_button(ui: &mut Ui) -> egui::Response {
    let text = "Support on Ko-fi";
    let galley = ui.painter().layout_no_wrap(text.into(), FontId::new(13.0, semibold()), Color32::WHITE);
    let size = vec2(12.0 + 16.0 + 6.0 + galley.size().x + 12.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if response.hovered() { lerp_colour(KOFI, Color32::WHITE, 0.12) } else { KOFI };
    let p = ui.painter();
    p.rect_filled(rect, 8, fill);
    paint_cup(p, pos2(rect.left() + 20.0, rect.center().y + 1.0), 16.0, Color32::WHITE);
    p.galley(pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn primary_button(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(13.0).family(semibold()).color(ON_ACCENT))
            .fill(ACCENT)
            .stroke(Stroke::new(1.0, ACCENT))
            .corner_radius(8)
            .min_size(vec2(0.0, 36.0)),
    )
}

/// A small caption above a text field.
fn field_label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(MUTED));
}

fn combo<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    options: &[T],
    width: f32,
    label: impl Fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(label(*value))
        .width(width)
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, label(option));
            }
        });
}

/// A shelf-shaped gradient (far colour at the top, near at the bottom) with
/// rounded corners and a rim, like the dock's own shelf.
fn paint_shelf(p: &egui::Painter, rect: Rect, radius: f32, far: Color32, near: Color32, rim: Color32, rim_w: f32) {
    let radius = radius.min(rect.height() / 2.0).min(rect.width() / 2.0).max(0.0);
    let mut pts: Vec<Pos2> = Vec::new();
    let corners = [
        (rect.right() - radius, rect.top() + radius, -PI / 2.0),
        (rect.right() - radius, rect.bottom() - radius, 0.0),
        (rect.left() + radius, rect.bottom() - radius, PI / 2.0),
        (rect.left() + radius, rect.top() + radius, PI),
    ];
    for (cx, cy, start) in corners {
        for k in 0..=6 {
            let a = start + (k as f32 / 6.0) * (PI / 2.0);
            pts.push(pos2(cx + a.cos() * radius, cy + a.sin() * radius));
        }
    }
    let colour_at = |y: f32| {
        let t = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        lerp_colour(far, near, t)
    };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), colour_at(rect.center().y));
    for &p in &pts {
        mesh.colored_vertex(p, colour_at(p.y));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(egui::Shape::mesh(mesh));
    if rim_w > 0.0 && rim.a() > 0 {
        p.rect_stroke(rect, radius.round().min(255.0) as u8, Stroke::new(rim_w, rim), StrokeKind::Inside);
    }
}

fn lerp_colour(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// How the launch effect moves an icon `t` of the way through (0..1):
/// (lift in icon sizes, scale, flash strength). Same shapes as the dock.
fn launch_motion(style: ClickStyle, t: f32) -> (f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    match style {
        ClickStyle::Bounce => (0.5 * (1.0 - t) * (t * 2.0 * PI).sin().abs(), 1.0, 0.0),
        ClickStyle::Pulse => (0.0, 1.0 + 0.22 * (t * PI).sin(), 0.0),
        ClickStyle::Flash => (0.0, 1.0, 1.0 - t),
        ClickStyle::None => (0.0, 1.0, 0.0),
    }
}

/// Draws an icon (or a stand-in) at `rect`.
fn paint_icon(p: &egui::Painter, rect: Rect, tex: Option<&egui::TextureHandle>, name: &str, opacity: f32) {
    match tex {
        Some(tex) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(tex.id(), rect, uv, Color32::WHITE.gamma_multiply(opacity));
        }
        None => {
            let r = (rect.width() * 0.22).round().clamp(0.0, 255.0) as u8;
            p.rect_filled(rect, r, faded(Color32::from_rgb(80, 92, 110), opacity));
            let letter = name.chars().next().unwrap_or('?').to_uppercase().to_string();
            p.text(rect.center(), Align2::CENTER_CENTER, letter, FontId::new(rect.height() * 0.45, semibold()), faded(TEXT, opacity));
        }
    }
}

/// A soft round light, for the hover glow and the flash.
fn paint_glow(p: &egui::Painter, centre: Pos2, radius: f32, c: Color32, strength: f32) {
    for k in (1..=8).rev() {
        let f = k as f32 / 8.0;
        p.circle_filled(centre, radius * f, faded(c, strength * 0.16 * (1.0 - f * 0.6)));
    }
}

// ---- frame parts ----------------------------------------------------------------

impl SettingsApp {
    fn sidebar(&mut self, ui: &mut Ui) {
        // Search box.
        egui::Frame::new()
            .fill(Color32::from_rgb(27, 30, 36))
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    search_glyph(ui);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search).align(Align2::LEFT_CENTER)
                            .hint_text("Find a setting")
                            .frame(egui::Frame::NONE)
                            .desired_width(f32::INFINITY),
                    );
                });
            });
        ui.add_space(10.0);

        let query = self.search.trim().to_lowercase();
        if !query.is_empty() {
            let hits: Vec<_> = SEARCH.iter().filter(|(name, _)| name.to_lowercase().contains(&query)).collect();
            if hits.is_empty() {
                ui.label(RichText::new("No settings match").size(12.0).color(MUTED));
            }
            for (name, page) in hits.into_iter().take(8) {
                let r = ui.add(
                    egui::Button::new(
                        RichText::new(format!("{name}\n{}", page.label())).size(13.0).color(TEXT),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .corner_radius(8)
                    .min_size(vec2(ui.available_width(), 40.0)),
                );
                if r.clicked() {
                    self.page = *page;
                    self.search.clear();
                }
            }
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
        }

        for page in Page::ALL {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
            let picked = self.page == page;
            let p = ui.painter();
            if picked {
                p.rect_filled(rect, 8, NAV_PICKED);
                p.rect_filled(
                    Rect::from_min_size(pos2(rect.left(), rect.top() + 12.0), vec2(3.0, rect.height() - 24.0)),
                    2,
                    ACCENT,
                );
            } else if response.hovered() {
                p.rect_filled(rect, 8, Color32::from_rgb(25, 28, 33));
            }
            let color = if picked { Color32::WHITE } else { Color32::from_rgb(182, 188, 198) };
            let icon = Rect::from_center_size(pos2(rect.left() + 24.0, rect.center().y), vec2(18.0, 18.0));
            nav_icon(p, page, icon, color);
            p.text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, page.label(), FontId::proportional(14.0), color);
            if response.clicked() {
                self.page = page;
            }
            ui.add_space(2.0);
        }

        // A quiet support link pinned to the bottom of the sidebar.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
            let hovered = response.hovered();
            let p = ui.painter();
            if hovered {
                p.rect_filled(rect, 8, Color32::from_rgb(25, 28, 33));
            }
            let color = if hovered { TEXT } else { MUTED };
            paint_cup(p, pos2(rect.left() + 24.0, rect.center().y + 1.0), 16.0, KOFI);
            p.text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, "Support DriftDock", FontId::proportional(13.0), color);
            let response = response.on_hover_text("Opens DriftDock's Ko-fi page").on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                open_url(KOFI_URL);
            }
        });
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(self.page.label()).size(26.0).family(semibold()).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("Changes apply to the dock as you make them").size(12.0).color(MUTED));
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, GOOD);
            });
        });
        ui.label(RichText::new(self.page.hint()).size(13.0).color(MUTED));
        ui.add_space(8.0);
    }

    fn footer(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let reset = ui.add(
                egui::Button::new(RichText::new("Reset to defaults").size(13.0).color(SUBTLE))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(8)
                    .min_size(vec2(0.0, 36.0)),
            );
            if reset.clicked() {
                let yes = rfd::MessageDialog::new()
                    .set_title("Reset to defaults")
                    .set_description("Reset DriftDock to its default settings?\nThis doesn't change your items.")
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show()
                    == rfd::MessageDialogResult::Yes;
                if yes {
                    self.config.settings = Settings::default();
                }
            }
            if let Some(m) = &self.message {
                ui.label(RichText::new(m).size(12.0).color(MUTED));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(ui, "     Done     ").clicked() {
                    if self.config != self.saved {
                        self.save_now();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let changed = self.config != self.original;
                let undo = ui.add_enabled(
                    changed,
                    egui::Button::new(RichText::new("Undo changes").size(13.0).color(TEXT))
                        .fill(CARD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(8)
                        .min_size(vec2(0.0, 36.0)),
                );
                if undo.on_hover_text("Put everything back the way it was when this window opened").clicked() {
                    self.config = self.original.clone();
                    self.save_now();
                }
            });
        });
    }
}

/// Outline pictures for the sidebar.
fn nav_icon(p: &egui::Painter, page: Page, r: Rect, c: Color32) {
    let s = Stroke::new(1.6, c);
    let at = |x: f32, y: f32| pos2(r.left() + x / 24.0 * r.width(), r.top() + y / 24.0 * r.height());
    let sz = |v: f32| v / 24.0 * r.width();
    match page {
        Page::Items => {
            for y in [6.0, 12.0, 18.0] {
                p.rect_stroke(Rect::from_center_size(at(5.0, y), vec2(sz(3.0), sz(3.0))), 1, s, StrokeKind::Middle);
                p.line_segment([at(9.0, y), at(20.0, y)], s);
            }
        }
        Page::Appearance => {
            p.circle_stroke(at(12.0, 12.0), sz(8.5), s);
            for (x, y) in [(8.0, 11.0), (10.5, 7.0), (15.0, 7.5)] {
                p.circle_filled(at(x, y), sz(1.3), c);
            }
            p.circle_filled(at(15.5, 15.0), sz(2.2), c);
        }
        Page::Animation => {
            let star = |cx: f32, cy: f32, big: f32, small: f32| {
                vec![
                    at(cx, cy - big),
                    at(cx + small, cy - small),
                    at(cx + big, cy),
                    at(cx + small, cy + small),
                    at(cx, cy + big),
                    at(cx - small, cy + small),
                    at(cx - big, cy),
                    at(cx - small, cy - small),
                ]
            };
            p.add(egui::Shape::closed_line(star(11.0, 10.0, 7.0, 1.8), s));
            p.add(egui::Shape::closed_line(star(18.5, 18.5, 3.2, 0.9), s));
        }
        Page::Placement => {
            p.rect_stroke(Rect::from_min_max(at(3.0, 4.0), at(21.0, 17.0)), 2, s, StrokeKind::Middle);
            p.line_segment([at(8.0, 21.0), at(16.0, 21.0)], s);
            p.line_segment([at(12.0, 17.0), at(12.0, 21.0)], s);
            p.line_segment([at(7.0, 14.0), at(17.0, 14.0)], Stroke::new(2.2, c));
        }
        Page::General => {
            p.line_segment([at(4.0, 7.0), at(14.0, 7.0)], s);
            p.line_segment([at(18.0, 7.0), at(20.0, 7.0)], s);
            p.line_segment([at(4.0, 17.0), at(8.0, 17.0)], s);
            p.line_segment([at(12.0, 17.0), at(20.0, 17.0)], s);
            p.circle_stroke(at(16.0, 7.0), sz(2.0), s);
            p.circle_stroke(at(10.0, 17.0), sz(2.0), s);
        }
        Page::About => {
            p.circle_stroke(at(12.0, 12.0), sz(9.0), s);
            p.line_segment([at(12.0, 11.0), at(12.0, 17.0)], s);
            p.circle_filled(at(12.0, 7.6), sz(1.2), c);
        }
    }
}

// ---- previews ---------------------------------------------------------------------

impl SettingsApp {
    /// A small dock where the middle icon plays the launch effect on a loop.
    fn launch_preview(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 136.0), Sense::hover());
        let picks: Vec<DockItem> = self.config.items.iter().filter(|i| !i.is_separator()).take(5).cloned().collect();
        let textures: Vec<_> = picks.iter().map(|it| self.texture(&ctx, it)).collect();
        let style = self.config.settings.click_style;
        let th = self.config.theme();
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 10, WALLPAPER);
        p.rect_stroke(rect, 10, Stroke::new(1.0, WALLPAPER_EDGE), StrokeKind::Inside);
        let caption = match style {
            ClickStyle::Bounce => "Preview · Bounce",
            ClickStyle::Pulse => "Preview · Pulse",
            ClickStyle::Flash => "Preview · Flash",
            ClickStyle::None => "Preview · icons stay still when clicked",
        };
        p.text(rect.left_top() + vec2(12.0, 10.0), Align2::LEFT_TOP, caption.to_uppercase(), FontId::new(11.0, semibold()), Color32::from_rgb(185, 215, 218));

        let n = picks.len().max(1);
        let size = 44.0;
        let gap = 8.0;
        let total = n as f32 * size + (n - 1) as f32 * gap;
        let left = rect.center().x - total / 2.0;
        let bottom = rect.bottom() - 18.0;
        let shelf = Rect::from_min_max(pos2(left - 12.0, bottom - 30.0), pos2(left + total + 12.0, bottom + 4.0));
        paint_shelf(&p, shelf, th.radius * size, rgba(th.shelf_far), rgba(th.shelf_near), rgba(th.border), th.border_width);

        // Play over 0.9 s, then rest, then again.
        let period = 1.6;
        let t = (ctx.input(|i| i.time) % period) as f32 / 0.9;
        let middle = n / 2;
        for (i, item) in picks.iter().enumerate() {
            let (bounce, pulse, flash) = if i == middle && t < 1.0 { launch_motion(style, t) } else { (0.0, 1.0, 0.0) };
            let drawn = size * pulse;
            let x = left + i as f32 * (size + gap);
            let r = Rect::from_center_size(pos2(x + size / 2.0, bottom - 6.0 - size / 2.0 - bounce * size), vec2(drawn, drawn));
            paint_icon(&p, r, textures[i].as_ref(), &item.name, 1.0);
            if flash > 0.0 {
                paint_glow(&p, r.center(), r.width() * 0.8, Color32::WHITE, flash);
            }
            if i == middle && style != ClickStyle::None {
                p.circle_filled(pos2(r.center().x, bottom - 2.0), 2.0, rgba(th.indicator));
            }
        }
        if style != ClickStyle::None {
            ctx.request_repaint();
        }
    }
}

// ---- pages ------------------------------------------------------------------------

impl SettingsApp {
    fn items(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let at = self.selected.map_or(self.config.items.len(), |i| (i + 1).min(self.config.items.len()));
        let mut added = None;
        // In a narrow window the folder view choice goes on its own line
        // below the buttons rather than running into them.
        let buttons: f32 = ["+  Add app", "New folder", "Separator", "More…"]
            .iter()
            .map(|label| text_w(ui, label, 13.0) + 24.0 + ui.spacing().item_spacing.x)
            .sum();
        let choice = text_w(ui, "Folders open as", 13.0) + 200.0;
        let narrow = ui.available_width() < buttons + choice;
        ui.horizontal_wrapped(|ui| {
            // Files are added from the picker's "Browse for a file…".
            if primary_button(ui, "+  Add app").clicked() {
                self.picker.open(&ctx, Purpose::Dock);
            }
            if button(ui, "New folder").clicked() {
                self.picker.open(&ctx, Purpose::NewFolder);
            }
            if button(ui, "Separator").clicked() {
                added = Some(DockItem::separator());
            }
            ui.menu_button(RichText::new("More…").size(13.0).color(TEXT), |ui| {
                // A folder from elsewhere (Downloads, Documents…), shown as it is.
                if ui.button("Link existing folder…").clicked() {
                    ui.close();
                    if let Some(p) = rfd::FileDialog::new().set_title("Link a folder to the dock").pick_folder() {
                        added = Some(DockItem::adopt(&p.to_string_lossy()));
                    }
                }
                for kind in [ItemKind::RecycleBin, ItemKind::Settings, ItemKind::Quit] {
                    if ui.button(kind.label()).clicked() {
                        added = Some(DockItem::special(kind));
                        ui.close();
                    }
                }
            });
            if !narrow {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    folder_view_choice(ui, &mut self.config.settings.folder_view);
                });
            }
        });
        if narrow {
            ui.add_space(8.0);
            ui.horizontal(|ui| folder_view_choice(ui, &mut self.config.settings.folder_view));
        }
        if self.picker.open {
            let picked = self.picker.show(&ctx);
            if !matches!(picked, Picked::Nothing | Picked::Cancel) {
                let purpose = self.picker.purpose.clone();
                let name = self.picker.folder_name.clone();
                self.message = self.apply_pick(purpose, &name, picked, at).err();
            }
        }
        if let Some(item) = added {
            self.config.items.insert(at, item);
            self.selected = Some(at);
        }
        ui.add_space(12.0);

        let gap = 16.0;
        let list_w = ((ui.available_width() - gap) * 0.46).max(260.0);
        let edit_w = ui.available_width() - gap - list_w;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(list_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(list_w);
                self.item_list(ui, &ctx);
            });
            ui.add_space(gap);
            ui.allocate_ui_with_layout(vec2(edit_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(edit_w);
                self.item_editor(ui, &ctx);
            });
        });
    }

    /// The items, in dock order. Click to edit one; drag to move it.
    fn item_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let items = self.config.items.clone();
        let textures: Vec<_> = items.iter().map(|it| if it.is_separator() { None } else { self.texture(ctx, it) }).collect();
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                if items.is_empty() {
                    ui.add_space(12.0);
                    ui.label(RichText::new("The dock is empty. Add something, or drag files onto the dock.").size(13.0).color(MUTED));
                    ui.add_space(12.0);
                    return;
                }
                let mut rects = Vec::new();
                let mut drop_to = None;
                for (i, item) in items.iter().enumerate() {
                    let h = if item.is_separator() { 30.0 } else { 46.0 };
                    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
                    rects.push(rect);
                    if response.clicked() {
                        self.selected = Some(i);
                    }
                    if response.drag_started() {
                        self.list_drag = Some(i);
                        self.selected = Some(i);
                    }
                    if response.drag_stopped() {
                        drop_to = Some(i);
                    }
                    let picked = self.selected == Some(i);
                    let dragging = self.list_drag == Some(i);
                    let p = ui.painter();
                    if picked {
                        p.rect_filled(rect, 8, Color32::from_rgb(38, 48, 61));
                    } else if response.hovered() {
                        p.rect_filled(rect, 8, Color32::from_rgb(33, 37, 44));
                    }
                    let alpha = if dragging { 0.4 } else { 1.0 };
                    if item.is_separator() {
                        let y = rect.center().y;
                        let label = p.layout_no_wrap("SEPARATOR".into(), FontId::new(10.5, semibold()), FAINT);
                        let lw = label.size().x;
                        p.hline(rect.left() + 14.0..=rect.center().x - lw / 2.0 - 8.0, y, Stroke::new(1.0, faded(Color32::from_rgb(47, 51, 59), alpha)));
                        p.hline(rect.center().x + lw / 2.0 + 8.0..=rect.right() - 14.0, y, Stroke::new(1.0, faded(Color32::from_rgb(47, 51, 59), alpha)));
                        p.text(rect.center(), Align2::CENTER_CENTER, "SEPARATOR", FontId::new(10.5, semibold()), faded(FAINT, alpha));
                        continue;
                    }
                    // Grip, icon, name, kind.
                    for (dx, dy) in [(0.0, -5.0), (0.0, 0.0), (0.0, 5.0), (5.0, -5.0), (5.0, 0.0), (5.0, 5.0)] {
                        p.circle_filled(pos2(rect.left() + 12.0 + dx, rect.center().y + dy), 1.2, faded(FAINT, alpha));
                    }
                    let icon = Rect::from_center_size(pos2(rect.left() + 42.0, rect.center().y), vec2(28.0, 28.0));
                    paint_icon(p, icon, textures[i].as_ref(), &item.name, alpha);
                    let kind = match item.kind {
                        ItemKind::App => "App".to_string(),
                        ItemKind::Folder => format!("Folder · {}", item.view.unwrap_or(self.config.settings.folder_view).label()),
                        kind => kind.label().to_string(),
                    };
                    let kind_g = p.layout_no_wrap(kind.clone(), FontId::proportional(12.0), MUTED);
                    let name_room = rect.width() - 66.0 - kind_g.size().x - 20.0;
                    let mut name = item.name.clone();
                    while text_w(ui, &name, 14.0) > name_room && name.chars().count() > 3 {
                        name.pop();
                        name = format!("{}…", name.trim_end_matches('…').trim_end());
                        name.pop();
                    }
                    if name != item.name {
                        name.push('…');
                    }
                    p.text(pos2(rect.left() + 64.0, rect.center().y), Align2::LEFT_CENTER, name, FontId::proportional(14.0), faded(TEXT, alpha));
                    p.text(pos2(rect.right() - 12.0, rect.center().y), Align2::RIGHT_CENTER, kind, FontId::proportional(12.0), faded(MUTED, alpha));
                }

                // While dragging: a line where the item would land; on release, move it.
                if let Some(from) = self.list_drag {
                    let pointer = ctx.pointer_interact_pos().or(ctx.pointer_hover_pos());
                    if let Some(pos) = pointer {
                        let target = rects.iter().filter(|r| r.center().y < pos.y).count();
                        let y = if target < rects.len() { rects[target].top() - 1.0 } else { rects[rects.len() - 1].bottom() + 1.0 };
                        let r = rects[0];
                        ui.painter().hline(r.left() + 6.0..=r.right() - 6.0, y, Stroke::new(2.0, ACCENT));
                        if drop_to.is_some() {
                            let to = if target > from { target - 1 } else { target };
                            if to != from && to < self.config.items.len() {
                                let item = self.config.items.remove(from);
                                self.config.items.insert(to, item);
                                self.selected = Some(to);
                            }
                            self.list_drag = None;
                        }
                    }
                    if drop_to.is_some() || !ctx.input(|i| i.pointer.any_down()) {
                        self.list_drag = None;
                    }
                }
            });
    }

    fn item_editor(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let default_view = self.config.settings.folder_view;
        let len = self.config.items.len();
        let Some(index) = self.selected.filter(|&i| i < len) else {
            card(ui, |rows| {
                rows.custom(|ui| {
                    ui.label(RichText::new("Select an item to edit it.").size(13.0).color(MUTED));
                });
            });
            return;
        };
        let snapshot = self.config.items[index].clone();
        let tex = if snapshot.is_separator() { None } else { self.texture(ctx, &snapshot) };
        let mut remove = false;
        let mut swap: Option<usize> = None;
        let mut folder_action: Option<FolderAction> = None;
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let item = &mut self.config.items[index];
                if item.is_separator() {
                    ui.label(RichText::new("Separator").size(17.0).family(semibold()).color(TEXT));
                    ui.label(RichText::new("A divider between groups of icons. Drag it in the list, or use Move up and Move down.").size(12.0).color(MUTED));
                } else {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                        paint_icon(ui.painter(), r, tex.as_ref(), &item.name, 1.0);
                        ui.add_space(6.0);
                        // The name gets what the icon buttons on the right
                        // leave, and a long one ends in "…" instead of
                        // running under them.
                        let buttons: f32 = ["Change icon"]
                            .into_iter()
                            .chain(item.icon.is_some().then_some("Default icon"))
                            .map(|label| text_w(ui, label, 13.0) + 24.0 + ui.spacing().item_spacing.x)
                            .sum();
                        let room = (ui.available_width() - buttons - 12.0).max(60.0);
                        ui.vertical(|ui| {
                            ui.set_max_width(room);
                            ui.add_space(6.0);
                            ui.add(egui::Label::new(RichText::new(&item.name).size(17.0).family(semibold()).color(TEXT)).truncate());
                            ui.label(RichText::new(item.kind.label()).size(12.0).color(MUTED));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if item.icon.is_some() && button(ui, "Default icon").clicked() {
                                item.icon = None;
                            }
                            if button(ui, "Change icon").clicked() {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter("Icons and images", &["png", "ico", "jpg", "jpeg", "bmp", "gif", "exe", "dll", "lnk"])
                                    .add_filter("All files", &["*"])
                                    .pick_file()
                                {
                                    // Pictures are copied now; the dock saves
                                    // an .exe's or .dll's icon when it reloads.
                                    item.icon = Some(config::keep_icon(&p.to_string_lossy()));
                                }
                            }
                        });
                    });
                    ui.add_space(12.0);

                    let full = ui.available_width();
                    field_label(ui, "Name");
                    ui.add(egui::TextEdit::singleline(&mut item.name).align(Align2::LEFT_CENTER).desired_width(full));
                    ui.add_space(6.0);

                    let kinds = [ItemKind::App, ItemKind::Folder, ItemKind::RecycleBin, ItemKind::Settings, ItemKind::Quit];
                    field_label(ui, "Type");
                    combo(ui, "kind", &mut item.kind, &kinds, full - 16.0, ItemKind::label);
                    ui.add_space(6.0);

                    let owned = item.kind == ItemKind::Folder && folders::is_owned(&item.path);
                    if owned {
                        // A dock folder: what's in it is managed from here.
                        field_label(ui, "In this folder");
                        let n = folders::list(&item.path, &[], usize::MAX).len();
                        let count = match n {
                            0 => "Nothing yet".to_string(),
                            1 => "1 item".to_string(),
                            n => format!("{n} items"),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(count).size(13.0).color(SUBTLE));
                            ui.add_space(8.0);
                            if button(ui, "Add apps…").clicked() {
                                folder_action = Some(FolderAction::AddApps(item.path.clone()));
                            }
                            if button(ui, "Add files…").clicked() {
                                folder_action = Some(FolderAction::AddFiles(item.path.clone()));
                            }
                            if button(ui, "Open in Explorer").clicked() {
                                folder_action = Some(FolderAction::Explore(item.path.clone()));
                            }
                        });
                        ui.add_space(6.0);
                    } else if item.has_path() {
                        field_label(ui, if item.kind == ItemKind::Folder { "Linked folder" } else { "Opens" });
                        ui.horizontal(|ui| {
                            let w = ui.available_width() - 84.0;
                            ui.add(egui::TextEdit::singleline(&mut item.path).align(Align2::LEFT_CENTER).desired_width(w));
                            if button(ui, "Browse").clicked() {
                                let picked = if item.kind == ItemKind::Folder {
                                    rfd::FileDialog::new().pick_folder()
                                } else {
                                    rfd::FileDialog::new().pick_file()
                                };
                                if let Some(p) = picked {
                                    item.path = config::keep_shortcut(&p.to_string_lossy());
                                }
                            }
                        });
                        ui.add_space(6.0);
                    }

                    if item.kind == ItemKind::App {
                        let half = (full - 12.0) / 2.0;
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                                field_label(ui, "Arguments");
                                ui.add(egui::TextEdit::singleline(&mut item.args).align(Align2::LEFT_CENTER).hint_text("None").desired_width(half));
                            });
                            ui.add_space(12.0);
                            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                                field_label(ui, "Start in");
                                ui.add(
                                    egui::TextEdit::singleline(&mut item.start_in).align(Align2::LEFT_CENTER)
                                        .hint_text("The program's own folder")
                                        .desired_width(half),
                                );
                            });
                        });
                        ui.add_space(6.0);
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                                field_label(ui, "Window");
                                combo(ui, "run", &mut item.run, &RunMode::ALL, half - 16.0, RunMode::label);
                            });
                            ui.add_space(12.0);
                            ui.allocate_ui_with_layout(vec2(half, 0.0), Layout::top_down(Align::Min), |ui| {
                                field_label(ui, "If already open");
                                combo(ui, "open_running", &mut item.open_running, &OpenRunning::ALL, half - 16.0, |o| match o {
                                    OpenRunning::Global => "As on General",
                                    OpenRunning::Always => "Switch to it",
                                    OpenRunning::Never => "Open another",
                                });
                            });
                        });
                        ui.add_space(6.0);
                    }

                    if item.kind == ItemKind::Folder {
                        field_label(ui, "Opens as");
                        let current = item.view.map_or(format!("Default ({})", default_view.label()), |v| v.label().to_string());
                        egui::ComboBox::from_id_salt("item_view")
                            .selected_text(current)
                            .width(full - 16.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut item.view, None, format!("Default ({})", default_view.label()));
                                for view in FolderView::ALL {
                                    ui.selectable_value(&mut item.view, Some(view), view.label());
                                }
                            });
                        ui.add_space(6.0);
                    }
                }

                ui.add_space(8.0);
                let r = ui.available_rect_before_wrap();
                ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, DIVIDER));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(index > 0, egui::Button::new(RichText::new("Move up").size(13.0)).corner_radius(8).min_size(vec2(0.0, 34.0))).clicked() {
                        swap = Some(index - 1);
                    }
                    if ui
                        .add_enabled(index + 1 < len, egui::Button::new(RichText::new("Move down").size(13.0)).corner_radius(8).min_size(vec2(0.0, 34.0)))
                        .clicked()
                    {
                        swap = Some(index + 1);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let r = ui.add(
                            egui::Button::new(RichText::new("Remove from dock").size(13.0).color(DANGER_TEXT))
                                .fill(DANGER_BG)
                                .stroke(Stroke::new(1.0, DANGER_EDGE))
                                .corner_radius(8)
                                .min_size(vec2(0.0, 34.0)),
                        );
                        if r.clicked() {
                            remove = true;
                        }
                    });
                });
            });
        match folder_action {
            Some(FolderAction::AddApps(path)) => {
                self.picker.open(ctx, Purpose::Folder(config::expand_env(&path).into()));
            }
            Some(FolderAction::AddFiles(path)) => {
                if let Some(files) = rfd::FileDialog::new().set_title("Add files to the folder").pick_files() {
                    let list = files
                        .iter()
                        .map(|p| apps::App {
                            name: folders::display_name(p),
                            path: p.to_string_lossy().into_owned(),
                        })
                        .collect();
                    let dir = config::expand_env(&path).into();
                    self.message = self.apply_pick(Purpose::Folder(dir), "", Picked::Many(list), 0).err();
                }
            }
            Some(FolderAction::Explore(path)) => {
                let _ = std::process::Command::new("explorer").arg(config::expand_env(&path)).spawn();
            }
            None => {}
        }
        if let Some(to) = swap {
            self.config.items.swap(index, to);
            self.selected = Some(to);
        }
        if remove {
            self.config.items.remove(index);
            let len = self.config.items.len();
            self.selected = if len == 0 { None } else { Some(index.min(len - 1)) };
        }
    }

    fn appearance(&mut self, ui: &mut Ui) {
        section_title(ui, "Theme");
        let mut themes: Vec<(String, Theme)> = theme::builtins().into_iter().map(|(n, t)| (n.to_string(), t)).collect();
        themes.push((theme::CUSTOM.to_string(), self.config.custom_theme.clone()));
        let current = self.config.settings.theme.clone();
        card_grid(ui, themes.len(), 3, 58.0, |ui, i, r| {
            let (name, t) = &themes[i];
            let picked = current.eq_ignore_ascii_case(name);
            let (_, clicked) = picker_card(ui, r, Id::unique(("theme", i)), picked);
            if clicked {
                self.config.settings.theme = name.clone();
            }
            let p = ui.painter();
            let swatch = Rect::from_min_size(r.left_top() + vec2(10.0, 11.0), vec2(76.0, 36.0));
            p.rect_filled(swatch, 6, WALLPAPER);
            let shelf = Rect::from_min_size(swatch.left_top() + vec2(8.0, 17.0), vec2(60.0, 14.0));
            paint_shelf(p, shelf, 4.0, rgba(t.shelf_far), rgba(t.shelf_near), rgba(t.border), t.border_width.min(1.5));
            p.text(pos2(swatch.right() + 12.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(13.0), TEXT);
            if picked {
                let c = pos2(r.right() - 18.0, r.center().y);
                p.line_segment([c + vec2(-5.0, 0.0), c + vec2(-1.5, 3.5)], Stroke::new(2.0, ACCENT));
                p.line_segment([c + vec2(-1.5, 3.5), c + vec2(5.0, -4.0)], Stroke::new(2.0, ACCENT));
            }
        });

        let c = &mut self.config;
        if c.settings.theme.eq_ignore_ascii_case(theme::CUSTOM) {
            section_title(ui, "Custom theme colours");
            card(ui, |rows| {
                rows.row("Start from", Some("Copy a built-in theme's colours, then adjust them"), true, 240.0, |ui| {
                    egui::ComboBox::from_id_salt("copy_theme")
                        .selected_text("Choose a theme…")
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            for (name, t) in theme::builtins() {
                                if ui.selectable_label(false, name).clicked() {
                                    c.custom_theme = t;
                                }
                            }
                        });
                });
                let t = &mut c.custom_theme;
                rows.row(
                    "Blur behind the shelf",
                    Some("Frosted glass: whatever is behind the dock shows through softly blurred"),
                    true,
                    44.0,
                    |ui| {
                        switch(ui, &mut t.blur);
                    },
                );
                rows.row(
                    "Short separators",
                    Some("A short solid line level with the icons, like a Mac, instead of a line that fades across the shelf"),
                    true,
                    44.0,
                    |ui| {
                        switch(ui, &mut t.short_separator);
                    },
                );
                for (name, color) in t.colors_mut() {
                    rows.row(name, None, true, 60.0, |ui| {
                        ui.color_edit_button_srgba_unmultiplied(color);
                    });
                }
                rows.row("Rim width", None, true, SLIDER_W, |ui| {
                    ui.add_sized([62.0, 20.0], egui::Label::new(RichText::new(format!("{:.1} px", t.border_width)).size(13.0).color(SUBTLE)));
                    rail_slider(ui, &mut t.border_width, 0.0..=4.0, 0.5, SLIDER_W - 74.0);
                });
                rows.row("Corner roundness", None, true, SLIDER_W, |ui| {
                    ui.add_sized([62.0, 20.0], egui::Label::new(RichText::new(format!("{:.0}%", t.radius * 200.0)).size(13.0).color(SUBTLE)));
                    rail_slider(ui, &mut t.radius, 0.0..=0.5, 0.0, SLIDER_W - 74.0);
                });
            });
        }

        let families = self.font_families.clone();
        let s = &mut self.config.settings;
        section_title(ui, "Shelf");
        card(ui, |rows| {
            rows.row("Shelf opacity", None, true, SLIDER_W, |ui| slider(ui, &mut s.theme_opacity, 0..=100, "%"));
            rows.row("Shelf height", Some("How much of a resting icon the shelf covers"), true, SLIDER_W, |ui| {
                slider(ui, &mut s.dock_size, 10..=150, "%")
            });
            rows.row("End padding", Some("Extra shelf past the first and last icon"), true, SLIDER_W, |ui| {
                slider(ui, &mut s.dock_padding, 0..=200, "%")
            });
            rows.row("Icon spacing", None, true, SLIDER_W, |ui| slider(ui, &mut s.spacing, 0..=40, "px"));
        });

        section_title(ui, "Icons");
        card(ui, |rows| {
            rows.row("Icon size", None, true, SLIDER_W, |ui| slider(ui, &mut s.icon_size, 16..=128, "px"));
            rows.row("Icon opacity", None, true, SLIDER_W, |ui| slider(ui, &mut s.icon_opacity, 50..=100, "%"));
            rows.row(
                "Square icons",
                Some("Every icon becomes the same rounded square. Icons of other shapes sit on a light tile."),
                true,
                44.0,
                |ui| {
                    switch(ui, &mut s.square_icons);
                },
            );
            let quality = [(Quality::Low, "Fast"), (Quality::Average, "Balanced"), (Quality::High, "Smooth")];
            let w = segmented_w(rows.ui, &quality);
            rows.row("Quality", Some("Higher looks smoother while zooming and uses a little more CPU"), true, w, |ui| {
                segmented(ui, &mut s.quality, &quality);
            });
        });

        section_title(ui, "Labels");
        card(ui, |rows| {
            rows.row("Show labels", Some("The app's name above the icon under the mouse"), true, 44.0, |ui| {
                switch(ui, &mut s.labels);
            });
            let on = s.labels;
            rows.row("Font", None, on, 330.0, |ui| {
                let chip = |ui: &mut Ui, on: &mut bool, text: RichText| {
                    let r = ui.add(
                        egui::Button::new(text)
                            .fill(if *on { ACCENT_DEEP } else { FIELD })
                            .stroke(Stroke::new(1.0, if *on { ACCENT } else { BORDER }))
                            .corner_radius(8)
                            .min_size(vec2(36.0, 34.0)),
                    );
                    if r.clicked() {
                        *on = !*on;
                    }
                };
                chip(ui, &mut s.label_italic, RichText::new("I").italics().size(14.0).color(TEXT));
                chip(ui, &mut s.label_bold, RichText::new("B").family(semibold()).size(14.0).color(TEXT));
                egui::ComboBox::from_id_salt("font")
                    .selected_text(s.label_font.clone())
                    .width(200.0)
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        for family in &families {
                            ui.selectable_value(&mut s.label_font, family.clone(), family);
                        }
                    });
            });
            rows.row("Size", None, on, SLIDER_W, |ui| slider(ui, &mut s.label_size, 8..=32, "px"));
            rows.row("Colours", Some("Text, outline and shadow"), on, 330.0, |ui| {
                let swatch = |ui: &mut Ui, c: &mut [u8; 4], name: &str| {
                    ui.label(RichText::new(name).size(12.0).color(SUBTLE));
                    ui.color_edit_button_srgba_unmultiplied(c);
                    ui.add_space(8.0);
                };
                swatch(ui, &mut s.label_shadow, "Shadow");
                swatch(ui, &mut s.label_outline, "Outline");
                swatch(ui, &mut s.label_color, "Text");
            });
            rows.row("Outline strength", None, on, SLIDER_W, |ui| slider(ui, &mut s.label_outline_opacity, 0..=100, "%"));
            rows.row("Shadow strength", None, on, SLIDER_W, |ui| slider(ui, &mut s.label_shadow_opacity, 0..=100, "%"));
            rows.row("Bubble behind labels", Some("A rounded background that keeps names readable on busy wallpapers"), on, 44.0, |ui| {
                switch(ui, &mut s.label_background);
            });
        });
    }

    fn animation(&mut self, ui: &mut Ui) {
        section_title(ui, "Zoom on hover");
        let styles: [(HoverStyle, &str, [f32; 5], [f32; 5]); 6] = [
            (HoverStyle::Bubble, "Bubble", [14.0, 24.0, 34.0, 24.0, 14.0], [0.0; 5]),
            (HoverStyle::Plateau, "Plateau", [16.0, 32.0, 34.0, 32.0, 16.0], [0.0; 5]),
            (HoverStyle::Flat, "Flat", [30.0; 5], [0.0; 5]),
            (HoverStyle::Zoom, "Single icon", [14.0, 14.0, 34.0, 14.0, 14.0], [0.0; 5]),
            (HoverStyle::Lift, "Lift", [14.0; 5], [0.0, 0.0, 12.0, 0.0, 0.0]),
            (HoverStyle::None, "None", [14.0; 5], [0.0; 5]),
        ];
        let current = self.config.settings.hover_style;
        card_grid(ui, styles.len(), 6, 96.0, |ui, i, r| {
            let (style, name, bars, lifts) = &styles[i];
            let picked = current == *style;
            let (_, clicked) = picker_card(ui, r, Id::unique(("hover", i)), picked);
            if clicked {
                self.config.settings.hover_style = *style;
            }
            let p = ui.painter();
            let colour = if picked { ACCENT } else { FAINT };
            let base_y = r.top() + 50.0;
            let total = 5.0 * 9.0 + 4.0 * 3.0;
            for k in 0..5 {
                let x = r.center().x - total / 2.0 + k as f32 * 12.0;
                let bar = Rect::from_min_max(pos2(x, base_y - bars[k] - lifts[k]), pos2(x + 9.0, base_y - lifts[k]));
                p.rect_filled(bar, 3, colour);
            }
            p.text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, *name, FontId::proportional(12.5), TEXT);
        });
        ui.add_space(8.0);

        let s = &mut self.config.settings;
        let zooms = s.hover_style.zooms();
        let spreads = s.hover_style.spreads();
        card(ui, |rows| {
            rows.row("Zoomed size", None, zooms, SLIDER_W, |ui| slider(ui, &mut s.zoom_size, 16..=256, "px"));
            rows.row("Zoom reach", Some("How many neighbouring icons grow with the one under the mouse"), spreads, SLIDER_W, |ui| {
                slider(ui, &mut s.zoom_width, 2..=10, "icons")
            });
            rows.row("Animation speed", None, s.hover_style != HoverStyle::None, SLIDER_W, |ui| {
                slider(ui, &mut s.zoom_ms, 100..=500, "ms")
            });
            let anchors = [(ZoomAnchor::Center, "Both ways"), (ZoomAnchor::Cursor, "Away from mouse")];
            let w = segmented_w(rows.ui, &anchors);
            rows.row("Dock grows", None, zooms, w, |ui| {
                segmented(ui, &mut s.zoom_anchor, &anchors);
            });
            rows.row("Solid while zoomed", Some("See-through icons turn fully opaque as they grow"), true, 44.0, |ui| {
                switch(ui, &mut s.zoom_opaque);
            });
            rows.row("Glow", Some("A soft light behind the icon under the mouse"), true, 44.0, |ui| {
                switch(ui, &mut s.hover_glow);
            });
        });
        if zooms && s.zoom_size <= s.icon_size {
            ui.add_space(6.0);
            ui.label(RichText::new("Zoomed size is no bigger than the icon size (Appearance page), so icons won't grow.").size(12.0).color(Color32::from_rgb(240, 196, 120)));
        }

        section_title(ui, "Launch effect");
        let effects = [
            (ClickStyle::Bounce, "Bounce"),
            (ClickStyle::Pulse, "Pulse"),
            (ClickStyle::Flash, "Flash"),
            (ClickStyle::None, "None"),
        ];
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = segmented_w(ui, &effects);
                let mut rows = Rows { ui, count: 0 };
                let s = &mut self.config.settings;
                rows.row("When you click an icon", Some("A little movement so you know the app is starting"), true, w, |ui| {
                    segmented(ui, &mut s.click_style, &effects);
                });
                egui::Frame::new().inner_margin(Margin { left: 18, right: 18, top: 0, bottom: 18 }).show(ui, |ui| {
                    self.launch_preview(ui);
                });
            });
    }

    fn placement(&mut self, ui: &mut Ui) {
        section_title(ui, "Screen edge");
        let edges = [(Edge::Bottom, "Bottom"), (Edge::Top, "Top"), (Edge::Left, "Left"), (Edge::Right, "Right")];
        let current = self.config.settings.position;
        card_grid(ui, 4, 4, 118.0, |ui, i, r| {
            let (edge, name) = edges[i];
            let picked = current == edge;
            let (_, clicked) = picker_card(ui, r, Id::unique(("edge", i)), picked);
            if clicked {
                self.config.settings.position = edge;
            }
            let p = ui.painter();
            let screen = Rect::from_center_size(pos2(r.center().x, r.top() + 48.0), vec2(112.0, 70.0));
            p.rect_filled(screen, 6, WALLPAPER);
            p.rect_stroke(screen, 6, Stroke::new(1.0, WALLPAPER_EDGE), StrokeKind::Inside);
            let dock = match edge {
                Edge::Bottom => Rect::from_min_size(screen.left_bottom() + vec2(22.0, -12.0), vec2(68.0, 8.0)),
                Edge::Top => Rect::from_min_size(screen.left_top() + vec2(22.0, 4.0), vec2(68.0, 8.0)),
                Edge::Left => Rect::from_min_size(screen.left_top() + vec2(4.0, 13.0), vec2(8.0, 44.0)),
                Edge::Right => Rect::from_min_size(screen.right_top() + vec2(-12.0, 13.0), vec2(8.0, 44.0)),
            };
            p.rect_filled(dock, 3, if picked { ACCENT } else { Color32::from_white_alpha(115) });
            p.text(pos2(r.center().x, r.bottom() - 16.0), Align2::CENTER_CENTER, name, FontId::proportional(13.0), TEXT);
        });

        let monitors = self.monitors.clone();
        let s = &mut self.config.settings;
        section_title(ui, "Position");
        card(ui, |rows| {
            rows.row("Monitor", None, true, 260.0, |ui| {
                let current = match s.monitor as usize {
                    0 => "Main monitor".to_string(),
                    n => monitors.get(n - 1).cloned().unwrap_or_else(|| format!("Monitor {n} (not connected)")),
                };
                egui::ComboBox::from_id_salt("monitor")
                    .selected_text(current)
                    .width(240.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut s.monitor, 0, "Main monitor");
                        for (i, label) in monitors.iter().enumerate() {
                            ui.selectable_value(&mut s.monitor, i as u32 + 1, label);
                        }
                    });
            });
            let layers = [(Layering::Top, "Always on top"), (Layering::Normal, "Normal"), (Layering::Bottom, "Always below")];
            let w = segmented_w(rows.ui, &layers);
            rows.row("Layering", Some("Whether windows can cover the dock"), true, w, |ui| {
                segmented(ui, &mut s.layering, &layers);
            });
            rows.row("Centering", Some("Slide the dock toward either end of the edge"), true, SLIDER_W, |ui| {
                slider(ui, &mut s.centering, -100..=100, "%")
            });
            rows.row("Distance from edge", Some("Lift the dock off the screen edge"), true, SLIDER_W, |ui| {
                slider(ui, &mut s.edge_offset, -15..=128, "px")
            });
        });

        section_title(ui, "Auto-hide");
        card(ui, |rows| {
            rows.row(
                "Hide the dock when not in use",
                Some("Push the mouse against the screen edge under the dock to bring it back"),
                true,
                44.0,
                |ui| {
                    switch(ui, &mut s.autohide);
                },
            );
            let on = s.autohide;
            rows.row("Slide speed", None, on, SLIDER_W, |ui| slider(ui, &mut s.autohide_ms, 0..=1000, "ms"));
            rows.row("Wait before hiding", None, on, SLIDER_W, |ui| slider(ui, &mut s.hide_delay_ms, 0..=2000, "ms"));
        });

        section_title(ui, "Pop up on mouseover");
        let available = driftdock::config::POPUP_ON_MOUSEOVER_AVAILABLE;
        let can_pop = available && s.layering != Layering::Top;
        card(ui, |rows| {
            let hint = if !available {
                "Temporarily unavailable"
            } else if can_pop {
                "Touching the screen edge raises the dock above other windows"
            } else {
                "Needs Layering set to Normal or Always below, above"
            };
            rows.row("Come to the front on mouseover", Some(hint), can_pop, 44.0, |ui| {
                switch(ui, &mut s.popup_on_mouseover);
            });
            rows.row("Delay", None, can_pop && s.popup_on_mouseover, SLIDER_W, |ui| {
                slider(ui, &mut s.popup_delay_ms, 0..=1000, "ms")
            });
        });
    }

    fn general(&mut self, ui: &mut Ui) {
        section_title(ui, "Startup");
        let mut autostart = self.autostart;
        let mut portable = self.portable;
        let mut autostart_changed = false;
        let mut portable_changed = false;
        card(ui, |rows| {
            rows.row("Run at startup", Some("Start DriftDock when you sign in to Windows"), true, 44.0, |ui| {
                autostart_changed = switch(ui, &mut autostart).changed();
            });
            rows.row(
                "Portable mode",
                Some("Keep settings and shortcut copies next to the program instead of in your user profile, so a USB copy carries them"),
                true,
                44.0,
                |ui| {
                    portable_changed = switch(ui, &mut portable).changed();
                },
            );
        });
        if autostart_changed {
            if let Err(e) = autostart::set_enabled(autostart) {
                self.message = Some(format!("Couldn't change the startup setting: {e}"));
            }
            self.autostart = autostart::is_enabled();
        }
        if portable_changed {
            if self.config != self.saved {
                self.save_now();
            }
            match config::set_portable(portable) {
                Ok(()) => {
                    self.mtime = file_mtime();
                    let _ = ipc::notify_dock_reload();
                }
                Err(e) => self.message = Some(format!("Couldn't move the settings file: {e}")),
            }
            self.portable = config::is_portable();
        }

        let s = &mut self.config.settings;
        section_title(ui, "Apps");
        card(ui, |rows| {
            rows.row("Running indicators", Some("Show a dot under apps that are open"), true, 44.0, |ui| {
                switch(ui, &mut s.running_indicators);
            });
            rows.row(
                "Switch to open apps",
                Some("Clicking an app that's already open brings its window forward instead of opening another"),
                true,
                44.0,
                |ui| {
                    switch(ui, &mut s.open_running);
                },
            );
            rows.row(
                "Lock items",
                Some("Stop icons being dragged around or off the dock. Hold Ctrl to move one anyway."),
                true,
                44.0,
                |ui| {
                    switch(ui, &mut s.lock_items);
                },
            );
            rows.row("Show and hide shortcut", Some("Press Ctrl + Alt + R to hide or show the dock"), true, 44.0, |ui| {
                switch(ui, &mut s.hotkey);
            });
        });

        self.updates(ui);
    }

    fn updates(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_update_check();
        self.poll_update_install(&ctx);
        let checking = self.update_check.is_some();
        let installing = self.update_install.is_some();
        let (mut status, available, installer) = match &self.update_result {
            _ if checking => ("Checking GitHub for a newer version...".to_string(), None, None),
            None => (format!("You have version {}", update::CURRENT), None, None),
            Some(Ok(update::Status::UpToDate)) => {
                (format!("You have the latest version ({})", update::CURRENT), None, None)
            }
            Some(Ok(update::Status::NoReleases)) => (
                format!("You have version {}. No releases have been published yet.", update::CURRENT),
                None,
                None,
            ),
            Some(Ok(found @ update::Status::Available { version, url, .. })) => {
                let installer = update::installer_for(found).cloned();
                let how = if installer.is_some() {
                    ""
                } else if update::is_installed() {
                    " This release has no installer; download it from its page."
                } else {
                    " This copy wasn't installed with the installer, so download it from the release page."
                };
                (
                    format!("Version {version} is available. You have {}.{how}", update::CURRENT),
                    Some((version.clone(), url.clone())),
                    installer,
                )
            }
            Some(Err(e)) => (format!("Couldn't check for updates: {e}"), None, None),
        };
        if installing {
            status = "Downloading the update. The installer starts when it's done...".into();
        } else if let Some(e) = &self.update_install_error {
            status = format!("Couldn't install the update: {e}");
        }
        let mut check_now = false;
        let mut install = None;
        let s = &mut self.config.settings;
        section_title(ui, "Updates");
        card(ui, |rows| {
            rows.row(
                "Check for updates automatically",
                Some("Look for a new version on GitHub when the dock starts and once a day after that. Nothing is installed without asking."),
                true,
                44.0,
                |ui| {
                    switch(ui, &mut s.check_updates);
                },
            );
            let control_w = if available.is_some() { 300.0 } else { 120.0 };
            rows.row("Check now", Some(&status), true, control_w, |ui| {
                ui.add_enabled_ui(!checking && !installing, |ui| {
                    if let Some((version, url)) = &available {
                        match &installer {
                            Some(i) => {
                                let label = if installing { "Downloading...".to_string() } else { format!("Install version {version}") };
                                if primary_button(ui, &label).clicked() {
                                    install = Some(i.clone());
                                }
                            }
                            None => {
                                if primary_button(ui, &format!("Get version {version}")).clicked() {
                                    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
                                }
                            }
                        }
                    }
                    if button(ui, if checking { "Checking..." } else { "Check now" }).clicked() {
                        check_now = true;
                    }
                });
            });
        });
        if check_now {
            self.start_update_check(&ctx);
        }
        if let Some(installer) = install {
            if self.config != self.saved {
                self.save_now();
            }
            self.start_update_install(&ctx, installer);
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let icon = self
            .textures
            .entry("app-icon".to_owned())
            .or_insert_with(|| {
                let pm = tiny_skia::Pixmap::decode_png(include_bytes!("../../assets/driftdock-64.png")).ok()?;
                Some(texture_of(&ctx, "app-icon", &pm))
            })
            .clone();
        egui::Frame::new()
            .fill(CARD)
            .stroke(Stroke::new(1.0, BORDER))
            .corner_radius(10)
            .inner_margin(Margin::same(24))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                    paint_icon(ui.painter(), r, icon.as_ref(), "DriftDock", 1.0);
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.add_space(8.0);
                        ui.label(RichText::new("DriftDock").size(20.0).family(semibold()).color(TEXT));
                        ui.label(
                            RichText::new(format!(
                                "Version {} · A lightweight, zooming app dock for Windows, written in Rust",
                                env!("CARGO_PKG_VERSION")
                            ))
                            .size(13.0)
                            .color(MUTED),
                        );
                    });
                });
            });
        ui.add_space(12.0);
        let path = config::path();
        let mut save_copy = false;
        card(ui, |rows| {
            rows.row("Settings file", Some(&path.display().to_string()), true, 230.0, |ui| {
                save_copy = button(ui, "Save configuration...").clicked();
            });
        });
        if save_copy {
            self.save_config_copy();
        }
        ui.add_space(12.0);
        card(ui, |rows| {
            rows.row(
                "Support DriftDock",
                Some("Enjoying DriftDock? It's free and always will be. Your support helps keep it maintained and improving."),
                true,
                300.0,
                |ui| {
                    // Right to left: GitHub Sponsors sits after Ko-fi.
                    let mut sponsor = egui::text::LayoutJob::default();
                    let font = FontId::proportional(13.0);
                    sponsor.append("\u{2665} ", 0.0, egui::TextFormat::simple(font.clone(), SPONSOR_PINK));
                    sponsor.append("GitHub Sponsors", 0.0, egui::TextFormat::simple(font, TEXT));
                    let sponsor = egui::Button::new(sponsor)
                        .fill(FIELD)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(8)
                        .min_size(vec2(0.0, 34.0));
                    if ui.add(sponsor).clicked() {
                        open_url(SPONSORS_URL);
                    }
                    if kofi_button(ui).clicked() {
                        open_url(KOFI_URL);
                    }
                },
            );
        });
    }

    /// Saves a copy of the settings file wherever the user picks.
    fn save_config_copy(&mut self) {
        // Not "DriftDock.toml": saved next to the program, that name would
        // switch the dock to portable mode.
        let Some(dest) = rfd::FileDialog::new()
            .set_title("Save configuration")
            .set_file_name("DriftDock-config.toml")
            .add_filter("DriftDock configuration", &["toml"])
            .save_file()
        else {
            return;
        };
        // Write any change still waiting to be saved (or a first file), so
        // the copy is current.
        if self.config != self.saved || !config::path().exists() {
            self.save_now();
        }
        self.message = Some(match std::fs::copy(config::path(), &dest) {
            Ok(_) => format!("Configuration saved to {}", dest.display()),
            Err(e) => format!("Couldn't save the configuration: {e}"),
        });
    }
}
