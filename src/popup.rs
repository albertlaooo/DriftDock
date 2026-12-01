//! The popup that lists a folder's contents when you click a folder on the dock.

use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use driftdock::config::{Edge, FolderView};
use driftdock::theme::{Rgba, Theme};
use tiny_skia::{BlendMode, Color, FillRule, FilterQuality, Paint, Pixmap, PixmapPaint, Rect, Stroke, Transform};
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SW_SHOW, SetForegroundWindow, ShowWindow, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::dock::{color, draw_icon, draw_placeholder, faded, rounded_rect};
use crate::icons::FileIconKey;
use crate::label::LabelFont;
use crate::surface::Surface;

pub const CLASS: PCWSTR = w!("DriftDockPopup");
/// Large folders are cut off here so opening stays quick.
const MAX_ENTRIES: usize = 120;
const FAN_MAX: usize = 10;
/// How long an icon that arrives after the popup opened takes to fade in.
const ICON_FADE: Duration = Duration::from_millis(120);

/// Folder icons loaded so far, kept between popups so reopening a folder is instant.
pub type IconCache = HashMap<FileIconKey, Option<Rc<Pixmap>>>;

struct Entry {
    path: String,
    /// What its icon is loaded and remembered by.
    icon_key: FileIconKey,
    icon: Option<Rc<Pixmap>>,
    /// False while its icon is still loading in the background.
    icon_ready: bool,
    /// When a late icon arrived, to fade it in.
    icon_since: Option<Instant>,
    text: Option<Pixmap>,
}

impl Entry {
    fn new(path: String, key: FileIconKey, cache: &IconCache, text: Option<Pixmap>) -> Entry {
        let cached = cache.get(&key);
        Entry {
            path,
            icon: cached.cloned().flatten(),
            icon_ready: cached.is_some(),
            icon_key: key,
            icon_since: None,
            text,
        }
    }

    /// How visible its icon is: 0 while loading, rising to 1 as it fades in.
    fn icon_alpha(&self) -> f32 {
        match self.icon_since {
            _ if !self.icon_ready => 0.0,
            Some(t) => (t.elapsed().as_secs_f32() / ICON_FADE.as_secs_f32()).min(1.0),
            None => 1.0,
        }
    }
}

