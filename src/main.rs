// Release builds run without a console window; debug builds keep one for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backdrop;
mod builtin;
mod dock;
mod frames;
mod loader;
mod ghost;
mod icons;
mod label;
mod menu;
mod popup;
mod running;
mod shortcut;
mod show_desktop;
mod surface;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use driftdock::config::{
    self, DockItem, Edge, FolderView, ItemKind, Layering, OpenRunning, RunMode,
};
use driftdock::{ipc, monitors};
use tiny_skia::{Pixmap, Rect};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, POINTL, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, HMONITOR};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget,
    IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop, ReleaseStgMedium,
    RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, ReleaseCapture, SetCapture, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_ESCAPE,
};
use windows::Win32::UI::Shell::{
    DragFinish, DragQueryFileW, DragQueryPoint, HDROP, SHEmptyRecycleBinW, SHQUERYRBINFO,
    SHQueryRecycleBinW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, Result, implement, w};

use dock::Dock;
use popup::Popup;
use surface::Surface;

// Not exported by the `windows` crate's WindowsAndMessaging module.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Posted by the folder popup when it loses focus.
const WM_CLOSE_POPUP: u32 = WM_APP + 2;
/// Posted by the drop target so dropped files are handled after the drag
/// ends, not while the program they came from waits for the drop.
const WM_HANDLE_DROP: u32 = WM_APP + 3;
const MK_CONTROL: usize = 0x0008;
const MK_LBUTTON: usize = 0x0001;

const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 15;
/// Checks the cursor (auto-hide, pop up on mouseover) and the desktop this often...
const POLL_ID: usize = 2;
const POLL_MS: u32 = 25;
/// ...and running apps and the Recycle Bin every this many polls (~1.5 s).
const SLOW_POLL_EVERY: u32 = 60;
const HOTKEY_ID: i32 = 1;
/// Frame timer for `--screenshot`.
const SHOT_ID: usize = 3;
const SHOT_FRAMES: u32 = 120;
/// Rebuilds the blur behind the shelf shortly after Windows says something
/// changed (Explorer started, transparency or theme changed). Restarting
/// the timer on every message waits for a burst of them to settle.
const REBLUR_ID: usize = 4;
const REBLUR_MS: u32 = 500;
/// Also rebuilds it every few seconds just after the dock starts: started
/// at sign-in, Windows may not be ready to blur yet and may not say when it is.
const STARTUP_REBLUR_ID: usize = 5;
const STARTUP_REBLUR_MS: u32 = 5000;
const STARTUP_REBLUR_UNTIL: Duration = Duration::from_secs(30);

const CMD_DELETE: usize = 1;
const CMD_ICON_SETTINGS: usize = 2;
const CMD_OPEN: usize = 3;
const CMD_OPEN_LOCATION: usize = 4;
const CMD_EMPTY_BIN: usize = 5;
const CMD_SETTINGS: usize = 6;
const CMD_AUTOHIDE: usize = 7;
const CMD_LOCK: usize = 8;
const CMD_QUIT: usize = 9;
const CMD_ADD_FOLDER: usize = 21;
const CMD_ADD_SEPARATOR: usize = 22;
const CMD_ADD_BIN: usize = 23;
const CMD_ADD_SETTINGS: usize = 24;
const CMD_ADD_APP: usize = 25;
const CMD_FOLDER_ADD_APP: usize = 26;
const CMD_LINK_FOLDER: usize = 28;
const CMD_FOLDER_EXPLORE: usize = 30;
const CMD_POSITION: usize = 100; // + index into Edge::ALL
const CMD_VIEW: usize = 110; // + index into FolderView::ALL

/// Left button held down on the dock; becomes a click or a drag.
struct Press {
    index: Option<usize>,
    x: f32,
    y: f32,
    ctrl: bool,
}

struct App {
    hwnd: HWND,
    instance: HINSTANCE,
    dock: Dock,
    canvas: Pixmap,
    surface: Surface,
    work: RECT,
    tracking_mouse: bool,
    timer_running: bool,
    /// Paces frames to the display while something moves (None: fall back
    /// to the Windows timer).
    pacer: Option<frames::Pacer>,
    /// Loads icons and shortcut targets off the window's thread.
    loader: Option<loader::Loader>,
    /// Blurs what's behind the shelf, for themes that want it; made on first use.
    backdrop: Option<backdrop::Backdrop>,
    /// Something changed that needs drawing on the next frame.
    redraw: bool,
    last_tick: Instant,
    popup: Option<Popup>,
    popup_tracking: bool,
    /// Folder popup icons loaded so far, so reopening a folder is instant.
    file_icons: popup::IconCache,
    press: Option<Press>,
    /// Raised above other windows by "pop up on mouseover".
    popped: bool,
    /// Popped up and now sliding away before dropping behind windows again.
    dropping: bool,
    /// The desktop's window, while the dock belongs to it.
    desktop: Option<HWND>,
    /// Show Desktop was on at the last look.
    show_desktop: bool,
    edge_since: Option<Instant>,
    away_since: Option<Instant>,
    polls: u32,
    hotkey_registered: bool,
    hidden_by_hotkey: bool,
    /// The part of the canvas shown last frame (x, y, width, height).
    last_area: (u32, u32, u32, u32),
    /// `--screenshot <file>`: where to save the picture, and frames drawn so far.
    shot: Option<(std::path::PathBuf, u32)>,
    /// Carries a dragged icon across the screen; made on first use.
    ghost: Option<ghost::Ghost>,
}

/// `DRIFTDOCK_PROFILE=<file>`: time every frame and write a summary to that
/// file when the dock closes.
#[derive(Default)]
struct Profile {
    draw: Vec<f64>,
    present: Vec<f64>,
    pixels: Vec<u32>,
    running: Vec<f64>,
    startup: Option<f64>,
    reload: Vec<f64>,
    parts: std::collections::BTreeMap<&'static str, Vec<f64>>,
}

/// Records how long part of the work took, when profiling.
pub(crate) fn mark(name: &'static str, since: Instant) {
    PROFILE.with(|p| {
        if let Some((_, prof)) = p.borrow_mut().as_mut() {
            prof.parts.entry(name).or_default().push(since.elapsed().as_secs_f64() * 1000.0);
        }
    });
}

