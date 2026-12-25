//! The dock's right-click menus, in the settings window's dark colours.
//!
//! They're ordinary Windows menus (so keyboard use, submenus and closing
//! behave as usual), with each entry drawn here: the window that shows a
//! menu passes its WM_MEASUREITEM and WM_DRAWITEM messages to `measure` and
//! `draw`. Windows draws the frame round it, given the settings window's
//! border colour as each menu window opens.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CreateFontIndirectW, CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, ExcludeClipRect, FillRect, FrameRect, GetDC,
    GetStockObject, GetTextExtentPoint32W, GetWindowDC, HBRUSH, HDC, HFONT, HGDIOBJ, NULL_PEN, ReleaseDC,
    RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CWPRETSTRUCT, CallNextHookEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetClassNameW, GetClientRect,
    GetCursorPos, GetWindowRect, HMENU, PRF_NONCLIENT, WM_NCDESTROY, WM_NCPAINT, WM_PRINT,
    MENU_ITEM_FLAGS, MENUINFO, MF_OWNERDRAW, MF_POPUP, MF_SEPARATOR, MIM_BACKGROUND, NONCLIENTMETRICSW,
    SPI_GETNONCLIENTMETRICS, SetForegroundWindow, SetMenuInfo, SetWindowsHookExW, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    RegisterClassW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, TrackPopupMenu, UnhookWindowsHookEx,
    WH_CALLWNDPROCRET, WM_CREATE, WM_DRAWITEM, WM_MEASUREITEM, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCSTR, PCWSTR, w};

// The settings window's colours.
const BACKGROUND: (u8, u8, u8) = (28, 31, 37);
const HOT: (u8, u8, u8) = (38, 48, 61);
const TEXT: (u8, u8, u8) = (232, 234, 237);
const HOT_TEXT: (u8, u8, u8) = (255, 255, 255);
const MUTED: (u8, u8, u8) = (154, 161, 173);
const DIVIDER: (u8, u8, u8) = (48, 53, 62);
const BORDER: (u8, u8, u8) = (42, 46, 54);
const ACCENT: (u8, u8, u8) = (124, 196, 255);