impl Entry {
    /// The file name, which the saved order goes by.
    fn key(&self) -> String {
        Path::new(&self.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// An entry being dragged to a new spot in the popup.
struct Drag {
    index: usize,
    /// Cursor, in popup pixels.
    x: f32,
    y: f32,
    /// Where the cursor grabbed the entry, from its top-left.
    grab: (f32, f32),
    /// The spot it would land in.
    target: usize,
}

/// How far a press has to move before it becomes a drag.
const DRAG_START: f32 = 6.0;

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Entry(usize),
    OpenFolder,
}

/// Sizes for the chosen view, all in physical pixels.
struct Geometry {
    width: f32,
    height: f32,
    pad: f32,
    header: f32,
    icon: f32,
    cols: usize,
    rows_visible: usize,
    cell_w: f32,
    cell_h: f32,
    /// Fan: where the first icon's centre sits, so it lines up with the folder.
    fan_anchor_x: f32,
}

pub struct Popup {
    pub hwnd: HWND,
    pub folder_index: usize,
    folder_path: String,
    title: Option<Pixmap>,
    open_text: Option<Pixmap>,
    empty_text: Option<Pixmap>,
    entries: Vec<Entry>,
    view: FolderView,
    edge: Edge,
    theme: Theme,
    s: f32,
    geo: Geometry,
    canvas: Pixmap,
    surface: Surface,
    pos: POINT,
    hover: Option<Hit>,
    scroll: usize,
    hits: Vec<(Hit, Rect)>,
    /// A press on an entry that may turn into a drag: (entry, x, y).
    press: Option<(usize, f32, f32)>,
    drag: Option<Drag>,
    /// Where each entry is drawn now (top-left), sliding toward its spot.
    shown_at: Vec<(f32, f32)>,
}

pub struct OpenArgs<'a> {
    pub instance: HINSTANCE,
    pub folder_index: usize,
    pub name: &'a str,
    pub folder: &'a str,
    pub view: FolderView,
    pub edge: Edge,
    pub theme: Theme,
    pub scale: f32,
    pub font: Option<Rc<LabelFont>>,
    /// Fan view labels use the dock's label colour.
    pub label_color: Rgba,
    /// Folder icon on screen.
    pub anchor: Rect,
    pub work: RECT,
    /// File names in the order the user arranged them.
    pub order: &'a [String],
    /// Icons already loaded; the rest are asked for with `missing_icons`.
    pub icons: &'a IconCache,
}

impl Popup {
    pub fn open(args: OpenArgs) -> Option<Popup> {
        let s = args.scale;
        // A fan only makes sense rising up from (or down from) a horizontal dock.
        let view = if args.view == FolderView::Fan && args.edge.is_vertical() {
            FolderView::List
        } else {
            args.view
        };
        let font = args.font.as_deref();
        let icon_px = match view {
            FolderView::Grid => 48.0 * s,
            FolderView::List => 24.0 * s,
            FolderView::Fan => 44.0 * s,
        };
        let text_px = match view {
            FolderView::Grid => 12.5 * s,
            _ => 13.5 * s,
        };
        let text_color = if view == FolderView::Fan {
            args.label_color
        } else {
            args.theme.popup_text
        };
        let max_text = match view {
            FolderView::Grid => 84.0 * s,
            _ => 300.0 * s,
        };

        // Icons aren't loaded here: that's the slow part, so the popup shows
        // straight away and they arrive from the loader (see `icon_loaded`).
        let px = icon_px.round() as u32;
        let mut listed = read_dir(args.folder, args.order);
        if view == FolderView::Fan {
            listed.truncate(FAN_MAX);
        }
        let mut entries: Vec<Entry> = listed
            .into_iter()
            .map(|(name, path, modified)| {
                let key = FileIconKey { path: path.clone(), px, modified };
                let text = font.and_then(|f| f.render(&f.fit(&name, text_px, max_text), text_px, text_color));
                Entry::new(path, key, args.icons, text)
            })
            .collect();
        if view == FolderView::Fan {
            // The fan has no header, so "open folder" is its last (outermost) entry.
            let modified = std::fs::metadata(driftdock::config::expand_env(args.folder))
                .map_or(0, |m| m.last_write_time());
            let key = FileIconKey { path: args.folder.to_string(), px, modified };
            let text = font.and_then(|f| f.render("Open folder", text_px, text_color));
            entries.push(Entry::new(args.folder.to_string(), key, args.icons, text));
        }

        let title_px = 14.0 * s;
        let title = font.and_then(|f| {
            f.render(&f.fit(args.name, title_px, 220.0 * s), title_px, args.theme.popup_text)
        });
        let open_text = font.and_then(|f| f.render("Open folder", 12.5 * s, args.theme.popup_text));
        let empty_text = font.and_then(|f| f.render("This folder is empty", 13.0 * s, args.theme.popup_text));

        let geo = geometry(view, s, icon_px, &entries, title.as_ref(), open_text.as_ref());
        let (w, h) = (geo.width.ceil() as i32, geo.height.ceil() as i32);
        let gap = 10.0 * s;
        let a = args.anchor;
        let (cx, cy) = (a.x() + a.width() / 2.0, a.y() + a.height() / 2.0);
        let (gw, gh) = (geo.width, geo.height);
        let (mut x, mut y) = match (view, args.edge) {
            (FolderView::Fan, Edge::Top) => (cx - geo.fan_anchor_x, a.bottom() + gap),
            (FolderView::Fan, _) => (cx - geo.fan_anchor_x, a.top() - gap - gh),
            (_, Edge::Bottom) => (cx - gw / 2.0, a.top() - gap - gh),
            (_, Edge::Top) => (cx - gw / 2.0, a.bottom() + gap),
            (_, Edge::Left) => (a.right() + gap, cy - gh / 2.0),
            (_, Edge::Right) => (a.left() - gap - gw, cy - gh / 2.0),
        };
        let wk = args.work;
        x = x.clamp(wk.left as f32, (wk.right - w).max(wk.left) as f32);
        y = y.clamp(wk.top as f32, (wk.bottom - h).max(wk.top) as f32);
        let pos = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };

        let canvas = Pixmap::new(w as u32, h as u32)?;
        let surface = Surface::new(w as u32, h as u32).ok()?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                w!(""),
                WS_POPUP,
                pos.x,
                pos.y,
                w,
                h,
                None,
                None,
                args.instance,
                None,
            )
            .ok()?
        };

        let mut popup = Popup {
            hwnd,
            folder_index: args.folder_index,
            folder_path: args.folder.to_string(),
            title,
            open_text,
            empty_text,
            entries,
            view,
            edge: args.edge,
            theme: args.theme,
            s,
            geo,
            canvas,
            surface,
            pos,
            hover: None,
            scroll: 0,
            hits: Vec::new(),
            press: None,
            drag: None,
            shown_at: Vec::new(),
        };
        popup.shown_at = popup.targets();
        popup.present();
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            // Taking focus means clicking anywhere else deactivates it, which closes it.
            let _ = SetForegroundWindow(hwnd);
        }
        Some(popup)
    }

    pub fn present(&mut self) {
        self.draw();
        let area = (0, 0, self.canvas.width(), self.canvas.height());
        if let Err(err) = self.surface.present(self.hwnd, &self.canvas, self.pos, area) {
            eprintln!("popup update failed: {err}");
        }
    }

    /// Icons still to load, those shown first ahead of the rest.
    pub fn missing_icons(&self) -> Vec<FileIconKey> {
        let mut keys: Vec<FileIconKey> = Vec::new();
        for i in self.display_order() {
            let e = &self.entries[i];
            if !e.icon_ready && !keys.contains(&e.icon_key) {
                keys.push(e.icon_key.clone());
            }
        }
        keys
    }

    /// An icon came back from the loader. Returns true if it's one of ours.
    pub fn icon_loaded(&mut self, key: &FileIconKey, icon: Option<Rc<Pixmap>>) -> bool {
        let mut ours = false;
        for e in self.entries.iter_mut().filter(|e| !e.icon_ready && e.icon_key == *key) {
            e.icon = icon.clone();
            e.icon_ready = true;
            e.icon_since = Some(Instant::now());
            ours = true;
        }
        ours
    }

    /// Updates the hovered entry. Returns true if it changed.
    pub fn set_hover(&mut self, pos: Option<(f32, f32)>) -> bool {
        let hit = pos.and_then(|(x, y)| self.hit_at(x, y));
        let changed = hit != self.hover;
        self.hover = hit;
        changed
    }

    // ---- rearranging by dragging ------------------------------------------

    /// Entries that can be moved; the fan's last entry ("Open folder") stays put.
    fn movable(&self) -> usize {
        match self.view {
            FolderView::Fan => self.entries.len().saturating_sub(1),
            _ => self.entries.len(),
        }
    }

    /// The mouse went down at (x, y): remember the entry, in case it's dragged.
    pub fn press(&mut self, x: f32, y: f32) {
        self.press = match self.hit_at(x, y) {
            Some(Hit::Entry(i)) if i < self.movable() => Some((i, x, y)),
            _ => None,
        };
    }

    /// The mouse moved with the button held. Returns true while dragging.
    pub fn drag_to(&mut self, x: f32, y: f32) -> bool {
        if self.drag.is_none() {
            let Some((index, px, py)) = self.press else {
                return false;
            };
            if (x - px).hypot(y - py) < DRAG_START * self.s {
                return false;
            }
            let (ex, ey) = self.shown_at.get(index).copied().unwrap_or((px, py));
            self.drag = Some(Drag { index, x, y, grab: (px - ex, py - ey), target: index });
            self.hover = None;
        }
        let target = self.slot_at(x, y);
        if let Some(drag) = self.drag.as_mut() {
            drag.x = x;
            drag.y = y;
            drag.target = target;
        }
        true
    }

    /// The mouse button went up. If an entry was being dragged, it's put in
    /// its new spot and the new order of file names is returned to be saved.
    pub fn release(&mut self) -> Option<Vec<String>> {
        self.press = None;
        let drag = self.drag.take()?;
        // It glides from under the cursor into its spot.
        let dropped_at = (drag.x - drag.grab.0, drag.y - drag.grab.1);
        let entry = self.entries.remove(drag.index);
        self.shown_at.remove(drag.index);
        let to = drag.target.min(self.entries.len());
        self.entries.insert(to, entry);
        self.shown_at.insert(to, dropped_at);
        if to == drag.index {
            return None;
        }
        Some(self.entries[..self.movable()].iter().map(Entry::key).collect())
    }

    /// The drag was interrupted (the mouse was taken away): put it back.
    pub fn cancel_drag(&mut self) {
        self.press = None;
        if let Some(drag) = self.drag.take() {
            if let Some(p) = self.shown_at.get_mut(drag.index) {
                *p = (drag.x - drag.grab.0, drag.y - drag.grab.1);
            }
        }
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Entry indices in the order they're laid out, with the dragged entry
    /// moved to the spot it would land in.
    fn display_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        if let Some(drag) = &self.drag {
            order.remove(drag.index);
            order.insert(drag.target.min(order.len()), drag.index);
        }
        order
    }

    /// Top-left of spot `p`: a cell for the grid and list, an icon for the fan.
    fn slot_origin(&self, p: usize) -> (f32, f32) {
        let g = &self.geo;
        let s = self.s;
        match self.view {
            FolderView::Fan => {
                let step = g.icon + 10.0 * s;
                let ix = g.fan_anchor_x - g.icon / 2.0 + 1.8 * s * (p * p) as f32;
                let offset = 6.0 * s + p as f32 * step;
                let iy = if self.edge == Edge::Top { offset } else { g.height - offset - g.icon };
                (ix, iy)
            }
            _ => {
                let cols = g.cols.max(1);
                let (col, row) = (p % cols, p / cols);
                let top = g.pad + g.header + 4.0 * s;
                (
                    g.pad + col as f32 * g.cell_w,
                    top + (row as f32 - self.scroll as f32) * g.cell_h,
                )
            }
        }
    }

    /// Where every entry should be drawn, by entry index.
    fn targets(&self) -> Vec<(f32, f32)> {
        let mut at = vec![(0.0, 0.0); self.entries.len()];
        for (p, i) in self.display_order().into_iter().enumerate() {
            at[i] = self.slot_origin(p);
        }
        at
    }

    /// The spot under the cursor for a dragged entry.
    fn slot_at(&self, x: f32, y: f32) -> usize {
        let last = self.movable().saturating_sub(1);
        let g = &self.geo;
        match self.view {
            FolderView::Fan => (0..=last)
                .min_by(|&a, &b| {
                    let da = (self.slot_origin(a).1 + g.icon / 2.0 - y).abs();
                    let db = (self.slot_origin(b).1 + g.icon / 2.0 - y).abs();
                    da.total_cmp(&db)
                })
                .unwrap_or(0),
            _ => {
                let top = g.pad + g.header + 4.0 * self.s;
                let cols = g.cols.max(1);
                let col = (((x - g.pad) / g.cell_w.max(1.0)).floor().max(0.0) as usize).min(cols - 1);
                let row = ((y - top) / g.cell_h.max(1.0)).floor().clamp(0.0, (g.rows_visible.max(1) - 1) as f32)
                    as usize
                    + self.scroll;
                (row * cols + col).min(last)
            }
        }
    }

    /// Whether entries are still sliding into place or icons fading in.
    pub fn animating(&self) -> bool {
        let fading = self.entries.iter().any(|e| e.icon_ready && e.icon_alpha() < 1.0);
        let targets = self.targets();
        fading
            || self
                .shown_at
                .iter()
                .zip(&targets)
                .any(|(a, b)| (a.0 - b.0).abs() > 0.5 || (a.1 - b.1).abs() > 0.5)
    }

    /// Slides entries toward their spots.
    pub fn tick(&mut self, dt: f32) {
        let k = 1.0 - (-dt * 16.0).exp();
        let targets = self.targets();
        for (a, b) in self.shown_at.iter_mut().zip(&targets) {
            a.0 += (b.0 - a.0) * k;
            a.1 += (b.1 - a.1) * k;
            if (a.0 - b.0).abs() <= 0.5 && (a.1 - b.1).abs() <= 0.5 {
                *a = *b;
            }
        }
    }

    /// What clicking at (x, y) opens, if anything.
    pub fn click(&self, x: f32, y: f32) -> Option<String> {
        match self.hit_at(x, y)? {
            Hit::Entry(i) => self.entries.get(i).map(|e| e.path.clone()),
            Hit::OpenFolder => Some(self.folder_path.clone()),
        }
    }

    /// The path of the entry at (x, y), if there's one there.
    pub fn entry_at(&self, x: f32, y: f32) -> Option<String> {
        match self.hit_at(x, y)? {
            Hit::Entry(i) => self.entries.get(i).map(|e| e.path.clone()),
            Hit::OpenFolder => None,
        }
    }

    /// Scrolls by mouse-wheel notches. Returns true if the view moved.
    pub fn scroll(&mut self, notches: i32) -> bool {
        let max = self.max_scroll();
        let next = (self.scroll as i32 - notches).clamp(0, max as i32) as usize;
        let changed = next != self.scroll;
        self.scroll = next;
        if changed {
            // Scrolling moves everything at once; only rearranging slides.
            self.shown_at = self.targets();
            if let Some(drag) = &self.drag {
                let target = self.slot_at(drag.x, drag.y);
                if let Some(drag) = self.drag.as_mut() {
                    drag.target = target;
                }
                self.shown_at = self.targets();
            }
        }
        changed
    }

    fn max_scroll(&self) -> usize {
        match self.view {
            FolderView::Fan => 0,
            _ => {
                let rows = self.entries.len().div_ceil(self.geo.cols.max(1));
                rows.saturating_sub(self.geo.rows_visible)
            }
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .find(|(_, r)| x >= r.left() && x < r.right() && y >= r.top() && y < r.bottom())
            .map(|(hit, _)| *hit)
    }

    fn draw(&mut self) {
        self.canvas.fill(Color::TRANSPARENT);
        self.hits.clear();
        match self.view {
            FolderView::Fan => self.draw_fan(),
            _ => self.draw_panel(),
        }
    }

    fn draw_panel(&mut self) {
        let s = self.s;
        let g = &self.geo;
        let t = self.theme.clone();
        let (w, h) = (g.width, g.height);

        // Background panel.
        if let Some(path) = Rect::from_xywh(0.5, 0.5, w - 1.0, h - 1.0).and_then(|r| rounded_rect(r, 12.0 * s)) {
            let mut paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            paint.set_color(color(t.popup_bg));
            self.canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            if t.label_border[3] > 0 {
                paint.set_color(color(t.label_border));
                let stroke = Stroke {
                    width: s.max(1.0),
                    ..Default::default()
                };
                self.canvas.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }

        // Header: folder name and an "Open folder" button.
        let header_mid = g.pad + g.header / 2.0;
        if let Some(title) = &self.title {
            blit(&mut self.canvas, title, g.pad + 4.0 * s, header_mid - title.height() as f32 / 2.0, 1.0);
        }
        if let Some(open) = &self.open_text {
            let bw = open.width() as f32 + 16.0 * s;
            let bh = open.height() as f32 + 8.0 * s;
            if let Some(r) = Rect::from_xywh(w - g.pad - bw, header_mid - bh / 2.0, bw, bh) {
                let hovered = self.hover == Some(Hit::OpenFolder);
                fill_round(&mut self.canvas, r, bh / 2.0, faded(t.popup_highlight, if hovered { 2.0 } else { 1.0 }));
                if hovered {
                    fill_round(&mut self.canvas, r, bh / 2.0, color(t.popup_highlight));
                }
                blit(&mut self.canvas, open, r.x() + 8.0 * s, r.y() + 4.0 * s, 1.0);
                self.hits.push((Hit::OpenFolder, r));
            }
        }
        // Divider under the header.
        if let Some(r) = Rect::from_xywh(g.pad, g.pad + g.header, w - g.pad * 2.0, s.max(1.0)) {
            let mut paint = Paint::default();
            paint.set_color(color(t.popup_highlight));
            self.canvas.fill_rect(r, &paint, Transform::identity(), None);
        }

        let top = g.pad + g.header + 4.0 * s;
        if self.entries.is_empty() {
            if let Some(text) = &self.empty_text {
                let x = (w - text.width() as f32) / 2.0;
                blit(&mut self.canvas, text, x, top + (g.cell_h - text.height() as f32) / 2.0, 0.7);
            }
            return;
        }

        let first = self.scroll * g.cols;
        let last = (first + g.cols * g.rows_visible).min(self.entries.len());
        let (cell_w, cell_h) = (g.cell_w, g.cell_h);
        let order = self.display_order();
        let dragged = self.drag.as_ref().map(|d| d.index);
        for &i in &order[first..last] {
            if Some(i) == dragged {
                continue;
            }
            let (x, y) = self.shown_at[i];
            let Some(cell) = Rect::from_xywh(x, y, cell_w, cell_h) else {
                continue;
            };
            let hovered = self.hover == Some(Hit::Entry(i));
            self.draw_panel_entry(i, cell, hovered, 1.0);
            self.hits.push((Hit::Entry(i), cell));
        }
        // The dragged entry floats under the cursor, on top.
        if let Some(drag) = &self.drag {
            let (i, x, y) = (drag.index, drag.x - drag.grab.0, drag.y - drag.grab.1);
            if let Some(cell) = Rect::from_xywh(x, y, cell_w, cell_h) {
                self.draw_panel_entry(i, cell, true, 0.85);
            }
        }
        let g = &self.geo;

        // Scroll bar.
        let max = self.max_scroll();
        if max > 0 {
            let track_h = g.rows_visible as f32 * g.cell_h;
            let rows = (max + g.rows_visible) as f32;
            let thumb_h = (track_h * g.rows_visible as f32 / rows).max(16.0 * s);
            let thumb_y = top + (track_h - thumb_h) * self.scroll as f32 / max as f32;
            if let Some(r) = Rect::from_xywh(w - 6.0 * s, thumb_y, 3.0 * s, thumb_h) {
                fill_round(&mut self.canvas, r, 1.5 * s, color(t.popup_highlight));
                fill_round(&mut self.canvas, r, 1.5 * s, color(t.popup_highlight));
            }
        }
    }

    /// One grid or list entry in `cell`: highlight, icon and name.
    fn draw_panel_entry(&mut self, i: usize, cell: Rect, highlight: bool, opacity: f32) {
        let s = self.s;
        let g = &self.geo;
        let t = &self.theme;
        if highlight {
            let r = cell.inset(2.0 * s, 2.0 * s).unwrap_or(cell);
            fill_round(&mut self.canvas, r, 8.0 * s, color(t.popup_highlight));
        }
        let entry = &self.entries[i];
        let (icon_rect, text_pos) = match self.view {
            FolderView::Grid => {
                let ix = cell.x() + (g.cell_w - g.icon) / 2.0;
                let iy = cell.y() + 8.0 * s;
                let text_x = entry
                    .text
                    .as_ref()
                    .map_or(0.0, |t| cell.x() + (g.cell_w - t.width() as f32) / 2.0);
                (Rect::from_xywh(ix, iy, g.icon, g.icon), (text_x, iy + g.icon + 6.0 * s))
            }
            _ => {
                let ix = cell.x() + 8.0 * s;
                let iy = cell.y() + (g.cell_h - g.icon) / 2.0;
                let text_y = entry
                    .text
                    .as_ref()
                    .map_or(0.0, |t| cell.y() + (g.cell_h - t.height() as f32) / 2.0);
                (Rect::from_xywh(ix, iy, g.icon, g.icon), (ix + g.icon + 10.0 * s, text_y))
            }
        };
        if let Some(r) = icon_rect {
            draw_entry_icon(&mut self.canvas, entry, r, opacity);
        }
        if let Some(text) = &entry.text {
            blit(&mut self.canvas, text, text_pos.0, text_pos.1, opacity);
        }
    }

    fn draw_fan(&mut self) {
        let order = self.display_order();
        let dragged = self.drag.as_ref().map(|d| d.index);
        for &i in &order {
            if Some(i) == dragged {
                continue;
            }
            let (ix, iy) = self.shown_at[i];
            let hovered = self.hover == Some(Hit::Entry(i));
            if let Some(hit) = self.draw_fan_entry(i, ix, iy, hovered, 1.0) {
                // The last fan entry is "open folder", which launches the folder path.
                self.hits.push((Hit::Entry(i), hit));
            }
        }
        if let Some(drag) = &self.drag {
            let (i, x, y) = (drag.index, drag.x - drag.grab.0, drag.y - drag.grab.1);
            self.draw_fan_entry(i, x, y, true, 0.85);
        }
    }

    /// One fan entry with its icon's top-left at (ix, iy): its name in a
    /// bubble beside the icon. Returns the area that responds to the mouse.
    fn draw_fan_entry(&mut self, i: usize, ix: f32, iy: f32, hovered: bool, opacity: f32) -> Option<Rect> {
        let s = self.s;
        let g = &self.geo;
        let t = self.theme.clone();
        {
            let entry = &self.entries[i];

            let mut hit = Rect::from_xywh(ix, iy, g.icon, g.icon);
            if let Some(text) = &entry.text {
                let (tw, th) = (text.width() as f32, text.height() as f32);
                let (px, py) = (9.0 * s, 3.0 * s);
                let lw = tw + px * 2.0;
                let lh = th + py * 2.0;
                let lx = ix - 8.0 * s - lw;
                let ly = iy + (g.icon - lh) / 2.0;
                if let Some(r) = Rect::from_xywh(lx, ly, lw, lh) {
                    fill_round(&mut self.canvas, r, lh / 2.0, color(t.label_bg));
                    if hovered {
                        fill_round(&mut self.canvas, r, lh / 2.0, color(t.popup_highlight));
                        fill_round(&mut self.canvas, r, lh / 2.0, color(t.popup_highlight));
                    }
                    blit(&mut self.canvas, text, lx + px, ly + py, opacity);
                    hit = Rect::from_ltrb(lx, iy.min(ly), ix + g.icon, (iy + g.icon).max(ly + lh));
                }
            }
            let grow = if hovered { 1.12 } else { 1.0 };
            let size = g.icon * grow;
            if let Some(r) = Rect::from_xywh(ix - (size - g.icon) / 2.0, iy - (size - g.icon) / 2.0, size, size) {
                draw_entry_icon(&mut self.canvas, entry, r, opacity);
            }
            hit
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn geometry(
    view: FolderView,
    s: f32,
    icon: f32,
    entries: &[Entry],
    title: Option<&Pixmap>,
    open: Option<&Pixmap>,
) -> Geometry {
    let pad = 12.0 * s;
    let header = 34.0 * s;
    let n = entries.len();
    let widest_text = entries
        .iter()
        .filter_map(|e| e.text.as_ref())
        .map(|t| t.width() as f32)
        .fold(0.0, f32::max);
    let header_w = title.map_or(0.0, |t| t.width() as f32) + open.map_or(0.0, |t| t.width() as f32) + 56.0 * s;
    match view {
        FolderView::Grid => {
            let cols = ((n as f32).sqrt().ceil() as usize).clamp(1, 6);
            let rows = n.div_ceil(cols).max(1);
            let rows_visible = rows.min(4);
            let cell_w = 92.0 * s;
            let cell_h = icon + 38.0 * s;
            Geometry {
                width: (pad * 2.0 + cols as f32 * cell_w).max(header_w).max(220.0 * s),
                height: pad * 2.0 + header + 4.0 * s + rows_visible as f32 * cell_h,
                pad,
                header,
                icon,
                cols,
                rows_visible,
                cell_w: if cols > 0 { cell_w } else { 0.0 },
                cell_h,
                fan_anchor_x: 0.0,
            }
        }
        FolderView::List => {
            let row_h = 34.0 * s;
            let rows_visible = n.clamp(1, 12);
            let inner = (icon + 28.0 * s + widest_text).max(header_w - pad * 2.0).max(220.0 * s);
            Geometry {
                width: pad * 2.0 + inner,
                height: pad * 2.0 + header + 4.0 * s + rows_visible as f32 * row_h,
                pad,
                header,
                icon,
                cols: 1,
                rows_visible,
                cell_w: inner,
                cell_h: row_h,
                fan_anchor_x: 0.0,
            }
        }
        FolderView::Fan => {
            let label_w = widest_text + 18.0 * s;
            let max_curve = 1.8 * s * ((n.saturating_sub(1)).pow(2)) as f32;
            let step = icon + 10.0 * s;
            let anchor = 8.0 * s + label_w + 8.0 * s + icon / 2.0;
            Geometry {
                width: anchor + icon / 2.0 + max_curve + 8.0 * s + icon * 0.1,
                height: 12.0 * s + n as f32 * step,
                pad,
                header: 0.0,
                icon,
                cols: 1,
                rows_visible: n,
                cell_w: 0.0,
                cell_h: step,
                fan_anchor_x: anchor,
            }
        }
    }
}

/// A folder's visible entries as (display name, full path, last write time).
fn read_dir(dir: &str, order: &[String]) -> Vec<(String, String, u64)> {
    driftdock::folders::list(dir, order, MAX_ENTRIES)
        .into_iter()
        .map(|e| (e.name, e.path, e.modified))
        .collect()
}

/// An entry's icon in `r`: nothing while it loads, then fading in; a
/// placeholder if the shell had none.
fn draw_entry_icon(canvas: &mut Pixmap, entry: &Entry, r: Rect, opacity: f32) {
    let alpha = entry.icon_alpha();
    if alpha <= 0.0 {
        return;
    }
    match &entry.icon {
        Some(icon) => draw_icon(canvas, icon, r, opacity * alpha, BlendMode::SourceOver, FilterQuality::Bicubic),
        None => draw_placeholder(canvas, r),
    }
}

fn blit(canvas: &mut Pixmap, pixmap: &Pixmap, x: f32, y: f32, opacity: f32) {
    let paint = PixmapPaint {
        opacity,
        ..Default::default()
    };
    canvas.draw_pixmap(x.round() as i32, y.round() as i32, pixmap.as_ref(), &paint, Transform::identity(), None);
}

fn fill_round(canvas: &mut Pixmap, r: Rect, radius: f32, c: Color) {
    if let Some(path) = rounded_rect(r, radius) {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(c);
        canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}