impl Profile {
    fn write(&self, path: &str) {
        let stat = |v: &[f64]| {
            if v.is_empty() {
                return "no frames".to_string();
            }
            let mut s = v.to_vec();
            s.sort_by(f64::total_cmp);
            let avg = s.iter().sum::<f64>() / s.len() as f64;
            let p95 = s[(s.len() * 95 / 100).min(s.len() - 1)];
            format!("avg {avg:.2} ms, p95 {p95:.2} ms, max {:.2} ms", s[s.len() - 1])
        };
        let px = if self.pixels.is_empty() { 0 } else { self.pixels.iter().map(|&p| p as u64).sum::<u64>() / self.pixels.len() as u64 };
        let text = format!(
            "frames: {}
draw: {}
present (convert + UpdateLayeredWindow): {}
average area: {px} pixels
running-apps check: {}
startup to first frame: {:.0} ms
",
            self.draw.len(),
            stat(&self.draw),
            stat(&self.present),
            stat(&self.running),
            self.startup.unwrap_or(0.0),
        ) + &format!("settings reload (load + apply): {}
", stat(&self.reload))
            + &self.parts.iter().map(|(k, v)| format!("  {k}: {}
", stat(v))).collect::<String>();
        let _ = std::fs::write(path, text);
    }
}

thread_local! {
    static PROCESS_START: Instant = Instant::now();
    static PROFILE: RefCell<Option<(String, Profile)>> = RefCell::new(
        std::env::var("DRIFTDOCK_PROFILE").ok().map(|path| (path, Profile::default()))
    );
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static DOCK_HWND: Cell<HWND> = Cell::new(HWND::default());
    /// "Always on bottom": push the dock back down whenever Windows moves it.
    static KEEP_BOTTOM: Cell<bool> = const { Cell::new(false) };
    /// The dock was asked to close, rather than destroyed by Windows.
    static QUITTING: Cell<bool> = const { Cell::new(false) };
    /// The blur window behind the shelf while it shows. Kept here so the
    /// window procedure can keep it behind the dock even while the app
    /// state is busy (Windows moves the dock from inside a frame being drawn).
    static BLUR_HWND: Cell<HWND> = Cell::new(HWND::default());
    /// Files dropped on the dock, waiting for WM_HANDLE_DROP.
    static PENDING_DROP: RefCell<Option<(Vec<String>, dock::DropSpot)>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state. Returns None if it doesn't exist yet or is
/// already borrowed (a modal loop such as a menu re-entering a window proc).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

/// "Always on bottom": turns whatever move Windows is about to make to the
/// dock into one that keeps it at the bottom of the stacking order. With a
/// blur behind the shelf, "bottom" means right above the blur, never below
/// it: the blur would pick up the dock's own glass and show it twice.
fn keep_at_bottom(dock: HWND, pos: &mut WINDOWPOS) {
    let any_order = SET_WINDOW_POS_FLAGS(pos.flags.0 & !SWP_NOZORDER.0);
    let blur = BLUR_HWND.with(|b| b.get());
    if !blur.is_invalid() {
        match unsafe { GetWindow(blur, GW_HWNDPREV) } {
            // Already right above the blur: stay put.
            Ok(above) if above == dock => {
                pos.flags |= SWP_NOZORDER;
                return;
            }
            // Slot in between the blur and the window above it.
            Ok(above) if !above.is_invalid() => {
                pos.hwndInsertAfter = above;
                pos.flags = any_order;
                return;
            }
            _ => {}
        }
    }
    pos.hwndInsertAfter = HWND_BOTTOM;
    pos.flags = any_order;
}

/// Closes the dock for good.
fn quit(hwnd: HWND) {
    QUITTING.with(|q| q.set(true));
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

fn main() -> Result<()> {
    PROCESS_START.with(|_| ());
    // `--screenshot <file.png>`: draw about 120 frames, save the dock's
    // picture and quit, without taking focus or covering other windows.
    let args: Vec<String> = std::env::args().collect();
    let shot = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(std::path::PathBuf::from);
    unsafe {
        // One dock at a time, even if "run at startup" and a manual launch
        // overlap. A screenshot run may sit beside the running dock.
        let single = if shot.is_none() {
            let single = CreateMutexW(None, true, w!("Local\\DriftDock.Dock"))?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return Ok(());
            }
            Some(single)
        } else {
            None
        };

        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE (COM in a single-threaded apartment) for dragging files onto the dock.
        OleInitialize(None)?;
        // Right-click menus in the dark, like the settings window.
        menu::prefer_dark();

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        // The program icon (resource 1, embedded by build.rs), for anywhere
        // Windows shows one of the dock's windows.
        let icon = windows::Win32::UI::WindowsAndMessaging::LoadIconW(instance, PCWSTR(1 as *const u16))
            .unwrap_or_default();
        let classes: [(PCWSTR, WNDPROC); 3] = [
            (ipc::DOCK_CLASS, Some(dock_wndproc)),
            (popup::CLASS, Some(popup_wndproc)),
            (ghost::CLASS, Some(ghost::wndproc)),
        ];
        for (class, proc) in classes {
            let wc = WNDCLASSW {
                hCursor: cursor,
                hIcon: icon,
                hInstance: instance,
                lpszClassName: class,
                lpfnWndProc: proc,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_win32());
            }
        }
        // The blur window paints black, which its blur treats as see-through.
        let backdrop_class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: backdrop::CLASS,
            lpfnWndProc: Some(backdrop::wndproc),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&backdrop_class);

        let ex_style = if shot.is_some() {
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE
        } else {
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_ACCEPTFILES
        };
        let hwnd = CreateWindowExW(
            ex_style,
            ipc::DOCK_CLASS,
            w!("DriftDock"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            instance,
            None,
        )?;
        DOCK_HWND.with(|h| h.set(hwnd));
        show_desktop::exclude_from_peek(hwnd);

        mark("startup: before config", PROCESS_START.with(|t| *t));
        let mut config = config::load();
        if shot.is_none() {
            // Both run, so neither's copies are skipped.
            let shortcuts = config::adopt_shortcuts(&mut config);
            let icons = icons::adopt_icons(&mut config, true);
            if shortcuts || icons {
                config::save(&config);
            }
        }
        let (work, scale) = monitor_area(config.settings.monitor);
        let length = edge_length(&work, config.settings.position);
        let t = Instant::now();
        // Screenshots wait for every icon; the real dock loads them behind the scenes.
        let dock = Dock::new(config, scale, length, shot.is_none());
        mark("startup: Dock::new", t);
        let (w, h) = dock.window_size();
        let canvas = Pixmap::new(w, h).expect("dock has a size");
        let surface = Surface::new(w, h)?;

        APP.with(|cell| {
            *cell.borrow_mut() = Some(App {
                hwnd,
                instance,
                dock,
                canvas,
                surface,
                work,
                tracking_mouse: false,
                timer_running: false,
                pacer: None,
                loader: None,
                backdrop: None,
                redraw: false,
                last_tick: Instant::now(),
                popup: None,
                popup_tracking: false,
                file_icons: popup::IconCache::new(),
                press: None,
                popped: false,
                dropping: false,
                desktop: None,
                show_desktop: false,
                edge_since: None,
                away_since: None,
                polls: SLOW_POLL_EVERY - 1,
                hotkey_registered: false,
                hidden_by_hotkey: false,
                last_area: (0, 0, w, h),
                shot: shot.clone().map(|p| (p, 0)),
                ghost: None,
            })
        });
        if shot.is_some() {
            // Behind other windows, never focused; keep drawing on a timer.
            KEEP_BOTTOM.with(|k| k.set(true));
            with_app(|app| {
                if app.dock.config.settings.running_indicators {
                    // Timed too, so a --screenshot run can profile it.
                    for _ in 0..5 {
                        let started = Instant::now();
                        let programs = running::running_programs();
                        PROFILE.with(|p| {
                            if let Some((_, prof)) = p.borrow_mut().as_mut() {
                                prof.running.push(started.elapsed().as_secs_f64() * 1000.0);
                            }
                        });
                        app.dock.set_running(&programs);
                        if PROFILE.with(|p| p.borrow().is_none()) {
                            break;
                        }
                    }
                    // Profiling: time a few settings reloads, like the settings window causes.
                    if PROFILE.with(|p| p.borrow().is_some()) {
                        for _ in 0..5 {
                            let started = Instant::now();
                            let t = Instant::now();
                            let config = config::load();
                            mark("config::load", t);
                            let t = Instant::now();
                            app.dock.set_config(config.clone());
                            mark("set_config", t);
                            app.apply(config);
                            PROFILE.with(|p| {
                                if let Some((_, prof)) = p.borrow_mut().as_mut() {
                                    prof.reload.push(started.elapsed().as_secs_f64() * 1000.0);
                                }
                            });
                        }
                    }
                }
                app.present();
            });
            let _ = SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            // Frames paced like the real dock's, or the old timer as a fallback.
            let paced = with_app(|app| {
                app.pacer = frames::Pacer::new(hwnd);
                app.pacer.as_ref().map(|p| p.start()).is_some()
            })
            .unwrap_or(false);
            if !paced {
                SetTimer(hwnd, SHOT_ID, FRAME_MS, None);
            }
        } else {
            with_app(|app| {
                app.pacer = frames::Pacer::new(hwnd);
                app.loader = loader::Loader::new(hwnd);
                app.present();
                app.apply_layering();
                app.update_hotkey();
                app.animate();
            });
            SetTimer(hwnd, POLL_ID, POLL_MS, None);
            SetTimer(hwnd, STARTUP_REBLUR_ID, STARTUP_REBLUR_MS, None);
        }
        if shot.is_none() {
            let target: IDropTarget = DropTarget { hwnd, paths: RefCell::new(Vec::new()) }.into();
            if let Err(err) = RegisterDragDrop(hwnd, &target) {
                // Plain WM_DROPFILES still works, just without showing where files land.
                eprintln!("RegisterDragDrop failed: {err}");
            }
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if shot.is_none() {
            std::thread::spawn(driftdock::update::run_automatic_checks);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        APP.with(|cell| cell.borrow_mut().take());
        OleUninitialize();
        // Windows can destroy the dock's window along with the desktop it
        // belongs to, when Explorer closes. Start again, unless it's the end
        // of the session.
        if !QUITTING.with(|q| q.get()) && GetSystemMetrics(SM_SHUTTINGDOWN) == 0 {
            if let Some(single) = single {
                let _ = CloseHandle(single);
            }
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).args(&args[1..]).spawn();
            }
        }
    }
    Ok(())
}

impl App {
    /// Top-left of the dock window on screen.
    fn window_pos(&self) -> POINT {
        let (w, h) = self.dock.window_size();
        let (w, h) = (w as i32, h as i32);
        let offset = (self.dock.config.settings.edge_offset as f32 * self.dock.scale) as i32;
        let wa = self.work;
        match self.dock.edge() {
            Edge::Bottom => POINT { x: wa.left, y: wa.bottom - h - offset },
            Edge::Top => POINT { x: wa.left, y: wa.top + offset },
            Edge::Left => POINT { x: wa.left + offset, y: wa.top },
            Edge::Right => POINT { x: wa.right - w - offset, y: wa.top },
        }
    }

    fn present(&mut self) {
        let started = Instant::now();
        let (a, b) = self.dock.draw(&mut self.canvas);
        let drawn = Instant::now();
        let (w, h) = self.dock.window_size();
        let area = if self.dock.edge().is_vertical() {
            (0, a, w, b.saturating_sub(a).max(1))
        } else {
            (a, 0, b.saturating_sub(a).max(1), h)
        };
        self.last_area = area;
        // The blur's new shape first, so it goes to the compositor with this
        // frame of the shelf rather than after it.
        self.update_backdrop();
        let pos = self.window_pos();
        if let Err(err) = self.surface.present(self.hwnd, &self.canvas, pos, area) {
            eprintln!("UpdateLayeredWindow failed: {err}");
        }
        PROFILE.with(|p| {
            if let Some((_, prof)) = p.borrow_mut().as_mut() {
                prof.draw.push((drawn - started).as_secs_f64() * 1000.0);
                prof.present.push(drawn.elapsed().as_secs_f64() * 1000.0);
                prof.pixels.push(area.2 * area.3);
                if prof.startup.is_none() {
                    prof.startup = Some(PROCESS_START.with(|t| t.elapsed().as_secs_f64() * 1000.0));
                }
            }
        });
        self.update_ghost();
        self.send_jobs();
    }

    /// Moves the blur behind the shelf to where the shelf was just drawn.
    fn update_backdrop(&mut self) {
        let area = self.dock.blur_area();
        if self.shot.is_some() || (area.is_none() && self.backdrop.is_none()) {
            return;
        }
        if self.backdrop.is_none() {
            self.backdrop = backdrop::Backdrop::new(self.instance, self.hwnd);
        }
        let origin = self.window_pos();
        let (w, h) = self.dock.window_size();
        let at = area.map(|(r, radius)| backdrop::Placement {
            window: RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + w as i32,
                bottom: origin.y + h as i32,
            },
            shape: [r.left(), r.top(), r.width(), r.height()],
            radius,
        });
        if let Some(backdrop) = self.backdrop.as_mut() {
            backdrop.place(at);
        }
        let shown = self.backdrop.as_ref().and_then(|b| b.shown()).unwrap_or_default();
        BLUR_HWND.with(|b| b.set(shown));
    }

    /// Replaces the blur behind the shelf with a fresh one, in case it was
    /// made before Windows could blur and came out black.
    fn rebuild_backdrop(&mut self) {
        if self.shot.is_some() {
            return;
        }
        if let Some(backdrop) = self.backdrop.as_mut()
            && backdrop.rebuild()
        {
            // Hands the new window to the window procedure (BLUR_HWND).
            self.update_backdrop();
        }
    }

    /// Hands new icon and shortcut work to the background loader.
    fn send_jobs(&mut self) {
        let (icons, targets) = self.dock.take_jobs();
        if icons.is_empty() && targets.is_empty() {
            return;
        }
        match &self.loader {
            Some(loader) => loader.send(icons, targets),
            // No loader thread: do the work here instead.
            None => {
                for job in icons {
                    let icon = icons::for_item(&job.item, job.small, job.large, job.square);
                    self.dock.icon_loaded(&job.key, icon);
                }
                for path in targets {
                    let modified = std::fs::metadata(config::expand_env(&path)).and_then(|m| m.modified()).ok();
                    let target = running::resolve_target(&path);
                    self.dock.target_loaded(path, modified, target);
                }
                self.request_frame();
            }
        }
    }

    /// Icons and shortcut targets the loader finished.
    fn take_loaded(&mut self) {
        let Some(loader) = &self.loader else { return };
        let mut changed = false;
        let mut popup_changed = false;
        for done in loader.results() {
            match done {
                loader::Done::Icon { key, icon } => changed |= self.dock.icon_loaded(&key, icon),
                loader::Done::Target { path, modified, target } => {
                    self.dock.target_loaded(path, modified, target);
                    changed = true;
                }
                loader::Done::File { key, icon } => popup_changed |= self.file_icon_loaded(key, icon),
            }
        }
        if popup_changed {
            if let Some(popup) = self.popup.as_mut() {
                popup.present();
            }
            // Runs the fade-in.
            self.animate();
        }
        if changed {
            self.request_frame();
        }
        if !self.dock.loading() {
            PROFILE.with(|p| {
                if let Some((_, prof)) = p.borrow_mut().as_mut() {
                    prof.parts
                        .entry("startup: everything loaded in background")
                        .or_insert_with(|| vec![PROCESS_START.with(|t| t.elapsed().as_secs_f64() * 1000.0)]);
                }
            });
        }
    }

    /// Shows the dragged icon under the cursor, or its puff of smoke after
    /// it was dropped off the dock; hides the ghost window otherwise.
    fn update_ghost(&mut self) {
        let origin = self.window_pos();
        let px = self.dock.icon_px();
        let at = |x: f32, y: f32| POINT { x: origin.x + x.round() as i32, y: origin.y + y.round() as i32 };
        let drag = self.dock.drag_icon();
        let puff = self.dock.vanishing();
        if drag.is_none() && puff.is_none() {
            if let Some(ghost) = self.ghost.as_mut() {
                ghost.hide();
            }
            return;
        }
        let size = ghost::size_for(px);
        if self.ghost.as_ref().is_none_or(|g| g.size() != size) {
            self.ghost = ghost::Ghost::new(self.instance, size);
        }
        let Some(ghost) = self.ghost.as_mut() else { return };
        if let Some((icon, x, y, outside)) = drag {
            ghost.show_icon(icon, px, at(x, y), if outside { 0.45 } else { 0.9 });
        } else if let Some((icon, x, y, t)) = puff {
            ghost.show_puff(icon, px, at(x, y), t);
        }
    }

    /// Re-reads the monitor size and DPI, rebuilding buffers when they change.
    fn relayout(&mut self) {
        let t = Instant::now();
        let (work, scale) = monitor_area(self.dock.config.settings.monitor);
        mark("monitor_area", t);
        self.work = work;
        let scale_changed = (scale - self.dock.scale).abs() > f32::EPSILON;
        self.dock.resize(scale, edge_length(&self.work, self.dock.edge()));
        if scale_changed {
            self.dock.reload_icons();
        }
        let t = Instant::now();
        self.fit_buffers();
        mark("fit_buffers", t);
        let t = Instant::now();
        self.present();
        mark("present after reload", t);
    }

    fn fit_buffers(&mut self) {
        let (w, h) = self.dock.window_size();
        if self.surface.width != w || self.surface.height != h {
            match Surface::new(w, h) {
                Ok(surface) => self.surface = surface,
                Err(err) => eprintln!("could not resize dock surface: {err}"),
            }
            self.canvas = Pixmap::new(w, h).expect("dock has a size");
        }
    }

    /// Saves the config after an edit made here and applies it.
    fn config_changed(&mut self) {
        config::save(&self.dock.config);
        self.apply(self.dock.config.clone());
    }

    /// Applies a config (edited here, or reloaded after the settings window changed it).
    fn apply(&mut self, config: config::Config) {
        self.close_popup();
        self.dock.set_config(config);
        self.relayout();
        self.apply_layering();
        self.update_hotkey();
        self.polls = SLOW_POLL_EVERY - 1;
        self.animate();
    }

    /// Puts the dock on top, among, or below other windows.
    fn apply_layering(&mut self) {
        let layering = self.layering();
        self.attach_to_desktop();
        // Windows has to be free to move the dock along with the desktop.
        KEEP_BOTTOM.with(|k| k.set(layering == Layering::Bottom && self.desktop.is_none()));
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        unsafe {
            match layering {
                Layering::Top => {
                    let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
                }
                Layering::Normal => {
                    let _ = SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                }
                Layering::Bottom if let Some(desktop) = self.desktop => {
                    let _ = SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                    show_desktop::settle(self.hwnd, desktop);
                }
                Layering::Bottom => {
                    // The blur goes down first; the dock then stops just above it.
                    if let Some(backdrop) = &self.backdrop {
                        backdrop.sink();
                    }
                    let _ = SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
                    let _ = SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, flags);
                }
            }
        }
        if let Some(blur) = self.backdrop.as_ref().and_then(|b| b.shown()) {
            backdrop::restack(blur, self.hwnd);
        }
    }

    /// Where the dock goes among other windows right now.
    fn layering(&self) -> Layering {
        if self.popped { Layering::Top } else { self.dock.config.settings.layering }
    }

    /// Makes the dock and its blur belong to the desktop, so they stay in
    /// view during Show Desktop. Always on top, they do anyway.
    fn attach_to_desktop(&mut self) {
        if self.shot.is_some() {
            return;
        }
        self.desktop = show_desktop::desktop().filter(|_| self.layering() != Layering::Top);
        show_desktop::attach(self.hwnd, self.desktop);
        if let Some(blur) = self.backdrop.as_ref().and_then(|b| b.shown()) {
            show_desktop::attach(blur, self.desktop);
        }
    }

    /// Keeps up with the desktop: Explorer can restart, or move the icons to
    /// another window, and Show Desktop takes the dock up along with it.
    fn follow_desktop(&mut self) {
        let was = self.desktop;
        self.attach_to_desktop();
        if self.desktop != was {
            self.apply_layering();
        }
        let Some(desktop) = self.desktop else {
            self.show_desktop = false;
            return;
        };
        let on = show_desktop::is_on(desktop);
        // Afterwards the dock can be left in front of the windows that came
        // back. The slower check catches a change too quick to be seen.
        let ended = std::mem::replace(&mut self.show_desktop, on) && !on;
        let astray = self.polls == 0
            && self.layering() == Layering::Bottom
            && !show_desktop::sits_on(self.hwnd, desktop);
        if ended || astray || show_desktop::is_below(self.hwnd, desktop) {
            show_desktop::settle(self.hwnd, desktop);
        }
    }

    /// Ctrl+Alt+R shows or hides the dock, if enabled.
    fn update_hotkey(&mut self) {
        let want = self.dock.config.settings.hotkey;
        unsafe {
            if want && !self.hotkey_registered {
                // Fails if another program (such as another dock) already uses it.
                self.hotkey_registered = RegisterHotKey(
                    self.hwnd,
                    HOTKEY_ID,
                    MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                    'R' as u32,
                )
                .is_ok();
            } else if !want && self.hotkey_registered {
                let _ = UnregisterHotKey(self.hwnd, HOTKEY_ID);
                self.hotkey_registered = false;
            }
        }
    }

    fn toggle_hidden(&mut self) {
        self.hidden_by_hotkey = !self.hidden_by_hotkey;
        self.close_popup();
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if self.hidden_by_hotkey { SW_HIDE } else { SW_SHOWNOACTIVATE },
            );
        }
    }

    /// Starts the frame timer if something needs to move.
    /// The dock or the folder popup still has something moving.
    fn animating(&self) -> bool {
        self.dock.animating() || self.popup.as_ref().is_some_and(|p| p.animating())
    }

    fn animate(&mut self) {
        if !self.animating() && !self.redraw {
            return;
        }
        match &self.pacer {
            Some(pacer) => {
                if pacer.start() {
                    self.last_tick = Instant::now();
                }
            }
            None if !self.timer_running => {
                unsafe { SetTimer(self.hwnd, TIMER_ID, FRAME_MS, None) };
                self.timer_running = true;
                self.last_tick = Instant::now();
            }
            None => {}
        }
    }

    /// Draws on the next display frame rather than right away, so many
    /// changes in one frame (a fast mouse) cost one draw.
    fn request_frame(&mut self) {
        self.redraw = true;
        self.animate();
    }

    /// Runs every POLL_MS: the desktop, the reveal strip, pop up on mouseover,
    /// and (less often) running apps and the Recycle Bin.
    fn poll(&mut self) {
        self.follow_desktop();
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let strip = (3.0 * self.dock.scale).max(4.0) as i32;
            let (lo, hi) = self.dock.rest_extent();
            let wa = self.work;
            let edge = self.dock.edge();
            let along = if edge.is_vertical() { pt.y - wa.top } else { pt.x - wa.left } as f32;
            let at_edge = match edge {
                Edge::Bottom => pt.y >= wa.bottom - strip && pt.y < wa.bottom,
                Edge::Top => pt.y >= wa.top && pt.y < wa.top + strip,
                Edge::Left => pt.x >= wa.left && pt.x < wa.left + strip,
                Edge::Right => pt.x >= wa.right - strip && pt.x < wa.right,
            };
            let peek = at_edge && along >= lo && along <= hi;
            self.dock.set_peek(peek);
            self.update_popup_layer(peek);
        }

        self.polls += 1;
        if self.polls >= SLOW_POLL_EVERY {
            self.polls = 0;
            let mut changed = false;
            if self.dock.config.settings.running_indicators {
                let started = Instant::now();
                let programs = running::running_programs();
                PROFILE.with(|p| {
                    if let Some((_, prof)) = p.borrow_mut().as_mut() {
                        prof.running.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                });
                changed |= self.dock.set_running(&programs);
            }
            if self.dock.has_recycle_bin() {
                changed |= self.dock.set_bin_full(recycle_bin_full());
            }
            if changed {
                self.present();
            }
        }
        self.animate();
    }

    /// "Pop up on mouseover": with layering below always-on-top, touching the
    /// edge raises the dock, sliding it in from the screen edge; after the
    /// mouse has been away it slides back out and drops behind windows.
    fn update_popup_layer(&mut self, peek: bool) {
        let s = &self.dock.config.settings;
        let enabled = driftdock::config::POPUP_ON_MOUSEOVER_AVAILABLE
            && s.popup_on_mouseover
            && s.layering != Layering::Top;
        let delay = Duration::from_millis(s.popup_delay_ms.min(5000) as u64);
        let now = Instant::now();
        if !enabled {
            if self.popped || self.dropping {
                self.popped = false;
                self.dropping = false;
                self.dock.set_tuck(false);
                self.apply_layering();
            }
            return;
        }
        let wanted = self.dock.mouse_over()
            || peek
            || self.popup.is_some()
            || self.dock.drag.is_some();
        if !self.popped {
            self.away_since = None;
            if !peek {
                self.edge_since = None;
            } else if now - *self.edge_since.get_or_insert(now) >= delay {
                self.popped = true;
                // Slide in from the edge, unless the dock is already in plain
                // view under the cursor (nothing covers it there).
                if !self.dock.mouse_over() {
                    self.dock.snap_hidden();
                    // Show the hidden frame before raising the window, or
                    // the old, fully shown frame flashes above everything.
                    self.present();
                }
                self.apply_layering();
            }
        } else if self.dropping {
            if wanted {
                // Came back while it was sliding away: stay up.
                self.dropping = false;
                self.dock.set_tuck(false);
                self.away_since = None;
            } else {
                self.finish_drop();
            }
        } else if wanted {
            self.away_since = None;
        } else if now - *self.away_since.get_or_insert(now) >= delay {
            self.dropping = true;
            self.dock.set_tuck(true);
        }
    }

    /// Once a popped-up dock has slid out of sight, drops it behind windows
    /// and lets it slide back to its resting place there.
    fn finish_drop(&mut self) {
        if self.dropping && self.dock.is_hidden() {
            self.dropping = false;
            self.popped = false;
            self.edge_since = None;
            self.away_since = None;
            self.dock.set_tuck(false);
            self.apply_layering();
            self.animate();
        }
    }

    fn on_timer(&mut self) {
        if let Some(pacer) = &self.pacer {
            pacer.frame_handled();
        }
        self.redraw = false;
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        self.dock.tick(dt);
        if let Some(popup) = self.popup.as_mut().filter(|p| p.animating()) {
            popup.tick(dt);
            popup.present();
        }
        self.present();
        self.finish_drop();
        if !self.animating() && !self.redraw {
            if let Some(pacer) = &self.pacer {
                pacer.stop();
            }
            if self.timer_running {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_ID);
                }
                self.timer_running = false;
            }
        }
    }

    /// One frame of a `--screenshot` run. Returns true when the picture is saved.
    fn shot_frame(&mut self) -> bool {
        let now = Instant::now();
        PROFILE.with(|p| {
            if let Some((_, prof)) = p.borrow_mut().as_mut() {
                prof.parts.entry("time between frames").or_default().push((now - self.last_tick).as_secs_f64() * 1000.0);
            }
        });
        let dt = (now - self.last_tick).as_secs_f32().min(0.05);
        self.last_tick = now;
        // `--hover <n>` (with --screenshot): pretend the mouse rests on item n.
        if let Some(n) = shot_hover() {
            let p = self.dock.rest_point(n);
            self.dock.set_mouse_window(p);
        }
        self.dock.tick(dt);
        self.present();
        let Some((path, frames)) = self.shot.as_mut() else {
            return true;
        };
        *frames += 1;
        if *frames < SHOT_FRAMES {
            return false;
        }
        let path = path.clone();
        if let Err(err) = save_picture(&self.canvas, self.last_area, &path) {
            eprintln!("could not save {}: {err}", path.display());
        }
        true
    }

    fn open_folder(&mut self, index: usize) {
        self.close_popup();
        let Some(item) = self.dock.config.items.get(index).cloned() else {
            return;
        };
        let Some(rect) = self.dock.item_rect(index) else {
            return;
        };
        let origin = self.window_pos();
        let Some(anchor) = Rect::from_xywh(
            rect.x() + origin.x as f32,
            rect.y() + origin.y as f32,
            rect.width(),
            rect.height(),
        ) else {
            return;
        };
        let popup = Popup::open(popup::OpenArgs {
            instance: self.instance,
            folder_index: index,
            name: &item.name,
            folder: &item.path,
            view: item.view.unwrap_or(self.dock.config.settings.folder_view),
            edge: self.dock.edge(),
            theme: self.dock.theme().clone(),
            scale: self.dock.scale,
            font: self.dock.font(),
            label_color: self.dock.config.settings.label_color,
            anchor,
            work: self.work,
            order: &item.order,
            icons: &self.file_icons,
        });
        let missing = popup.as_ref().map(Popup::missing_icons).unwrap_or_default();
        if popup.is_some() {
            self.dock.open_folder = Some(index);
            self.dock.set_hold(true);
        }
        self.popup = popup;
        self.popup_tracking = false;
        match &self.loader {
            Some(loader) if !missing.is_empty() => loader.send_files(missing),
            Some(_) => {}
            // No loader threads: load them here instead.
            None => {
                for key in missing {
                    let icon = icons::file_icon(&key.path, key.px);
                    self.file_icon_loaded(key, icon);
                }
                if let Some(popup) = self.popup.as_mut() {
                    popup.present();
                }
                self.animate();
            }
        }
        self.present();
    }

    /// Keeps a loaded folder icon for next time. Returns the icon to hand to the popup.
    fn remember_file_icon(&mut self, key: icons::FileIconKey, icon: Option<Pixmap>) -> Option<std::rc::Rc<Pixmap>> {
        // Roughly 4–15 MB at most; starting over now and then is cheap.
        const MAX_CACHED: usize = 400;
        if self.file_icons.len() >= MAX_CACHED {
            self.file_icons.clear();
        }
        let icon = icon.map(std::rc::Rc::new);
        self.file_icons.insert(key, icon.clone());
        icon
    }

    /// A folder icon came back from the loader. Returns true if the open popup took it.
    fn file_icon_loaded(&mut self, key: icons::FileIconKey, icon: Option<Pixmap>) -> bool {
        let icon = self.remember_file_icon(key.clone(), icon);
        self.popup.as_mut().is_some_and(|p| p.icon_loaded(&key, icon))
    }

    fn close_popup(&mut self) {
        if let Some(loader) = &self.loader {
            loader.cancel_files();
        }
        if self.popup.take().is_some() {
            self.dock.open_folder = None;
            self.dock.set_hold(false);
            self.present();
            self.animate();
        }
    }

    /// Applies the end of a drag: move the item, or remove it if dropped off the dock.
    fn finish_drag(&mut self) {
        // end_drag has already moved or removed the item in the config.
        if self.dock.end_drag() {
            self.config_changed();
        } else {
            self.present();
        }
        self.animate();
        self.dock.set_hold(false);
    }
}