fn rgb((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Plain,
    /// What a click on the item does too, in bold.
    Default,
    /// Ticked.
    Checked,
    /// Opens a submenu.
    Submenu,
    Separator,
}

struct Entry {
    text: Vec<u16>,
    style: Style,
}

/// Glyphs drawn with Windows' icon font.
const CHECK: &str = "\u{E73E}";
const CHEVRON: &str = "\u{E76C}";

/// Fonts for one DPI: the menu font, its bold, and the icon font.
struct Fonts {
    dpi: u32,
    text: HFONT,
    bold: HFONT,
    icons: HFONT,
}

thread_local! {
    /// The entries of the menu being shown; each item's data is its place here plus one.
    static ENTRIES: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
    static FONTS: RefCell<Option<Fonts>> = const { RefCell::new(None) };
    static BRUSHES: RefCell<Option<[HBRUSH; 3]>> = const { RefCell::new(None) };
}

/// Background, highlight and divider brushes, made once and kept.
fn brushes() -> [HBRUSH; 3] {
    BRUSHES.with(|b| {
        *b.borrow_mut().get_or_insert_with(|| unsafe {
            [CreateSolidBrush(rgb(BACKGROUND)), CreateSolidBrush(rgb(HOT)), CreateSolidBrush(rgb(DIVIDER))]
        })
    })
}

/// Asks Windows to draw this program's menus dark (their frame, shadow and
/// corners). It's what Windows' own dark apps use; on a Windows without it,
/// menus keep a light frame round the dark entries.
pub fn prefer_dark() {
    unsafe {
        let Ok(uxtheme) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        // SetPreferredAppMode(ForceDark) and FlushMenuThemes, by number only.
        if let Some(set_mode) = GetProcAddress(uxtheme, PCSTR(135 as *const u8)) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            set_mode(2);
        }
        if let Some(flush) = GetProcAddress(uxtheme, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

/// A right-click menu being put together.
pub struct Menu(HMENU);

impl Menu {
    pub fn new() -> Option<Menu> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND,
                hbrBack: brushes()[0],
                ..Default::default()
            };
            let _ = SetMenuInfo(menu, &info);
            Some(Menu(menu))
        }
    }

    fn push(&self, flags: MENU_ITEM_FLAGS, id: usize, text: &str, style: Style) {
        let data = ENTRIES.with(|e| {
            let mut e = e.borrow_mut();
            e.push(Entry { text: text.encode_utf16().collect(), style });
            e.len()
        });
        unsafe {
            let _ = AppendMenuW(self.0, flags | MF_OWNERDRAW, id, PCWSTR(data as *const u16));
        }
    }

    pub fn item(&self, id: usize, text: &str) {
        self.push(MENU_ITEM_FLAGS(0), id, text, Style::Plain);
    }

    /// The item a click on the icon does too, shown in bold.
    pub fn default_item(&self, id: usize, text: &str) {
        self.push(MENU_ITEM_FLAGS(0), id, text, Style::Default);
    }

    /// An item with a tick when `on`.
    pub fn check(&self, id: usize, text: &str, on: bool) {
        self.push(MENU_ITEM_FLAGS(0), id, text, if on { Style::Checked } else { Style::Plain });
    }

    pub fn separator(&self) {
        self.push(MF_SEPARATOR, 0, "", Style::Separator);
    }

    pub fn submenu(&self, text: &str, sub: Menu) {
        self.push(MF_POPUP, sub.0.0 as usize, text, Style::Submenu);
    }

    /// Shows the menu at the cursor and returns the id picked, or 0.
    pub fn show(self, owner: HWND) -> usize {
        unsafe {
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            // Needed so the menu closes when you click elsewhere.
            let _ = SetForegroundWindow(owner);
            // Watches for the menu's windows being made, to colour their frames.
            let hook = SetWindowsHookExW(WH_CALLWNDPROCRET, Some(frame_hook), None, GetCurrentThreadId()).ok();
            let cmd = TrackPopupMenu(self.0, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, owner, None);
            if let Some(hook) = hook {
                let _ = UnhookWindowsHookEx(hook);
            }
            // Destroying the menu also destroys its submenus.
            let _ = DestroyMenu(self.0);
            ENTRIES.with(|e| e.borrow_mut().clear());
            cmd.0 as usize
        }
    }
}

thread_local! {
    static HOST: Cell<HWND> = Cell::new(HWND::default());
}

/// An invisible window, at the cursor, to show menus for the dock. (At the
/// cursor so it takes that monitor's scale.)
pub fn host() -> Option<HWND> {
    extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_MEASUREITEM if measure(hwnd, lparam) => LRESULT(1),
            WM_DRAWITEM if draw(lparam) => LRESULT(1),
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }
    const CLASS: PCWSTR = w!("DriftDockMenuHost");
    unsafe {
        if HOST.get().is_invalid() {
            let instance = GetModuleHandleW(None).ok()?.into();
            RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                lpfnWndProc: Some(wndproc),
                ..Default::default()
            });
            HOST.set(CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, instance, None).ok()?);
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetWindowPos(HOST.get(), None, pt.x, pt.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        Some(HOST.get())
    }
}

/// Catches each menu window (and submenu window) as it's made, to give it
/// the settings window's frame: Windows otherwise paints a light outline
/// round every menu, whatever its theme.
unsafe extern "system" fn frame_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 {
            let message = &*(lparam.0 as *const CWPRETSTRUCT);
            if message.message == WM_CREATE {
                let mut class = [0u16; 16];
                let len = GetClassNameW(message.hwnd, &mut class) as usize;
                // "#32768" is the class of every menu window.
                if String::from_utf16_lossy(&class[..len]) == "#32768" {
                    let hwnd = message.hwnd;
                    // Windows 11's rounded corners, with the outline it draws
                    // along them in the settings window's border colour.
                    let corners = DWMWCP_ROUNDSMALL;
                    let _ = DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_WINDOW_CORNER_PREFERENCE,
                        &corners as *const _ as *const _,
                        size_of_val(&corners) as u32,
                    );
                    let border = rgb(BORDER);
                    let _ = DwmSetWindowAttribute(
                        hwnd,
                        DWMWA_BORDER_COLOR,
                        &border as *const COLORREF as *const _,
                        size_of::<COLORREF>() as u32,
                    );
                    let _ = SetWindowSubclass(hwnd, Some(menu_window), 1, 0);
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }
}