fn shot_hover() -> Option<usize> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == "--hover")?;
    args.get(i + 1)?.parse().ok()
}

/// Saves the shown part of the dock as a PNG, over a plain dark desktop
/// colour (the dock window itself is see-through around the shelf).
fn save_picture(canvas: &Pixmap, area: (u32, u32, u32, u32), path: &std::path::Path) -> std::result::Result<(), String> {
    let (x, y, w, h) = area;
    let rect = tiny_skia::IntRect::from_xywh(x as i32, y as i32, w.max(1), h.max(1)).ok_or("empty dock")?;
    let dock = canvas.clone_rect(rect).ok_or("dock outside its window")?;
    let mut out = Pixmap::new(dock.width(), dock.height()).ok_or("empty dock")?;
    let backdrop = tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(0.0, dock.height() as f32),
        vec![
            tiny_skia::GradientStop::new(0.0, tiny_skia::Color::from_rgba8(22, 46, 50, 255)),
            tiny_skia::GradientStop::new(1.0, tiny_skia::Color::from_rgba8(14, 30, 34, 255)),
        ],
        tiny_skia::SpreadMode::Pad,
        tiny_skia::Transform::identity(),
    )
    .ok_or("backdrop")?;
    let paint = tiny_skia::Paint {
        shader: backdrop,
        ..Default::default()
    };
    out.fill_rect(Rect::from_xywh(0.0, 0.0, out.width() as f32, out.height() as f32).ok_or("size")?, &paint, tiny_skia::Transform::identity(), None);
    out.draw_pixmap(0, 0, dock.as_ref(), &tiny_skia::PixmapPaint::default(), tiny_skia::Transform::identity(), None);
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    out.save_png(path).map_err(|e| e.to_string())
}