/// A menu window's own handling, with its frame painted over in the
/// settings colours: when it's drawn (WM_NCPAINT) and when Windows takes a
/// picture of it for the fade-in (WM_PRINT).
unsafe extern "system" fn menu_window(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        let result = DefSubclassProc(hwnd, msg, wparam, lparam);
        match msg {
            WM_NCPAINT => {
                let dc = GetWindowDC(hwnd);
                paint_frame(hwnd, dc);
                ReleaseDC(hwnd, dc);
            }
            WM_PRINT if lparam.0 as i32 & PRF_NONCLIENT != 0 => paint_frame(hwnd, HDC(wparam.0 as *mut _)),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(menu_window), 1);
            }
            _ => {}
        }
        result
    }
}

/// Paints the part of a menu window outside its entries: the background
/// colour, with a one-pixel edge in the border colour.
fn paint_frame(hwnd: HWND, dc: HDC) {
    unsafe {
        let mut window = RECT::default();
        let mut client = RECT::default();
        if GetWindowRect(hwnd, &mut window).is_err() || GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
        // Where the entries start, measured from the window's corner.
        let mut origin = POINT::default();
        let _ = ClientToScreen(hwnd, &mut origin);
        let (dx, dy) = (origin.x - window.left, origin.y - window.top);
        let whole = RECT { left: 0, top: 0, right: window.right - window.left, bottom: window.bottom - window.top };
        let saved = SaveDC(dc);
        ExcludeClipRect(dc, dx, dy, dx + client.right, dy + client.bottom);
        let [background, _, _] = brushes();
        FillRect(dc, &whole, background);
        let edge = CreateSolidBrush(rgb(BORDER));
        FrameRect(dc, &whole, edge);
        let _ = DeleteObject(HGDIOBJ(edge.0));
        let _ = RestoreDC(dc, saved);
    }
}

/// The fonts for `dpi`, made the first time and when the DPI changes.
fn fonts(dpi: u32) -> Option<(HFONT, HFONT, HFONT)> {
    FONTS.with(|f| {
        let mut f = f.borrow_mut();
        if f.as_ref().is_none_or(|fonts| fonts.dpi != dpi) {
            unsafe {
                let mut metrics = NONCLIENTMETRICSW {
                    cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
                    ..Default::default()
                };
                SystemParametersInfoForDpi(
                    SPI_GETNONCLIENTMETRICS.0,
                    metrics.cbSize,
                    Some(&mut metrics as *mut _ as *mut _),
                    0,
                    dpi,
                )
                .ok()?;
                let mut text = metrics.lfMenuFont;
                let mut bold = text;
                bold.lfWeight = 600;
                let mut icons = text;
                icons.lfWeight = 400;
                icons.lfHeight = -((11 * dpi) as i32 / 96);
                let face = if driftdock::fonts::families().iter().any(|n| n == "Segoe Fluent Icons") {
                    "Segoe Fluent Icons"
                } else {
                    "Segoe MDL2 Assets"
                };
                icons.lfFaceName = [0; 32];
                for (slot, c) in icons.lfFaceName.iter_mut().zip(face.encode_utf16()) {
                    *slot = c;
                }
                text.lfQuality = windows::Win32::Graphics::Gdi::CLEARTYPE_QUALITY;
                if let Some(old) = f.take() {
                    for font in [old.text, old.bold, old.icons] {
                        let _ = DeleteObject(HGDIOBJ(font.0));
                    }
                }
                *f = Some(Fonts {
                    dpi,
                    text: CreateFontIndirectW(&text),
                    bold: CreateFontIndirectW(&bold),
                    icons: CreateFontIndirectW(&icons),
                });
            }
        }
        f.as_ref().map(|f| (f.text, f.bold, f.icons))
    })
}

// The DPI of the window the menu belongs to, from its last WM_MEASUREITEM.
thread_local! {
    static DPI: std::cell::Cell<u32> = const { std::cell::Cell::new(96) };
}

fn scale(px: i32) -> i32 {
    px * DPI.with(|d| d.get()) as i32 / 96
}