/// What a click on the dock asks for, carried out after the app borrow ends.
enum Click {
    Launch(DockItem, Option<String>),
    OpenFolder(usize),
    RecycleBin,
    Settings,
    Quit,
}

/// Carries out a click on an item (or "Open" from its menu). Done outside
/// the app borrow: ShellExecute can pump messages.
fn do_click(hwnd: HWND, click: Option<Click>) {
    match click {
        Some(Click::Launch(item, target)) => {
            let window = target.as_deref().and_then(running::find_window);
            match window {
                Some(window) => running::activate(window),
                None => launch_item(hwnd, &item, None),
            }
        }
        Some(Click::OpenFolder(index)) => {
            with_app(|app| app.open_folder(index));
        }
        Some(Click::RecycleBin) => launch(hwnd, "shell:RecycleBinFolder", "", "", SW_SHOWNORMAL),
        Some(Click::Settings) => open_settings(None),
        Some(Click::Quit) => quit(hwnd),
        None => {}
    }
}

fn click_item(app: &mut App, index: usize) -> Option<Click> {
    let item = app.dock.config.items.get(index)?.clone();
    if item.kind == ItemKind::Separator {
        return None;
    }
    // Clicking the open folder again closes it.
    if item.kind == ItemKind::Folder && app.popup.as_ref().is_some_and(|p| p.folder_index == index) {
        app.close_popup();
        return None;
    }
    if item.kind != ItemKind::Folder {
        app.close_popup();
    }
    app.dock.start_click(index);
    app.animate();
    Some(match item.kind {
        ItemKind::App => {
            let open_running = match item.open_running {
                OpenRunning::Always => true,
                OpenRunning::Never => false,
                OpenRunning::Global => app.dock.config.settings.open_running,
            };
            let target = app.dock.target(index).filter(|_| open_running).map(String::from);
            Click::Launch(item, target)
        }
        ItemKind::Folder => Click::OpenFolder(index),
        ItemKind::RecycleBin => Click::RecycleBin,
        ItemKind::Settings => Click::Settings,
        ItemKind::Quit => Click::Quit,
        ItemKind::Separator => return None,
    })
}

extern "system" fn dock_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            // Clicking the dock must not steal focus from the app you're using.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let (x, y) = dock_pos(lparam);
                with_app(|app| {
                    if !app.tracking_mouse {
                        track_leave(hwnd);
                        app.tracking_mouse = true;
                    }
                    // A held button that moves far enough becomes a drag,
                    // unless items are locked (hold Ctrl to override).
                    if let Some(press) = &app.press {
                        let far = (x - press.x).hypot(y - press.y) > 6.0 * app.dock.scale;
                        let locked = app.dock.config.settings.lock_items && !press.ctrl;
                        if app.dock.drag.is_none() && far && !locked {
                            if let Some(index) = press.index {
                                app.close_popup();
                                app.dock.set_hold(true);
                                app.dock.begin_drag(index, x, y);
                            }
                        }
                    }
                    if app.dock.drag.is_some() {
                        app.dock.update_drag(x, y);
                    }
                    let (w, h) = app.dock.window_size();
                    let inside = x >= 0.0
                        && y >= 0.0
                        && x < w as f32
                        && y < h as f32
                        && (app.dock.drag.is_some() || app.dock.hover_area_contains(x, y));
                    app.dock.set_mouse_window(inside.then_some((x, y)));
                    app.request_frame();
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_app(|app| {
                    app.tracking_mouse = false;
                    if app.dock.drag.is_none() {
                        app.dock.set_mouse_window(None);
                        app.animate();
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = dock_pos(lparam);
                let ctrl = wparam.0 & MK_CONTROL != 0;
                with_app(|app| {
                    app.press = Some(Press {
                        index: app.dock.item_at(x, y),
                        x,
                        y,
                        ctrl,
                    });
                });
                SetCapture(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = dock_pos(lparam);
                let click = with_app(|app| {
                    let press = app.press.take();
                    if app.dock.drag.is_some() {
                        app.finish_drag();
                        return None;
                    }
                    // A click is press and release on the same item.
                    let index = press?.index?;
                    if app.dock.item_at(x, y) != Some(index) {
                        return None;
                    }
                    click_item(app, index)
                })
                .flatten();
                let _ = ReleaseCapture();
                do_click(hwnd, click);
                LRESULT(0)
            }
            WM_MEASUREITEM if menu::measure(hwnd, lparam) => LRESULT(1),
            WM_DRAWITEM if menu::draw(lparam) => LRESULT(1),
            WM_CAPTURECHANGED => {
                // Capture taken away mid-drag (e.g. by a dialog): cancel the drag.
                with_app(|app| {
                    app.press = None;
                    if app.dock.drag.take().is_some() {
                        app.dock.set_hold(false);
                        app.present();
                    }
                });
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = dock_pos(lparam);
                show_menu(hwnd, x, y);
                LRESULT(0)
            }
            WM_DROPFILES => {
                on_drop(HDROP(wparam.0 as *mut c_void));
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_ID => {
                with_app(|app| app.on_timer());
                LRESULT(0)
            }
            loader::WM_LOADED => {
                with_app(|app| app.take_loaded());
                LRESULT(0)
            }
            frames::WM_FRAME => {
                let shot_done = with_app(|app| {
                    if app.shot.is_none() {
                        app.on_timer();
                        return false;
                    }
                    if let Some(pacer) = &app.pacer {
                        pacer.frame_handled();
                    }
                    app.shot_frame()
                })
                .unwrap_or(false);
                if shot_done {
                    quit(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == SHOT_ID => {
                let done = with_app(|app| app.shot_frame()).unwrap_or(true);
                if done {
                    let _ = KillTimer(hwnd, SHOT_ID);
                    quit(hwnd);
                }
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == POLL_ID => {
                with_app(|app| app.poll());
                LRESULT(0)
            }
            WM_HOTKEY if wparam.0 == HOTKEY_ID as usize => {
                with_app(|app| app.toggle_hidden());
                LRESULT(0)
            }
            // Whenever the dock moves in the stacking order, the blur follows
            // to stay right behind it.
            WM_WINDOWPOSCHANGED => {
                let pos = lparam.0 as *const WINDOWPOS;
                if !pos.is_null() && (*pos).flags.0 & SWP_NOZORDER.0 == 0 {
                    let blur = BLUR_HWND.with(|b| b.get());
                    if !blur.is_invalid() {
                        backdrop::restack(blur, hwnd);
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_WINDOWPOSCHANGING if KEEP_BOTTOM.with(|k| k.get()) => {
                let pos = lparam.0 as *mut WINDOWPOS;
                if !pos.is_null() {
                    keep_at_bottom(hwnd, &mut *pos);
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                with_app(|app| app.relayout());
                if msg == WM_SETTINGCHANGE {
                    // Covers turning "Transparency effects" on or off.
                    SetTimer(hwnd, REBLUR_ID, REBLUR_MS, None);
                }
                LRESULT(0)
            }
            WM_THEMECHANGED | WM_DWMCOMPOSITIONCHANGED => {
                SetTimer(hwnd, REBLUR_ID, REBLUR_MS, None);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            // Explorer (re)started: sent at sign-in and after it crashes.
            m if m != 0 && m == taskbar_created() => {
                SetTimer(hwnd, REBLUR_ID, REBLUR_MS, None);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == REBLUR_ID => {
                let _ = KillTimer(hwnd, REBLUR_ID);
                with_app(|app| app.rebuild_backdrop());
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == STARTUP_REBLUR_ID => {
                if PROCESS_START.with(|t| t.elapsed()) >= STARTUP_REBLUR_UNTIL {
                    let _ = KillTimer(hwnd, STARTUP_REBLUR_ID);
                }
                with_app(|app| app.rebuild_backdrop());
                LRESULT(0)
            }
            ipc::WM_RELOAD => {
                let started = Instant::now();
                // An icon just picked from a program in the settings window
                // gets its copy now. Unused copies are only cleared at start,
                // so "Undo changes" there can still go back to an older one.
                let mut config = config::load();
                if icons::adopt_icons(&mut config, false) {
                    config::save(&config);
                }
                with_app(|app| app.apply(config));
                PROFILE.with(|p| {
                    if let Some((_, prof)) = p.borrow_mut().as_mut() {
                        prof.reload.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                });
                LRESULT(0)
            }
            WM_CLOSE_POPUP => {
                with_app(|app| app.close_popup());
                LRESULT(0)
            }
            WM_HANDLE_DROP => {
                match PENDING_DROP.with(|p| p.borrow_mut().take()) {
                    Some((paths, dock::DropSpot::At(at))) => add_dropped(&paths, at),
                    Some((paths, dock::DropSpot::Into(index))) => {
                        let folder = with_app(|app| app.dock.config.items.get(index).map(|i| i.path.clone())).flatten();
                        if let Some(folder) = folder {
                            add_to_folder(&folder, &paths);
                        }
                    }
                    None => {}
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                quit(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PROFILE.with(|p| {
                    if let Some((path, prof)) = p.borrow().as_ref() {
                        prof.write(path);
                    }
                });
                let _ = RevokeDragDrop(hwnd);
                with_app(|app| app.popup = None);
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

extern "system" fn popup_wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let post_close = || unsafe {
        let _ = PostMessageW(DOCK_HWND.with(|h| h.get()), WM_CLOSE_POPUP, WPARAM(0), LPARAM(0));
    };
    unsafe {
        match msg {
            WM_MOUSEMOVE => {
                let pos = mouse_pos(lparam);
                with_app(|app| {
                    if !app.popup_tracking {
                        track_leave(hwnd);
                        app.popup_tracking = true;
                    }
                    if let Some(popup) = app.popup.as_mut().filter(|p| p.hwnd == hwnd) {
                        let held = wparam.0 & MK_LBUTTON != 0;
                        if held && popup.drag_to(pos.0, pos.1) {
                            popup.present();
                        } else if popup.set_hover(Some(pos)) {
                            popup.present();
                        }
                    }
                    app.animate();
                });
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = mouse_pos(lparam);
                with_app(|app| {
                    if let Some(popup) = app.popup.as_mut().filter(|p| p.hwnd == hwnd) {
                        popup.press(x, y);
                        SetCapture(hwnd);
                    }
                });
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                with_app(|app| {
                    if let Some(popup) = app.popup.as_mut().filter(|p| p.hwnd == hwnd && p.dragging()) {
                        popup.cancel_drag();
                        popup.present();
                    }
                    app.animate();
                });
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                with_app(|app| {
                    app.popup_tracking = false;
                    if let Some(popup) = app.popup.as_mut().filter(|p| p.hwnd == hwnd) {
                        if popup.set_hover(None) {
                            popup.present();
                        }
                    }
                });
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let (x, y) = mouse_pos(lparam);
                // Letting go of a dragged entry puts it in its new spot.
                let dragged = with_app(|app| {
                    let popup = app.popup.as_mut().filter(|p| p.hwnd == hwnd)?;
                    let was_dragging = popup.dragging();
                    if let Some(order) = popup.release() {
                        let index = popup.folder_index;
                        popup.present();
                        if let Some(item) = app.dock.config.items.get_mut(index) {
                            item.order = order;
                            // Just save: applying would close the popup.
                            config::save(&app.dock.config);
                        }
                    } else if was_dragging {
                        popup.present();
                    }
                    app.animate();
                    Some(was_dragging)
                })
                .flatten()
                .unwrap_or(false);
                let _ = ReleaseCapture();
                if dragged {
                    return LRESULT(0);
                }
                let target = with_app(|app| app.popup.as_ref().and_then(|p| p.click(x, y))).flatten();
                if let Some(path) = target {
                    with_app(|app| app.close_popup());
                    launch(HWND::default(), &path, "", "", SW_SHOWNORMAL);
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = mouse_pos(lparam);
                popup_menu(hwnd, x, y);
                LRESULT(0)
            }
            WM_MEASUREITEM if menu::measure(hwnd, lparam) => LRESULT(1),
            WM_DRAWITEM if menu::draw(lparam) => LRESULT(1),
            WM_MOUSEWHEEL => {
                let notches = ((wparam.0 >> 16) & 0xffff) as u16 as i16 as i32 / 120;
                with_app(|app| {
                    if let Some(popup) = app.popup.as_mut() {
                        if popup.scroll(notches) {
                            popup.set_hover(None);
                            popup.present();
                        }
                    }
                });
                LRESULT(0)
            }
            WM_ACTIVATE => {
                // Clicking anywhere outside the popup takes focus away from it.
                if (wparam.0 & 0xffff) as u32 == WA_INACTIVE {
                    post_close();
                }
                LRESULT(0)
            }
            WM_KEYDOWN if wparam.0 == VK_ESCAPE.0 as usize => {
                post_close();
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Right-clicking an entry in an open dock folder: take it out (its
/// shortcut goes to the Recycle Bin, never the app or file it points to).
/// Linked folders are the user's own, so they get no menu.
fn popup_menu(hwnd: HWND, x: f32, y: f32) {
    const CMD_REMOVE: usize = 1;
    const CMD_ADD: usize = 2;
    let Some((entry, index, folder)) = with_app(|app| {
        let popup = app.popup.as_ref().filter(|p| p.hwnd == hwnd)?;
        let folder = app.dock.config.items.get(popup.folder_index)?.path.clone();
        Some((popup.entry_at(x, y), popup.folder_index, folder))
    })
    .flatten() else {
        return;
    };
    if !driftdock::folders::is_owned(&folder) {
        return;
    }
    let Some(menu) = menu::Menu::new() else { return };
    if entry.is_some() {
        menu.item(CMD_REMOVE, "Remove from Folder");
        menu.separator();
    }
    menu.item(CMD_ADD, "Add Apps...");
    let cmd = menu.show(hwnd);
    match (cmd, entry) {
        (CMD_REMOVE, Some(entry)) => {
            if shortcut::recycle(&entry) {
                // Show the folder again without it, and redraw its icon.
                with_app(|app| {
                    if let Some(item) = app.dock.config.items.get_mut(index) {
                        let name = std::path::Path::new(&entry).file_name().map(|n| n.to_string_lossy().to_lowercase());
                        item.order.retain(|o| Some(o.to_lowercase()) != name);
                    }
                    app.config_changed();
                    app.open_folder(index);
                });
            }
        }
        (CMD_ADD, _) => {
            with_app(|app| app.close_popup());
            run_settings(&["--add-app".into(), "--into".into(), config::expand_env(&folder)]);
        }
        _ => {}
    }
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

/// The message Explorer sends every window when it starts and the taskbar
/// appears (0 if Windows couldn't give us one).
fn taskbar_created() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// A mouse position on the dock window, in canvas pixels. The window only
/// covers the part of the canvas that holds the dock, so its own coordinates
/// are offset by where that part starts.
fn dock_pos(lparam: LPARAM) -> (f32, f32) {
    let (x, y) = mouse_pos(lparam);
    let (sx, sy) = with_app(|app| app.surface.shown).unwrap_or((0, 0));
    (x + sx as f32, y + sy as f32)
}

fn mouse_pos(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xffff) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xffff) as u16 as i16;
    (x as f32, y as f32)
}

/// The chosen monitor's desktop area (without the taskbar) and its display scale.
fn monitor_area(setting: u32) -> (RECT, f32) {
    match monitors::pick(setting) {
        Some(m) => (m.work, monitor_scale(m.handle)),
        None => {
            let mut rect = RECT::default();
            unsafe {
                let _ = SystemParametersInfoW(
                    SPI_GETWORKAREA,
                    0,
                    Some(&mut rect as *mut _ as *mut c_void),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                );
            }
            (rect, 1.0)
        }
    }
}

fn monitor_scale(monitor: HMONITOR) -> f32 {
    let (mut x, mut y) = (0u32, 0u32);
    match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) } {
        Ok(()) if x > 0 => x as f32 / 96.0,
        _ => 1.0,
    }
}

/// Length of the work-area side the dock runs along.
fn edge_length(work: &RECT, edge: Edge) -> u32 {
    let len = if edge.is_vertical() {
        work.bottom - work.top
    } else {
        work.right - work.left
    };
    len.max(1) as u32
}

fn recycle_bin_full() -> bool {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.is_ok() && info.i64NumItems > 0
}

/// Launches an item with its arguments, start-in folder and window state.
/// `args` replaces the item's own arguments (used when files are dropped on it).
fn launch_item(hwnd: HWND, item: &DockItem, args: Option<&str>) {
    let show = match item.run {
        RunMode::Normal => SW_SHOWNORMAL,
        RunMode::Maximized => SW_SHOWMAXIMIZED,
        RunMode::Minimized => SW_SHOWMINNOACTIVE,
    };
    launch(hwnd, &item.path, args.unwrap_or(&item.args), &item.start_in, show);
}

fn launch(hwnd: HWND, path: &str, args: &str, start_in: &str, show: SHOW_WINDOW_CMD) {
    let path = config::expand_env(path);
    let args = config::expand_env(args);
    let start_in = config::expand_env(start_in);
    let file = HSTRING::from(path.as_str());
    let params = HSTRING::from(args.as_str());
    let dir = if start_in.trim().is_empty() {
        std::path::Path::new(&path)
            .parent()
            .filter(|p| p.is_dir())
            .map(|p| HSTRING::from(p.as_os_str()))
    } else {
        Some(HSTRING::from(start_in.as_str()))
    };
    let result = unsafe {
        ShellExecuteW(
            hwnd,
            w!("open"),
            &file,
            if args.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) },
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            show,
        )
    };
    // ShellExecute reports errors as values <= 32.
    if result.0 as isize <= 32 {
        eprintln!("could not launch {path} (code {})", result.0 as isize);
    }
}

/// Starts the settings window, which lives next to the dock executable,
/// optionally opened on one item.
fn open_settings(item: Option<usize>) {
    let args = item.map(|i| vec!["--item".into(), i.to_string()]).unwrap_or_default();
    run_settings(&args);
}

/// Puts a shortcut to each of `paths` in the dock folder at `folder` (the
/// files themselves stay where they are), then redraws the dock so the
/// folder's icon shows them.
fn add_to_folder(folder: &str, paths: &[String]) {
    let dir = std::path::PathBuf::from(config::expand_env(folder));
    let mut added = Vec::new();
    for p in paths {
        let name = driftdock::folders::display_name(std::path::Path::new(p));
        match shortcut::add_to_folder(&dir, p, &name) {
            Ok(file) => added.extend(file.file_name().map(|n| n.to_string_lossy().into_owned())),
            Err(err) => eprintln!("could not add {p} to {}: {err}", dir.display()),
        }
    }
    with_app(|app| {
        // A folder arranged by hand keeps the new ones at its end.
        let key = dir.to_string_lossy().to_lowercase();
        for item in &mut app.dock.config.items {
            if config::expand_env(&item.path).to_lowercase() == key && !item.order.is_empty() {
                item.order.extend(added.iter().cloned());
            }
        }
        app.config_changed();
    });
}

/// Starts the settings program, which lives next to the dock executable.
fn run_settings(args: &[String]) {
    let Some(exe) = std::env::current_exe()
        .ok()
        .map(|p| p.with_file_name("driftdock-settings.exe"))
    else {
        return;
    };
    if let Err(err) = std::process::Command::new(&exe).args(args).spawn() {
        eprintln!("could not start {}: {err}", exe.display());
        let text = settings_error(&exe, &err);
        // On its own thread, so the dock keeps working while it's open.
        std::thread::spawn(move || unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(text),
                w!("DriftDock"),
                MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND,
            );
        });
    }
}

/// Says why the settings program didn't start. Windows can refuse it even
/// though the dock itself runs: Smart App Control and antivirus programs judge
/// each program file separately.
fn settings_error(exe: &std::path::Path, err: &std::io::Error) -> String {
    let why = match err.raw_os_error() {
        // ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION and _REPUTATION_*.
        Some(4551 | 4556..=4559 | 4580..=4582) => {
            "Windows blocked it. Smart App Control, or a policy on this PC, doesn't allow \
             programs it doesn't recognise."
        }
        // ERROR_ACCESS_DISABLED_BY_POLICY
        Some(1260) => "A policy on this PC blocks it.",
        // ERROR_VIRUS_INFECTED, ERROR_VIRUS_DELETED
        Some(225 | 226) => "Your antivirus program blocked it.",
        // ERROR_FILE_NOT_FOUND
        Some(2) => {
            "The file is missing. An antivirus program may have removed it; installing \
             DriftDock again puts it back."
        }
        _ => "Windows couldn't start it.",
    };
    format!("Dock Settings couldn't open.\n\n{why}\n\n{}\n{err}", exe.display())
}

struct MenuInfo {
    index: Option<usize>,
    item: Option<DockItem>,
    insert_at: usize,
    autohide: bool,
    locked: bool,
    edge: Edge,
    default_view: FolderView,
}

fn show_menu(hwnd: HWND, x: f32, y: f32) {
    let Some(info) = with_app(|app| {
        let index = app.dock.item_at(x, y);
        // Keep the dock up while the menu is open, even though the mouse leaves it.
        app.dock.set_hold(true);
        let s = &app.dock.config.settings;
        MenuInfo {
            index,
            item: index.map(|i| app.dock.config.items[i].clone()),
            insert_at: app.dock.insert_index(x, y),
            autohide: s.autohide,
            locked: s.lock_items,
            edge: s.position,
            default_view: s.folder_view,
        }
    }) else {
        return;
    };

    // What a right-click offers depends on what's under it: an item gets
    // its own few actions, with everything about the dock as a whole
    // tucked into "Dock"; an empty part of the dock gets those directly.
    let cmd = (|| {
        let menu = menu::Menu::new()?;
        match &info.item {
            None => dock_menu_items(&menu, &info)?,
            Some(item) if item.is_separator() => {
                menu.item(CMD_DELETE, "Remove Separator");
                menu.separator();
                let dock = menu::Menu::new()?;
                dock_menu_items(&dock, &info)?;
                menu.submenu("Dock", dock);
            }
            Some(item) => {
                menu.default_item(CMD_OPEN, "Open");
                match item.kind {
                    ItemKind::App => {
                        if file_location(item).is_some() {
                            menu.item(CMD_OPEN_LOCATION, "Open File Location");
                        }
                    }
                    ItemKind::Folder => {
                        // A folder made on the dock is filled from here; a
                        // linked one (Downloads…) is the user's own.
                        if driftdock::folders::is_owned(&item.path) {
                            menu.item(CMD_FOLDER_ADD_APP, "Add Apps...");
                        }
                        let views = menu::Menu::new()?;
                        let current = item.view.unwrap_or(info.default_view);
                        for (k, view) in FolderView::ALL.iter().enumerate() {
                            views.check(CMD_VIEW + k, view.label(), *view == current);
                        }
                        menu.submenu("View As", views);
                        menu.item(CMD_FOLDER_EXPLORE, "Open in Explorer");
                    }
                    ItemKind::RecycleBin => menu.item(CMD_EMPTY_BIN, "Empty Recycle Bin"),
                    _ => {}
                }
                menu.separator();
                let edit = if item.kind == ItemKind::Folder { "Edit Folder..." } else { "Edit Item..." };
                menu.item(CMD_ICON_SETTINGS, edit);
                menu.item(CMD_DELETE, "Remove from Dock");
                menu.separator();
                let dock = menu::Menu::new()?;
                dock_menu_items(&dock, &info)?;
                menu.submenu("Dock", dock);
            }
        }
        // Not shown by the dock itself: that would bring it to the front, and
        // the desktop it belongs to with it.
        Some(menu.show(menu::host()?))
    })()
    .unwrap_or(0);
    with_app(|app| {
        app.dock.set_hold(false);
        app.animate();
    });

    // Edits an item, as long as it's still the one the menu was opened on
    // (a file dialog gives the settings window time to change things).
    let edit_item = |f: &mut dyn FnMut(&mut DockItem)| {
        with_app(|app| {
            let (Some(i), Some(item)) = (info.index, &info.item) else { return };
            if app.dock.config.items.get(i) == Some(item) {
                f(&mut app.dock.config.items[i]);
                app.config_changed();
            }
        });
    };
    let insert = |item: DockItem| {
        with_app(|app| {
            let at = info.insert_at.min(app.dock.config.items.len());
            app.dock.config.items.insert(at, item);
            app.config_changed();
        });
    };

    match cmd {
        0 => {}
        CMD_OPEN => {
            if let Some(index) = info.index {
                let click = with_app(|app| click_item(app, index)).flatten();
                do_click(hwnd, click);
            }
        }
        CMD_OPEN_LOCATION => {
            if let Some(path) = info.item.as_ref().and_then(file_location) {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{path}\"")).spawn();
            }
        }
        CMD_DELETE => {
            with_app(|app| {
                if let (Some(i), Some(item)) = (info.index, &info.item) {
                    if app.dock.config.items.get(i) == Some(item) {
                        app.dock.config.items.remove(i);
                        app.config_changed();
                    }
                }
            });
        }
        CMD_ICON_SETTINGS => open_settings(info.index),
        CMD_EMPTY_BIN => unsafe {
            // Windows asks for confirmation itself.
            let _ = SHEmptyRecycleBinW(hwnd, PCWSTR::null(), 0);
            with_app(|app| {
                if app.dock.set_bin_full(recycle_bin_full()) {
                    app.present();
                }
            });
        },
        CMD_ADD_APP => run_settings(&["--add-app".into(), "--at".into(), info.insert_at.to_string()]),
        CMD_ADD_FOLDER => run_settings(&["--new-folder".into(), "--at".into(), info.insert_at.to_string()]),
        CMD_FOLDER_ADD_APP => {
            if let Some(item) = &info.item {
                run_settings(&["--add-app".into(), "--into".into(), config::expand_env(&item.path)]);
            }
        }
        CMD_FOLDER_EXPLORE => {
            if let Some(item) = &info.item {
                let _ = std::process::Command::new("explorer").arg(config::expand_env(&item.path)).spawn();
            }
        }
        CMD_LINK_FOLDER => {
            if let Some(path) = rfd::FileDialog::new().set_title("Link a folder to the dock").pick_folder() {
                insert(DockItem::adopt(&path.to_string_lossy()));
            }
        }
        CMD_ADD_SEPARATOR => insert(DockItem::separator()),
        CMD_ADD_BIN => insert(DockItem::special(ItemKind::RecycleBin)),
        CMD_ADD_SETTINGS => insert(DockItem::special(ItemKind::Settings)),
        CMD_SETTINGS => open_settings(None),
        CMD_AUTOHIDE => {
            with_app(|app| {
                app.dock.config.settings.autohide = !info.autohide;
                app.config_changed();
            });
        }
        CMD_LOCK => {
            with_app(|app| {
                app.dock.config.settings.lock_items = !info.locked;
                app.config_changed();
            });
        }
        CMD_QUIT => quit(hwnd),
        c if (CMD_POSITION..CMD_POSITION + Edge::ALL.len()).contains(&c) => {
            with_app(|app| {
                app.dock.config.settings.position = Edge::ALL[c - CMD_POSITION];
                app.config_changed();
            });
        }
        c if (CMD_VIEW..CMD_VIEW + FolderView::ALL.len()).contains(&c) => {
            edit_item(&mut |item| item.view = Some(FolderView::ALL[c - CMD_VIEW]));
        }
        _ => {}
    }
}

/// Everything about the dock as a whole: adding to it, where it sits,
/// hiding and locking, its settings, quitting.
fn dock_menu_items(menu: &menu::Menu, info: &MenuInfo) -> Option<()> {
    menu.item(CMD_ADD_APP, "Add App...");
    menu.item(CMD_ADD_FOLDER, "New Folder...");
    // Things added now and then, kept out of the way.
    let more = menu::Menu::new()?;
    more.item(CMD_ADD_SEPARATOR, "Separator");
    more.item(CMD_LINK_FOLDER, "Link Existing Folder...");
    more.item(CMD_ADD_BIN, "Recycle Bin");
    more.item(CMD_ADD_SETTINGS, "Dock Settings Icon");
    menu.submenu("More Items", more);
    menu.separator();
    let positions = menu::Menu::new()?;
    for (k, edge) in Edge::ALL.iter().enumerate() {
        positions.check(CMD_POSITION + k, edge.label(), *edge == info.edge);
    }
    menu.submenu("Position", positions);
    menu.check(CMD_AUTOHIDE, "Auto-hide", info.autohide);
    menu.check(CMD_LOCK, "Lock Items", info.locked);
    menu.separator();
    menu.item(CMD_SETTINGS, "Dock Settings...");
    menu.item(CMD_QUIT, "Quit DriftDock");
    Some(())
}

/// The file "Open File Location" shows for an app: a shortcut's program,
/// or the item's own file. None for a Store app, which has no file.
fn file_location(item: &DockItem) -> Option<String> {
    let path = config::expand_env(&item.path);
    if path.to_ascii_lowercase().starts_with("shell:") {
        return None;
    }
    running::resolve_target(&path)
        .filter(|t| std::path::Path::new(t).exists())
        .or_else(|| std::path::Path::new(&path).exists().then_some(path))
}

/// Files dropped with plain WM_DROPFILES, used when the OLE drop target
/// couldn't be registered.
fn on_drop(hdrop: HDROP) {
    let mut pt = POINT::default();
    let paths = unsafe {
        let _ = DragQueryPoint(hdrop, &mut pt);
        let paths = hdrop_paths(hdrop);
        DragFinish(hdrop);
        paths
    };
    let (sx, sy) = with_app(|app| app.surface.shown).unwrap_or((0, 0));
    let (x, y) = ((pt.x + sx) as f32, (pt.y + sy) as f32);
    if let Some(at) = with_app(|app| app.dock.drop_index(x, y)) {
        add_dropped(&paths, at);
    }
}

/// The file paths held by a drop handle.
unsafe fn hdrop_paths(hdrop: HDROP) -> Vec<String> {
    unsafe {
        let count = DragQueryFileW(hdrop, u32::MAX, None);
        (0..count)
            .map(|i| {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                String::from_utf16_lossy(&buf[..len])
            })
            .collect()
    }
}

/// Files dropped on the dock are added to it, before `at` items.
fn add_dropped(paths: &[String], at: usize) {
    if paths.is_empty() {
        return;
    }
    with_app(|app| {
        app.dock.insert_dropped(at, paths.iter().map(|p| DockItem::adopt(p)).collect());
        app.config_changed();
        app.animate();
    });
}

/// Takes files dragged over the dock from Explorer or any other program,
/// showing where they'll land while the drag is on.
#[implement(IDropTarget)]
struct DropTarget {
    hwnd: HWND,
    /// The files being dragged, read once when the drag comes in.
    paths: RefCell<Vec<String>>,
}

impl DropTarget {
    /// Moves the drop gap to the cursor and says what dropping would do.
    fn over(&self, pt: &POINTL, effect: *mut DROPEFFECT) {
        let at = with_app(|app| {
            // The canvas's top-left on screen; the window shows part of it.
            let origin = app.window_pos();
            let (x, y) = ((pt.x - origin.x) as f32, (pt.y - origin.y) as f32);
            let at = app.dock.drag_files_over(x, y);
            app.present();
            app.animate();
            at
        })
        .flatten();
        if effect.is_null() {
            return;
        }
        // Adding to the dock only links to the file. Never "move", which
        // would let the program it came from delete it.
        unsafe {
            let allowed = *effect;
            *effect = if at.is_none() {
                DROPEFFECT_NONE
            } else {
                [DROPEFFECT_LINK, DROPEFFECT_COPY]
                    .into_iter()
                    .find(|e| allowed.0 & e.0 != 0)
                    .unwrap_or(DROPEFFECT_NONE)
            };
        }
    }
}

/// The file paths in a dragged data object, if it carries files.
fn data_paths(data: Option<&IDataObject>) -> Vec<String> {
    let Some(data) = data else {
        return Vec::new();
    };
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let paths = hdrop_paths(HDROP(medium.u.hGlobal.0));
        ReleaseStgMedium(&mut medium);
        paths
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Option<&IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = data_paths(data);
        if !paths.is_empty() {
            with_app(|app| app.dock.drag_files_enter(&paths));
        }
        *self.paths.borrow_mut() = paths;
        self.over(pt, effect);
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.over(pt, effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.paths.borrow_mut().clear();
        with_app(|app| {
            app.dock.drag_files_leave();
            app.present();
            app.animate();
        });
        Ok(())
    }

    fn Drop(
        &self,
        _data: Option<&IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.over(pt, effect);
        let paths = std::mem::take(&mut *self.paths.borrow_mut());
        let at = with_app(|app| {
            let at = app.dock.take_drop();
            // The cursor is still on the dock; let it shrink back once it leaves.
            track_leave(app.hwnd);
            app.tracking_mouse = true;
            app.present();
            app.animate();
            at
        })
        .flatten();
        if let Some(at) = at.filter(|_| !paths.is_empty()) {
            PENDING_DROP.with(|p| *p.borrow_mut() = Some((paths, at)));
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_HANDLE_DROP, WPARAM(0), LPARAM(0));
            }
        }
        Ok(())
    }
}