/// Handles WM_MEASUREITEM for a menu entry. False if it wasn't one.
pub fn measure(owner: HWND, lparam: LPARAM) -> bool {
    let item = unsafe { &mut *(lparam.0 as *mut MEASUREITEMSTRUCT) };
    if item.CtlType != ODT_MENU || item.itemData == 0 {
        return false;
    }
    let dpi = unsafe { GetDpiForWindow(owner) }.max(96);
    DPI.with(|d| d.set(dpi));
    let Some((text_font, bold_font, _)) = fonts(dpi) else { return false };
    ENTRIES.with(|e| {
        let e = e.borrow();
        let Some(entry) = e.get(item.itemData - 1) else { return false };
        if entry.style == Style::Separator {
            item.itemHeight = scale(9) as u32;
            item.itemWidth = scale(40) as u32;
            return true;
        }
        let mut size = SIZE::default();
        unsafe {
            let dc: HDC = GetDC(owner);
            let font = if entry.style == Style::Default { bold_font } else { text_font };
            let old = SelectObject(dc, HGDIOBJ(font.0));
            let _ = GetTextExtentPoint32W(dc, &entry.text, &mut size);
            SelectObject(dc, old);
            ReleaseDC(owner, dc);
        }
        // A column for ticks, the words, then room for a submenu arrow.
        item.itemWidth = (scale(30) + size.cx + scale(40)).max(scale(170)) as u32;
        item.itemHeight = scale(32) as u32;
        true
    })
}

/// Handles WM_DRAWITEM for a menu entry. False if it wasn't one.
pub fn draw(lparam: LPARAM) -> bool {
    let item = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
    if item.CtlType != ODT_MENU || item.itemData == 0 {
        return false;
    }
    let Some((text_font, bold_font, icon_font)) = fonts(DPI.with(|d| d.get())) else { return false };
    let [background, hot, divider] = brushes();
    ENTRIES.with(|e| {
        let e = e.borrow();
        let Some(entry) = e.get(item.itemData - 1) else { return false };
        let dc = item.hDC;
        let r = item.rcItem;
        unsafe {
            let saved = SaveDC(dc);
            FillRect(dc, &r, background);
            if entry.style == Style::Separator {
                let mid = (r.top + r.bottom) / 2;
                let line = RECT { left: r.left + scale(10), top: mid, right: r.right - scale(10), bottom: mid + 1 };
                FillRect(dc, &line, divider);
                let _ = RestoreDC(dc, saved);
                return true;
            }
            let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
            if selected {
                SelectObject(dc, HGDIOBJ(hot.0));
                SelectObject(dc, GetStockObject(NULL_PEN));
                let radius = scale(10);
                let _ = RoundRect(dc, r.left + scale(4), r.top + scale(1), r.right - scale(4) + 1, r.bottom - scale(1) + 1, radius, radius);
            }
            SetBkMode(dc, TRANSPARENT);
            let column = scale(34);
            if entry.style == Style::Checked {
                SelectObject(dc, HGDIOBJ(icon_font.0));
                SetTextColor(dc, rgb(ACCENT));
                let mut glyph: Vec<u16> = CHECK.encode_utf16().collect();
                let mut cell = RECT { left: r.left + scale(4), top: r.top, right: r.left + column, bottom: r.bottom };
                DrawTextW(dc, &mut glyph, &mut cell, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
            let font = if entry.style == Style::Default { bold_font } else { text_font };
            SelectObject(dc, HGDIOBJ(font.0));
            SetTextColor(dc, rgb(if selected { HOT_TEXT } else { TEXT }));
            let mut text = entry.text.clone();
            let mut area = RECT { left: r.left + column, top: r.top, right: r.right - scale(30), bottom: r.bottom };
            DrawTextW(dc, &mut text, &mut area, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS);
            if entry.style == Style::Submenu {
                SelectObject(dc, HGDIOBJ(icon_font.0));
                SetTextColor(dc, rgb(if selected { HOT_TEXT } else { MUTED }));
                let mut glyph: Vec<u16> = CHEVRON.encode_utf16().collect();
                let mut cell = RECT { left: r.right - scale(30), top: r.top, right: r.right - scale(10), bottom: r.bottom };
                DrawTextW(dc, &mut glyph, &mut cell, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
            }
            let _ = RestoreDC(dc, saved);
            // Keeps Windows from drawing its own arrow over ours.
            ExcludeClipRect(dc, r.left, r.top, r.right, r.bottom);
        }
        true
    })
}
