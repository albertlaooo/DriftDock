//! Dock state, zoom layout and drawing. Knows nothing about windows.
//!
//! Layout happens in "dock coordinates": `u` runs along the dock and `d` is
//! the distance out from the screen edge. `pt`/`rect` map those to window
//! pixels for whichever edge the dock is on, so one layout serves all four.

use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use driftdock::config::{
    ClickStyle, Config, DockItem, Edge, HoverStyle, ItemKind, Quality, Settings, ZoomAnchor,
};
use driftdock::theme::{Rgba, Theme};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke,
    Transform,
};

use crate::ghost::{PUFF_SECS, Picture};
use crate::icons::{self, Icon};
use crate::label::LabelFont;

const CLICK_SECS: f32 = 0.7;
/// With auto-hide on, stay visible this long after startup so you can see where it is.
const STARTUP_SHOW: Duration = Duration::from_millis(1500);
/// Separator width as a fraction of the icon size.
const SEPARATOR_WIDTH: f32 = 0.45;
/// Widest label, in pixels at 100% scaling.
const MAX_LABEL_WIDTH: f32 = 260.0;
const BOUNCE_HEIGHT: f32 = 0.45;
const LIFT_HEIGHT: f32 = 0.35;
/// Pixels (at 100 % scaling) between the screen edge and the icons, between
/// the icons and the far side of the shelf, and between the screen edge and
/// the shelf.
/// Shelf below the icons at 100 % shelf height (with ICON_TOP_MARGIN above
/// them, the icons end up centred with room for the running indicator).
const ICON_EDGE_MARGIN: f32 = 9.0;
/// The least room kept under the icons for the running indicator.
const ICON_MIN_LIFT: f32 = 5.5;
const ICON_TOP_MARGIN: f32 = 5.0;
const SHELF_EDGE_GAP: f32 = 1.0;

#[derive(Clone, Copy)]
pub struct Slot {
    /// Which item this is. None = the empty gap where a dragged item will land.
    pub item: Option<usize>,
    /// Start along the dock.
    pub u: f32,
    /// Icon size (or separator width) along the dock.
    pub size: f32,
    /// How hovered this icon is, 0..1.
    pub factor: f32,
    /// Distance raised off the shelf by hover lift.
    pub lift: f32,
    /// Distance raised by a click bounce.
    pub bounce: f32,
    /// Click pulse size multiplier.
    pub pulse: f32,
    /// Click flash strength, 0..1.
    pub flash: f32,
    pub separator: bool,
    /// The gap a drop or drag is heading for (not one closing behind it).
    pub open_gap: bool,
}

/// An item being dragged to a new spot (or off the dock).
pub struct Drag {
    pub index: usize,
    /// Cursor in window pixels.
    pub x: f32,
    pub y: f32,
    /// Where it would land, counted among the other items.
    pub target: usize,
    /// Dragged off the dock: letting go removes it.
    pub outside: bool,
}

/// Files being dragged over the dock from another program.
struct Incoming {
    /// Icons of the files, shown in the gap where they'd be added. Only the
    /// first few, so dragging a big selection doesn't open a huge gap.
    icons: Vec<Option<Rc<Icon>>>,
    /// Where they'd be added: before this many items.
    at: Option<usize>,
    /// Or the dock folder they're over, to go inside it.
    into: Option<usize>,
}

/// Where files dragged onto the dock would go.
#[derive(Clone, Copy, PartialEq)]
pub enum DropSpot {
    /// Onto the dock, before this many items.
    At(usize),
    /// Into the dock folder at this index, as shortcuts.
    Into(usize),
}

/// At most this many dragged files are previewed in the dock.
const MAX_PREVIEW: usize = 5;

/// An icon to load in the background (see loader.rs).
pub struct IconJob {
    pub key: String,
    pub item: DockItem,
    pub small: u32,
    pub large: u32,
    pub bin_full: bool,
    pub square: bool,
}

/// An icon dragged off the dock and let go: it goes up in a puff of smoke.
struct Vanish {
    icon: Option<Rc<Icon>>,
    separator: bool,
    /// Where it was let go, in window pixels.
    x: f32,
    y: f32,
    start: Instant,
}

/// Room opening (or closing) between icons for something being dragged.
/// Gaps grow and shrink over time instead of appearing at once, so the
/// icons around them slide aside and back. Moving a drag to a new spot
/// closes the old gap while the new one opens.
struct Gap {
    /// Before this many of the items on the dock, not counting the one
    /// being dragged around the dock.
    at: usize,
    /// Full length along the dock.
    full: f32,
    /// 0 = closed, 1 = fully open.
    t: f32,
    /// Opening (true) or closing (false).
    open: bool,
}

pub struct Dock {
    pub config: Config,
    theme: Theme,
    icons: Vec<Option<Rc<Icon>>>,
    icon_cache: HashMap<String, Rc<Icon>>,
    /// The program each item runs, for running indicators.
    targets: Vec<Option<String>>,
    /// Shortcut targets already looked up, with the shortcut's modified
    /// time: reading a shortcut is slow, and they rarely change.
    target_cache: HashMap<String, (Option<std::time::SystemTime>, Option<String>)>,
    /// Programs seen running at the last check, so a reload keeps the dots.
    last_programs: HashSet<String>,
    /// Load icons and shortcut targets on a worker thread (the real dock)
    /// rather than right away (screenshots).
    background: bool,
    /// The cache key of each item's icon, to place icons as they arrive.
    icon_keys: Vec<String>,
    /// Icons loaded fresh from the shell this run (others came from disk
    /// and get checked again in the background).
    fresh: HashSet<String>,
    /// Work handed to the loader and not finished yet.
    queued: HashSet<String>,
    icon_jobs: Vec<IconJob>,
    target_jobs: Vec<String>,
    running: Vec<bool>,
    bin_full: bool,
    pub scale: f32,
    /// Window length along the dock.
    pub length: u32,
    /// Window depth out from the screen edge.
    pub thickness: u32,
    /// Cursor in dock coordinates while it's over the dock.
    mouse: Option<(f32, f32)>,
    /// Last cursor position along the dock, kept so the zoom can shrink back smoothly.
    last_u: f32,
    /// 0 = resting, 1 = fully hovered.
    hover: f32,
    /// How fast `hover` is changing (per second), so the zoom keeps its
    /// momentum when the mouse leaves halfway in and doesn't jerk around.
    hover_vel: f32,
    /// Per-item hover for single-icon zoom and lift.
    item_hover: Vec<f32>,
    click: Option<(usize, Instant)>,
    font: Option<Rc<LabelFont>>,
    font_key: String,
    /// Rendered current label, reused until the name or style changes.
    label_cache: Option<(String, Pixmap)>,
    /// Space reserved past the icons for labels.
    label_extent: f32,
    /// 0 = hidden past the screen edge, 1 = fully shown.
    reveal: f32,
    /// When the cursor started touching the reveal strip at the screen edge.
    peek_since: Option<Instant>,
    /// Slide past the screen edge regardless of auto-hide (pop up on
    /// mouseover tucks the dock away before dropping it behind windows).
    tuck: bool,
    /// Something (a menu, folder popup, or drag) needs the dock to stay up.
    hold: bool,
    /// Auto-hide waits until this moment before sliding away.
    hide_at: Option<Instant>,
    /// Folder whose popup is open; it stays highlighted.
    pub open_folder: Option<usize>,
    pub drag: Option<Drag>,
    /// Files from another program being dragged over the dock.
    incoming: Option<Incoming>,
    /// Room opening or closing between icons.
    gaps: Vec<Gap>,
    /// An icon just removed by dragging it off, still puffing away.
    vanish: Option<Vanish>,
    /// The shelf, pre-drawn once and stretched along the dock each frame.
    skin: Option<ShelfSkin>,
    /// Where the shelf's glass was drawn last frame (window pixels), for
    /// the blur window behind it.
    glass: Option<Rect>,
}

/// The shelf drawn in three pieces: the rounded start, one slice of the
/// middle (stretched to any length), and the rounded end. Rebuilt only when
/// the theme, size or edge changes, so each frame just copies pixels.
struct ShelfSkin {
    start: Pixmap,
    middle: Pixmap,
    end: Pixmap,
    /// Length of each end piece along the dock.
    cap: f32,
    /// Depth from the screen edge.
    depth: f32,
}

impl Dock {
    /// With `background`, icons and shortcut targets are loaded on a worker
    /// thread: take the work with `take_jobs` and hand back the results.
    pub fn new(config: Config, scale: f32, length: u32, background: bool) -> Self {
        let mut dock = Self {
            theme: config.theme(),
            config,
            icons: Vec::new(),
            icon_cache: HashMap::new(),
            targets: Vec::new(),
            target_cache: HashMap::new(),
            last_programs: HashSet::new(),
            background,
            icon_keys: Vec::new(),
            fresh: HashSet::new(),
            queued: HashSet::new(),
            icon_jobs: Vec::new(),
            target_jobs: Vec::new(),
            running: Vec::new(),
            bin_full: false,
            scale,
            length,
            thickness: 0,
            mouse: None,
            last_u: 0.0,
            hover: 0.0,
            hover_vel: 0.0,
            item_hover: Vec::new(),
            click: None,
            font: None,
            font_key: String::new(),
            label_cache: None,
            label_extent: 0.0,
            reveal: 1.0,
            peek_since: None,
            tuck: false,
            hold: false,
            hide_at: Some(Instant::now() + STARTUP_SHOW),
            open_folder: None,
            drag: None,
            incoming: None,
            gaps: Vec::new(),
            vanish: None,
            skin: None,
            glass: None,
        };
        let t = std::time::Instant::now();
        dock.load_font();
        crate::mark("startup: font", t);
        dock.resize(scale, length);
        let t = std::time::Instant::now();
        dock.reload_icons();
        crate::mark("startup: icons + targets", t);
        dock
    }

    fn settings(&self) -> &Settings {
        &self.config.settings
    }

    fn load_font(&mut self) {
        let s = &self.config.settings;
        let key = format!("{}|{}|{}", s.label_font, s.label_bold, s.label_italic);
        if key != self.font_key || self.font.is_none() {
            self.font = LabelFont::load(&s.label_font, s.label_bold, s.label_italic).map(Rc::new);
            self.font_key = key;
            self.label_cache = None;
        }
    }

    pub fn font(&self) -> Option<Rc<LabelFont>> {
        self.font.clone()
    }

    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    pub fn edge(&self) -> Edge {
        self.settings().position
    }

    /// (width, height) of the dock window.
    pub fn window_size(&self) -> (u32, u32) {
        if self.edge().is_vertical() {
            (self.thickness, self.length)
        } else {
            (self.length, self.thickness)
        }
    }

    fn base(&self) -> f32 {
        self.settings().icon_size.clamp(16, 256) as f32 * self.scale
    }
    fn spacing(&self) -> f32 {
        self.settings().spacing.min(200) as f32 * self.scale
    }
    fn zoom(&self) -> f32 {
        self.settings().zoom_factor()
    }
    /// Gap between the screen edge and the icons.
    /// Gap between the screen edge and the bottom of a resting icon. The
    /// icons sit centred in the shelf's height, so a taller shelf adds room
    /// above and below them evenly; there's always room under them for the
    /// running indicator.
    fn near(&self) -> f32 {
        let (d0, d1) = (self.shelf_start(), self.shelf_depth());
        let centred = d0 + (d1 - d0 - self.base()) / 2.0;
        centred.max(d0 + ICON_MIN_LIFT * self.scale)
    }
    /// Where the shelf starts, just off the screen edge.
    fn shelf_start(&self) -> f32 {
        SHELF_EDGE_GAP * self.scale
    }
    /// Shelf depth from the screen edge. At 100 % it wraps a resting icon
    /// with a thin margin past it, like the classic glass shelf.
    fn shelf_depth(&self) -> f32 {
        let cover = self.settings().dock_size.clamp(10, 150) as f32 / 100.0;
        ICON_EDGE_MARGIN * self.scale + (self.base() + ICON_TOP_MARGIN * self.scale) * cover
    }
    /// Blur radius of the shelf's shadow.
    fn shadow(&self) -> f32 {
        if self.theme.shadow[3] == 0 {
            0.0
        } else {
            self.theme.shadow_size.clamp(0.0, 40.0) * self.scale
        }
    }
    fn end_padding(&self) -> f32 {
        self.base() * self.settings().dock_padding.min(200) as f32 / 100.0
    }
    fn label_px(&self) -> f32 {
        self.settings().label_size.clamp(6, 72) as f32 * self.scale
    }
    /// Padding inside the optional label bubble.
    fn bubble_pad(&self) -> (f32, f32) {
        if self.settings().label_background {
            (self.label_px() * 0.65, self.label_px() * 0.18)
        } else {
            (0.0, 0.0)
        }
    }
    fn hover_speed(&self) -> f32 {
        1000.0 / self.settings().zoom_ms.clamp(30, 3000) as f32
    }
    fn reveal_speed(&self) -> f32 {
        match self.settings().autohide_ms {
            0 => f32::INFINITY,
            ms => 1000.0 / ms.min(5000) as f32,
        }
    }
    fn delay(&self) -> Duration {
        Duration::from_millis(self.settings().hide_delay_ms.min(10_000) as u64)
    }

    /// Recomputes the window size for a new display scale or edge length.
    pub fn resize(&mut self, scale: f32, length: u32) {
        self.scale = scale;
        self.length = length.max(1);
        self.label_cache = None;
        self.label_extent = self.compute_label_extent();
        let base = self.base();
        let raise = BOUNCE_HEIGHT
            + if self.settings().hover_style == HoverStyle::Lift {
                LIFT_HEIGHT
            } else {
                0.0
            };
        let icons = self.near() + base * self.zoom() + base * raise;
        let shelf = self.shelf_depth() + self.shadow();
        self.thickness =
            (icons.max(shelf) + self.label_extent + 4.0 * scale).ceil() as u32;
        self.skin = None;
    }

    fn compute_label_extent(&self) -> f32 {
        let Some(font) = self.font.as_ref().filter(|_| self.settings().labels) else {
            return 0.0;
        };
        let (bx, by) = self.bubble_pad();
        // Outline ring and shadow offset add a few pixels around the text.
        let effects = self.scale.round().max(1.0) * 3.0 + 2.0;
        let gap = 6.0 * self.scale;
        if self.edge().is_vertical() {
            // Labels sit beside the icons, so reserve room for the widest name.
            let widest = self
                .config
                .items
                .iter()
                .map(|item| font.measure(&item.name, self.label_px()))
                .fold(0.0, f32::max);
            widest.min(MAX_LABEL_WIDTH * self.scale) + bx * 2.0 + effects + gap
        } else {
            self.label_px() * 1.45 + by * 2.0 + effects + gap
        }
    }

    pub fn set_config(&mut self, config: Config) {
        // Gaps count positions among the items, so they only survive a
        // config whose items are the same (one saved after a drop here).
        if self.drag.is_some() || self.config.items != config.items {
            self.gaps.clear();
        }
        self.config = config;
        self.theme = self.config.theme();
        self.click = None;
        self.open_folder = None;
        self.drag = None;
        self.incoming = None;
        let t = std::time::Instant::now();
        self.load_font();
        crate::mark("  load_font", t);
        self.schedule_hide();
        let (scale, length) = (self.scale, self.length);
        let t = std::time::Instant::now();
        self.resize(scale, length);
        crate::mark("  resize", t);
        self.reload_icons();
    }

    fn icon_sizes(&self) -> (u32, u32) {
        let base = self.base();
        (base.round() as u32, (base * self.zoom()).ceil() as u32)
    }

    /// Loads icons for every item, reusing ones already loaded at the same size.
    pub fn reload_icons(&mut self) {
        let (small, large) = self.icon_sizes();
        let full = self.bin_full;
        let square = self.settings().square_icons;
        let mut cache = std::mem::take(&mut self.icon_cache);
        let mut next: HashMap<String, Rc<Icon>> = HashMap::new();
        let items = self.config.items.clone();
        self.icons = Vec::with_capacity(items.len());
        self.icon_keys = Vec::with_capacity(items.len());
        for item in &items {
            let key = icons::cache_key(item, small, large, full, square);
            let icon = if item.is_separator() {
                None
            } else {
                let known = cache.remove(&key).or_else(|| next.get(&key).cloned());
                let icon = known.or_else(|| {
                    if self.background {
                        // From disk now; the shell's answer follows.
                        icons::from_disk(item, small, large, full, square).map(Rc::new)
                    } else {
                        icons::for_item(item, small, large, square).map(Rc::new)
                    }
                });
                if self.background && !self.fresh.contains(&key) && self.queued.insert(key.clone()) {
                    self.icon_jobs.push(IconJob {
                        key: key.clone(),
                        item: item.clone(),
                        small,
                        large,
                        bin_full: full,
                        square,
                    });
                }
                icon
            };
            if let Some(icon) = &icon {
                next.insert(key.clone(), icon.clone());
            }
            self.icons.push(icon);
            self.icon_keys.push(key);
        }
        self.icon_cache = next;
        let t = std::time::Instant::now();
        self.refresh_targets();
        crate::mark("  resolve shortcut targets", t);
        self.item_hover = vec![0.0; self.config.items.len()];
    }

    /// Works out the program behind each app item, from what's already
    /// known. Unknown or changed shortcuts are read now, or queued for the
    /// loader in the background.
    fn refresh_targets(&mut self) {
        let items = self.config.items.clone();
        let mut targets = Vec::with_capacity(items.len());
        let mut keep = HashMap::new();
        for item in &items {
            if item.kind != ItemKind::App {
                targets.push(None);
                continue;
            }
            let modified = std::fs::metadata(driftdock::config::expand_env(&item.path))
                .and_then(|m| m.modified())
                .ok();
            let (target, known) = match self.target_cache.get(&item.path) {
                Some((when, target)) if *when == modified => (target.clone(), true),
                _ if self.background => {
                    if self.queued.insert(format!("target:{}", item.path)) {
                        self.target_jobs.push(item.path.clone());
                    }
                    (None, false)
                }
                _ => (crate::running::resolve_target(&item.path), true),
            };
            if known {
                keep.insert(item.path.clone(), (modified, target.clone()));
            }
            targets.push(target);
        }
        // Only what's in use and current; the loader fills in the rest.
        self.target_cache = keep;
        self.targets = targets;
        let programs = std::mem::take(&mut self.last_programs);
        self.running = vec![false; self.config.items.len()];
        self.set_running(&programs);
    }

    /// Work for the background loader since the last call: icons to load
    /// and shortcuts to read.
    pub fn take_jobs(&mut self) -> (Vec<IconJob>, Vec<String>) {
        (std::mem::take(&mut self.icon_jobs), std::mem::take(&mut self.target_jobs))
    }

    /// The loader still has work out.
    pub fn loading(&self) -> bool {
        !self.queued.is_empty()
    }

    /// An icon came back from the loader. Returns true if the dock changed.
    pub fn icon_loaded(&mut self, key: &str, icon: Option<Icon>) -> bool {
        self.queued.remove(key);
        self.fresh.insert(key.to_string());
        let icon = icon.map(Rc::new);
        let mut changed = false;
        for (slot, k) in self.icons.iter_mut().zip(&self.icon_keys) {
            if k == key {
                *slot = icon.clone();
                changed = true;
            }
        }
        match &icon {
            Some(icon) if changed => {
                self.icon_cache.insert(key.to_string(), icon.clone());
            }
            _ => {
                self.icon_cache.remove(key);
            }
        }
        changed
    }

    /// A shortcut's target came back from the loader.
    pub fn target_loaded(&mut self, path: String, modified: Option<std::time::SystemTime>, target: Option<String>) {
        self.queued.remove(&format!("target:{path}"));
        self.target_cache.insert(path, (modified, target));
        self.refresh_targets();
    }

    /// The program an item runs (lowercased .exe path), if known.
    pub fn target(&self, index: usize) -> Option<&str> {
        self.targets.get(index)?.as_deref()
    }

    /// Updates running indicators. Returns true if any changed.
    pub fn set_running(&mut self, programs: &HashSet<String>) -> bool {
        let next: Vec<bool> = self
            .targets
            .iter()
            .map(|t| t.as_ref().is_some_and(|t| programs.contains(t)))
            .collect();
        let changed = next != self.running;
        self.running = next;
        self.last_programs = programs.clone();
        changed
    }

    pub fn has_recycle_bin(&self) -> bool {
        self.config.items.iter().any(|i| i.kind == ItemKind::RecycleBin)
    }

    /// Updates the Recycle Bin's full/empty state. Returns true if its icon changed.
    pub fn set_bin_full(&mut self, full: bool) -> bool {
        if full == self.bin_full {
            return false;
        }
        self.bin_full = full;
        self.reload_icons();
        true
    }

    pub fn set_mouse_window(&mut self, pos: Option<(f32, f32)>) {
        let pos = pos.map(|(x, y)| self.to_dock(x, y));
        if let Some((u, _)) = pos {
            self.last_u = u;
        } else if self.mouse.is_some() {
            self.schedule_hide();
        }
        self.mouse = pos;
    }

    pub fn mouse_over(&self) -> bool {
        self.mouse.is_some()
    }

    pub fn set_peek(&mut self, peek: bool) {
        match (self.peek_since.is_some(), peek) {
            (false, true) => self.peek_since = Some(Instant::now()),
            (true, false) => {
                self.peek_since = None;
                self.schedule_hide();
            }
            _ => {}
        }
    }

    pub fn set_hold(&mut self, hold: bool) {
        if self.hold && !hold {
            self.schedule_hide();
        }
        self.hold = hold;
    }

    fn schedule_hide(&mut self) {
        self.hide_at = Some(Instant::now() + self.delay());
    }

    pub fn is_hidden(&self) -> bool {
        self.reveal <= 0.0
    }

    /// Forces the dock to slide away (true) or lets it come back (false).
    pub fn set_tuck(&mut self, tuck: bool) {
        self.tuck = tuck;
    }

    /// Jumps past the screen edge at once, so the next reveal slides in from there.
    pub fn snap_hidden(&mut self) {
        self.reveal = 0.0;
    }

    pub fn start_click(&mut self, index: usize) {
        if self.settings().click_style != ClickStyle::None {
            self.click = Some((index, Instant::now()));
        }
    }

    fn hover_target(&self) -> f32 {
        if self.mouse.is_some() { 1.0 } else { 0.0 }
    }

    /// Which icon single-icon zoom/lift should raise, from the resting layout.
    fn item_hover_target(&self) -> Option<usize> {
        let (u, _) = self.mouse?;
        let slots = self.rest_layout();
        let i = index_at(&slots, u, self.spacing() / 2.0)?;
        slots[i].item.filter(|_| !slots[i].separator)
    }

    fn reveal_target(&self) -> f32 {
        if self.tuck && !self.hold && self.drag.is_none() && self.incoming.is_none() {
            return 0.0;
        }
        let waiting = self.hide_at.is_some_and(|t| Instant::now() < t);
        let peeking = self.peek_since.is_some_and(|t| t.elapsed() >= self.delay());
        let shown = !self.settings().autohide
            || self.mouse.is_some()
            || peeking
            || self.hold
            || self.drag.is_some()
            || self.incoming.is_some()
            || waiting;
        if shown { 1.0 } else { 0.0 }
    }

    pub fn animating(&self) -> bool {
        let target = self.item_hover_target();
        let items_moving = self.item_hover.iter().enumerate().any(|(i, &h)| {
            let t = if Some(i) == target { 1.0 } else { 0.0 };
            (h - t).abs() > f32::EPSILON
        });
        (self.hover - self.hover_target()).abs() > f32::EPSILON
            || self.hover_vel != 0.0
            || (self.reveal - self.reveal_target()).abs() > f32::EPSILON
            || self.click.is_some()
            || items_moving
            || self.gaps.iter().any(|g| !g.open || g.t < 1.0)
            || self.vanish.is_some()
    }

    pub fn tick(&mut self, dt: f32) {
        let speed = self.hover_speed();
        (self.hover, self.hover_vel) = spring(self.hover, self.hover_vel, self.hover_target(), speed, dt);
        self.reveal = approach(self.reveal, self.reveal_target(), self.reveal_speed() * dt);
        let target = self.item_hover_target();
        for (i, h) in self.item_hover.iter_mut().enumerate() {
            let t = if Some(i) == target { 1.0 } else { 0.0 };
            *h = approach(*h, t, speed * 1.3 * dt);
        }
        if let Some((_, start)) = self.click {
            if start.elapsed().as_secs_f32() >= CLICK_SECS {
                self.click = None;
            }
        }
        for g in &mut self.gaps {
            g.t = approach(g.t, if g.open { 1.0 } else { 0.0 }, speed * dt);
        }
        self.gaps.retain(|g| g.open || g.t > 0.0);
        if self.vanish.as_ref().is_some_and(|v| v.start.elapsed().as_secs_f32() >= PUFF_SECS) {
            self.vanish = None;
        }
    }

    /// With a blurring theme: where the shelf's glass is (window pixels) and
    /// its corner radius, so a blur can sit right behind it. Inset by the
    /// rim, which hides the blur's edge.
    pub fn blur_area(&self) -> Option<(Rect, f32)> {
        if !self.theme.blur {
            return None;
        }
        let glass = self.glass?;
        let rim = (self.theme.border_width * self.scale).max(1.0);
        let r = Rect::from_ltrb(glass.left() + rim, glass.top() + rim, glass.right() - rim, glass.bottom() - rim)?;
        // Clamped like the shelf's own outline, so a pill theme blurs a pill.
        let radius = (self.base() * self.theme.radius - rim).min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
        Some((r, radius))
    }

    /// Icon size at rest, in pixels.
    pub fn icon_px(&self) -> f32 {
        self.base()
    }

    /// The icon being dragged, where it is (window pixels), and whether
    /// letting go there would take it off the dock.
    pub fn drag_icon(&self) -> Option<(Picture<'_>, f32, f32, bool)> {
        let drag = self.drag.as_ref()?;
        let picture = if self.is_separator(Some(drag.index)) {
            Picture::Line(self.theme.separator)
        } else {
            Picture::Icon(self.icons.get(drag.index)?.as_ref().map(|i| i.pick(self.base())))
        };
        Some((picture, drag.x, drag.y, drag.outside))
    }

    /// An icon puffing away after being dragged off: the icon, where (window
    /// pixels), and how far along the puff is (0..1).
    pub fn vanishing(&self) -> Option<(Picture<'_>, f32, f32, f32)> {
        let v = self.vanish.as_ref()?;
        let t = (v.start.elapsed().as_secs_f32() / PUFF_SECS).min(1.0);
        let picture = if v.separator {
            Picture::Line(self.theme.separator)
        } else {
            Picture::Icon(v.icon.as_ref().map(|i| i.pick(self.base())))
        };
        Some((picture, v.x, v.y, t))
    }

    /// Makes the gap at `at` (if any) the one opening, and closes the rest.
    fn open_gap(&mut self, at: Option<usize>, full: f32) {
        let mut found = false;
        for g in &mut self.gaps {
            g.open = Some(g.at) == at;
            if g.open {
                g.full = full;
                found = true;
            }
        }
        if let (Some(at), false) = (at, found) {
            self.gaps.push(Gap { at, full, t: 0.0, open: true });
        }
    }

    /// `count` items were put on the dock at `at`: they take the place of
    /// the gap opened for them, and gaps after them move along.
    fn fill_gap(&mut self, at: usize, count: usize) {
        self.gaps.retain(|g| !(g.open && g.at == at));
        for g in &mut self.gaps {
            if g.at > at {
                g.at += count;
            }
        }
    }

    // ---- dragging --------------------------------------------------------

    pub fn begin_drag(&mut self, index: usize, x: f32, y: f32) {
        if index < self.config.items.len() {
            self.drag = Some(Drag {
                index,
                x,
                y,
                target: index,
                outside: false,
            });
            // The item leaves a fully open gap behind, so nothing jumps.
            let full = self.rest_len(&self.config.items[index]);
            self.gaps.clear();
            self.gaps.push(Gap { at: index, full, t: 1.0, open: true });
            self.update_drag(x, y);
        }
    }

    pub fn update_drag(&mut self, x: f32, y: f32) {
        let (w, h) = self.window_size();
        let margin = self.base() * 0.5;
        let outside = x < -margin || y < -margin || x > w as f32 + margin || y > h as f32 + margin;
        let (u, _) = self.to_dock(x, y);
        let Some(index) = self.drag.as_ref().map(|d| d.index) else {
            return;
        };
        // Count the other items whose resting centre is before the cursor.
        let others: Vec<Entry> = self
            .config
            .items
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(i, item)| Entry {
                item: Some(i),
                len: self.rest_len(item),
                open_gap: false,
            })
            .collect();
        let (starts, lens) = self.rest_positions(&others);
        let target = starts
            .iter()
            .zip(&lens)
            .filter(|(s, l)| *s + *l / 2.0 < u)
            .count();
        if let Some(drag) = self.drag.as_mut() {
            drag.x = x;
            drag.y = y;
            drag.target = target;
            drag.outside = outside;
        }
        let full = self.rest_len(&self.config.items[index]);
        self.open_gap((!outside).then_some(target), full);
    }

    /// Lets go of a dragged item: moves it to its new spot, or takes it off
    /// the dock if it was dropped outside. True if the items changed.
    pub fn end_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let items = &mut self.config.items;
        if drag.outside {
            // The gaps already count positions without it.
            items.remove(drag.index);
            self.vanish = Some(Vanish {
                icon: self.icons.get(drag.index).cloned().flatten(),
                separator: self.is_separator(Some(drag.index)),
                x: drag.x,
                y: drag.y,
                start: Instant::now(),
            });
            return true;
        }
        let to = drag.target.min(items.len() - 1);
        let item = items.remove(drag.index);
        items.insert(to, item);
        self.fill_gap(to, 1);
        to != drag.index
    }

    // ---- files dragged in from other programs ------------------------------

    /// Where files dropped at a window pixel would be added: before this many
    /// items. Worked out from the resting layout, not the one on screen: the
    /// gap that opens for the drop moves the icons, and judging by what's on
    /// screen would let that gap open and close under a still cursor.
    pub fn drop_index(&self, x: f32, y: f32) -> usize {
        let (u, _) = self.to_dock(x, y);
        let entries: Vec<Entry> = self
            .config
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| Entry {
                item: Some(i),
                len: self.rest_len(item),
                open_gap: false,
            })
            .collect();
        let (starts, lens) = self.rest_positions(&entries);
        starts.iter().zip(&lens).filter(|(s, l)| *s + *l / 2.0 < u).count()
    }

    /// Files started being dragged over the dock: load their icons to show
    /// where they'd land.
    pub fn drag_files_enter(&mut self, paths: &[String]) {
        let (small, large) = self.icon_sizes();
        let square = self.settings().square_icons;
        let icons = paths
            .iter()
            .take(MAX_PREVIEW)
            .map(|p| icons::for_item(&DockItem::from_path(p), small, large, square).map(Rc::new))
            .collect();
        self.incoming = Some(Incoming { icons, at: None, into: None });
    }

    /// The dock folder whose icon is under a window pixel, judged like
    /// `drop_index` from the resting layout. Only its middle counts, so the
    /// edges still drop beside it.
    fn folder_under(&self, x: f32, y: f32) -> Option<usize> {
        let (u, _) = self.to_dock(x, y);
        let entries: Vec<Entry> = self
            .config
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| Entry {
                item: Some(i),
                len: self.rest_len(item),
                open_gap: false,
            })
            .collect();
        let (starts, lens) = self.rest_positions(&entries);
        (0..entries.len()).find(|&i| {
            let item = &self.config.items[i];
            item.kind == ItemKind::Folder
                && driftdock::folders::is_owned(&item.path)
                && u > starts[i] + lens[i] * 0.2
                && u < starts[i] + lens[i] * 0.8
        })
    }

    /// Files are being dragged over the dock: open a gap holding their icons
    /// where they'd be added. The dock doesn't zoom meanwhile, so what's
    /// under the cursor is exactly where they'll go.
    /// Over the middle of a dock folder, they'd go into it instead: the
    /// folder lights up and no gap opens.
    pub fn drag_files_over(&mut self, x: f32, y: f32) -> Option<DropSpot> {
        let into = self.folder_under(x, y);
        let at = self.drop_index(x, y);
        let incoming = self.incoming.as_mut()?;
        incoming.into = into;
        if let Some(folder) = into {
            incoming.at = None;
            self.open_gap(None, 0.0);
            if self.mouse.is_some() {
                self.set_mouse_window(None);
            }
            return Some(DropSpot::Into(folder));
        }
        incoming.at = Some(at);
        let count = incoming.icons.len().max(1);
        let full = self.base() * count as f32 + self.spacing() * (count - 1) as f32;
        self.open_gap(Some(at), full);
        if self.mouse.is_some() {
            self.set_mouse_window(None);
        }
        Some(DropSpot::At(at))
    }

    /// The files were dragged away again.
    pub fn drag_files_leave(&mut self) {
        if self.incoming.take().is_some() {
            self.open_gap(None, 0.0);
            self.schedule_hide();
        }
    }

    /// The files were dropped: where they go. Going onto the dock, they keep
    /// their gap and preview until `insert_dropped` puts them in it.
    pub fn take_drop(&mut self) -> Option<DropSpot> {
        let incoming = self.incoming.as_ref()?;
        let spot = match (incoming.into, incoming.at) {
            (Some(folder), _) => Some(DropSpot::Into(folder)),
            (None, Some(at)) => Some(DropSpot::At(at)),
            (None, None) => None,
        };
        if !matches!(spot, Some(DropSpot::At(_))) {
            self.drag_files_leave();
        }
        self.schedule_hide();
        spot
    }

    /// Adds dropped files to the dock at `at`, in the gap opened for them.
    pub fn insert_dropped(&mut self, at: usize, items: Vec<DockItem>) {
        let at = at.min(self.config.items.len());
        let count = items.len();
        self.config.items.splice(at..at, items);
        self.fill_gap(at, count);
        self.incoming = None;
    }

    // ---- coordinates ------------------------------------------------------

    /// Dock coordinates to a window pixel.
    fn pt(&self, u: f32, d: f32) -> Point {
        let t = self.thickness as f32;
        match self.edge() {
            Edge::Bottom => Point::from_xy(u, t - d),
            Edge::Top => Point::from_xy(u, d),
            Edge::Left => Point::from_xy(d, u),
            Edge::Right => Point::from_xy(t - d, u),
        }
    }

    /// A box in dock coordinates to a window rectangle.
    fn rect(&self, u: f32, d: f32, len_u: f32, len_d: f32) -> Option<Rect> {
        let a = self.pt(u, d);
        let b = self.pt(u + len_u, d + len_d);
        Rect::from_ltrb(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
    }

    /// A window pixel to dock coordinates.
    pub fn to_dock(&self, x: f32, y: f32) -> (f32, f32) {
        let t = self.thickness as f32;
        match self.edge() {
            Edge::Bottom => (x, t - y),
            Edge::Top => (x, y),
            Edge::Left => (y, x),
            Edge::Right => (y, t - x),
        }
    }

    // ---- layout -----------------------------------------------------------

    fn rest_len(&self, item: &DockItem) -> f32 {
        if item.is_separator() {
            self.base() * SEPARATOR_WIDTH
        } else {
            self.base()
        }
    }

    /// The items in dock order, with a gap where a dragged item would land.
    fn order(&self) -> Vec<Entry> {
        let items = &self.config.items;
        let mut entries: Vec<Entry> = items
            .iter()
            .enumerate()
            .filter(|(i, _)| self.drag.as_ref().is_none_or(|d| d.index != *i))
            .map(|(i, item)| Entry {
                item: Some(i),
                len: self.rest_len(item),
                open_gap: false,
            })
            .collect();
        // Gaps, last first so earlier positions stay put. A gap takes up its
        // share of its length plus the spacing after it, so a closed gap
        // takes no room at all.
        let gap = self.spacing();
        let alone = entries.is_empty();
        let mut gaps: Vec<&Gap> = self.gaps.iter().collect();
        gaps.sort_by(|a, b| b.at.cmp(&a.at));
        for g in gaps {
            let grown = smoothstep(g.t);
            let len = if alone { g.full * grown } else { (g.full + gap) * grown - gap };
            let at = g.at.min(entries.len());
            entries.insert(at, Entry { item: None, len, open_gap: g.open });
        }
        entries
    }

    /// Where each entry starts along the dock with nothing hovered.
    fn rest_positions(&self, entries: &[Entry]) -> (Vec<f32>, Vec<f32>) {
        let gap = self.spacing();
        let lens: Vec<f32> = entries.iter().map(|e| e.len).collect();
        let total = lens.iter().sum::<f32>() + gap * lens.len().saturating_sub(1) as f32;
        let free = (self.length as f32 - total) / 2.0;
        let slide = (free - self.end_padding() - 4.0).max(0.0)
            * self.settings().centering.clamp(-100, 100) as f32
            / 100.0;
        let mut u = free + slide;
        let mut starts = Vec::with_capacity(lens.len());
        for len in &lens {
            starts.push(u);
            u += len + gap;
        }
        (starts, lens)
    }

    fn rest_layout(&self) -> Vec<Slot> {
        let entries = self.order();
        let (starts, lens) = self.rest_positions(&entries);
        entries
            .iter()
            .zip(starts.iter().zip(&lens))
            .map(|(e, (&u, &size))| Slot {
                item: e.item,
                u,
                size,
                factor: 0.0,
                lift: 0.0,
                bounce: 0.0,
                pulse: 1.0,
                flash: 0.0,
                separator: self.is_separator(e.item),
                open_gap: e.open_gap,
            })
            .collect()
    }

    fn is_separator(&self, item: Option<usize>) -> bool {
        item.and_then(|i| self.config.items.get(i))
            .is_some_and(|i| i.is_separator())
    }

    /// Positions and sizes of every item, with hover and click effects applied.
    pub fn layout(&self) -> Vec<Slot> {
        let entries = self.order();
        let n = entries.len();
        if n == 0 {
            return Vec::new();
        }
        let s = self.settings();
        let base = self.base();
        let gap = self.spacing();
        let (starts, lens) = self.rest_positions(&entries);
        let zoom = self.zoom();
        // Past either end the zoom centres on that end, so the end stays put
        // under the cursor. Otherwise the shelf would slide out from under a
        // cursor resting in its padding and slide back once the zoom let go.
        let mu = self.last_u.clamp(starts[0], starts[n - 1] + lens[n - 1]);

        let (positions, sizes, factor): (Vec<f32>, Vec<f32>, Vec<f32>) = if s.hover_style.spreads() {
            // Classic dock zoom: every pixel within `zoom_width` icons
            // of the cursor is stretched, most at the cursor, and everything
            // keeps its place relative to the spot under the cursor.
            let wave = Wave {
                style: s.hover_style,
                centre: mu,
                width: s.zoom_width.clamp(1, 20) as f32 * base,
                // The zoom opens and closes in a straight line over zoom_ms.
                amplitude: base * (zoom - 1.0) * self.hover,
            };
            let at_cursor = wave.integral(mu);
            let moved = |x: f32| x + (wave.integral(x) - at_cursor) / base;
            let mut pos: Vec<f32> = starts.iter().map(|&u| moved(u)).collect();
            let size: Vec<f32> = (0..n).map(|k| moved(starts[k] + lens[k]) - pos[k]).collect();
            if s.zoom_anchor == ZoomAnchor::Center {
                // Grow evenly on both sides, so the dock stays centred where it rests.
                let grow_lo = starts[0] - pos[0];
                let grow_hi = pos[n - 1] + size[n - 1] - (starts[n - 1] + lens[n - 1]);
                let shift = (grow_lo - grow_hi) / 2.0;
                pos.iter_mut().for_each(|p| *p += shift);
            }
            let span = (base * (zoom - 1.0)).max(1e-3);
            let factor = (0..n)
                .map(|k| ((size[k] - lens[k]) / span).clamp(0.0, 1.0))
                .collect();
            (pos, size, factor)
        } else {
            let factor: Vec<f32> = (0..n)
                .map(|k| {
                    let Some(i) =
                        entries[k].item.filter(|&i| !self.config.items[i].is_separator())
                    else {
                        return 0.0;
                    };
                    match s.hover_style {
                        HoverStyle::Zoom | HoverStyle::Lift => {
                            smoothstep(self.item_hover.get(i).copied().unwrap_or(0.0))
                        }
                        _ => 0.0,
                    }
                })
                .collect();
            let sizes: Vec<f32> = (0..n)
                .map(|k| {
                    if entries[k].item.is_none() || self.is_separator(entries[k].item) {
                        lens[k]
                    } else {
                        base * (1.0 + (zoom - 1.0) * factor[k])
                    }
                })
                .collect();
            let rest_total = lens.iter().sum::<f32>() + gap * (n - 1) as f32;
            let total = sizes.iter().sum::<f32>() + gap * (n - 1) as f32;
            let mut u = starts[0] - (total - rest_total) / 2.0;
            let mut pos = Vec::with_capacity(n);
            for size in &sizes {
                pos.push(u);
                u += size + gap;
            }
            (pos, sizes, factor)
        };

        (0..n)
            .map(|k| {
                let mut slot = Slot {
                    item: entries[k].item,
                    u: positions[k],
                    size: sizes[k],
                    factor: factor[k],
                    lift: if s.hover_style == HoverStyle::Lift {
                        base * LIFT_HEIGHT * factor[k]
                    } else {
                        0.0
                    },
                    bounce: 0.0,
                    pulse: 1.0,
                    flash: 0.0,
                    separator: self.is_separator(entries[k].item),
                    open_gap: entries[k].open_gap,
                };
                if let (Some((index, started)), Some(item)) = (self.click, entries[k].item) {
                    if index == item {
                        let t = (started.elapsed().as_secs_f32() / CLICK_SECS).min(1.0);
                        match s.click_style {
                            ClickStyle::Bounce => {
                                slot.bounce =
                                    base * BOUNCE_HEIGHT * (1.0 - t) * (t * 2.0 * PI).sin().abs();
                            }
                            ClickStyle::Pulse => slot.pulse = 1.0 + 0.22 * (t * PI).sin(),
                            ClickStyle::Flash => slot.flash = 1.0 - t,
                            ClickStyle::None => {}
                        }
                    }
                }
                slot
            })
            .collect()
    }

    /// Whether a window pixel is over the part of the dock that keeps it
    /// hovered: the shelf and its padding, out to the tip of the tallest icon.
    /// Labels and the shadow don't count. They move with the zoom, so counting
    /// them would let the dock shrink back under a still cursor, zoom again and
    /// slide away from it, over and over (the dock vibrates).
    pub fn hover_area_contains(&self, x: f32, y: f32) -> bool {
        if self.is_hidden() {
            return false;
        }
        let (u, d) = self.to_dock(x, y);
        let slots = self.layout();
        let pad = self.end_padding();
        let (lo, hi) = match (slots.first(), slots.last()) {
            (Some(first), Some(last)) => (first.u, last.u + last.size),
            _ => {
                let c = self.length as f32 / 2.0;
                (c - self.base(), c + self.base())
            }
        };
        let dy = (1.0 - smoothstep(self.reveal)) * self.thickness as f32;
        let far = slots
            .iter()
            .map(|s| self.near() + s.lift + s.size - dy)
            .fold(self.shelf_depth() - dy, f32::max);
        u >= lo - pad && u < hi + pad && d < far
    }

    /// Index of the item at a window pixel, counting half the gap on each side.
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        let (u, _) = self.to_dock(x, y);
        let slots = self.layout();
        slots[index_at(&slots, u, self.spacing() / 2.0)?].item
    }

    /// Where an item dropped at a window pixel should be inserted.
    pub fn insert_index(&self, x: f32, y: f32) -> usize {
        let (u, _) = self.to_dock(x, y);
        self.layout().iter().filter(|s| s.u + s.size / 2.0 < u).count()
    }

    /// The item's icon rectangle in window pixels, as currently drawn.
    pub fn item_rect(&self, index: usize) -> Option<Rect> {
        let slot = self.layout().into_iter().find(|s| s.item == Some(index))?;
        self.rect(slot.u, self.near() + slot.lift, slot.size, slot.size)
    }

    /// The middle of an item's resting icon, in window pixels.
    pub fn rest_point(&self, index: usize) -> Option<(f32, f32)> {
        let slot = self.rest_layout().into_iter().find(|s| s.item == Some(index))?;
        let p = self.pt(slot.u + slot.size / 2.0, self.near() + slot.size / 2.0);
        Some((p.x, p.y))
    }

    /// Start and end of the resting shelf along the dock. Used as the strip
    /// that brings a hidden dock back.
    pub fn rest_extent(&self) -> (f32, f32) {
        let slots = self.rest_layout();
        let pad = self.end_padding();
        match (slots.first(), slots.last()) {
            (Some(first), Some(last)) => (first.u - pad, last.u + last.size + pad),
            _ => {
                let c = self.length as f32 / 2.0;
                (c - self.base() - pad, c + self.base() + pad)
            }
        }
    }

    // ---- drawing ----------------------------------------------------------

    /// Draws the dock and returns the stretch along it that holds anything
    /// (start, end), in window pixels; only that part needs showing. Only
    /// that part is cleared and drawn, so the cost follows the dock's size,
    /// not the screen's.
    pub fn draw(&mut self, canvas: &mut Pixmap) -> (u32, u32) {
        let full = (0, self.length);
        // Fully hidden: draw nothing, so every pixel lets clicks through.
        if self.is_hidden() {
            self.glass = None;
            let c = self.length / 2;
            clear_along(canvas, self.edge(), c, (c + 1).min(self.length));
            return (c, (c + 1).min(self.length));
        }
        // Slide everything past the screen edge while hiding.
        let dy = (1.0 - smoothstep(self.reveal)) * self.thickness as f32;

        let slots = self.layout();
        let s = self.settings().clone();
        let base = self.base();
        let pad = self.end_padding();
        let near = self.near();
        let shadow = self.shadow();
        let (lo, hi) = match (slots.first(), slots.last()) {
            (Some(first), Some(last)) => (first.u, last.u + last.size),
            // Empty dock: keep a small shelf so files can be dropped on it.
            _ => {
                let c = self.length as f32 / 2.0;
                (c - base, c + base)
            }
        };
        let shelf_d0 = self.shelf_start() - dy;
        let shelf_d1 = self.shelf_depth() - dy;
        let theme = self.theme.clone();
        let shelf_alpha = s.theme_opacity.min(100) as f32 / 100.0;

        let hovered = self
            .mouse
            .filter(|_| self.drag.is_none())
            .and_then(|(u, _)| index_at(&slots, u, self.spacing() / 2.0))
            .filter(|&k| !slots[k].separator)
            .and_then(|k| slots[k].item);

        // The part of the window this frame uses: the shelf with its shadow,
        // the icons, and the label.
        let span = {
            let mut a = lo - pad - shadow - 2.0;
            let mut b = hi + pad + shadow + 2.0;
            for slot in &slots {
                a = a.min(slot.u - slot.size * 0.15);
                b = b.max(slot.u + slot.size * 1.15);
            }
            if hovered.is_some() && s.labels {
                let reach = MAX_LABEL_WIDTH * self.scale / 2.0 + self.label_px() * 2.0;
                if let Some(slot) = slots.iter().find(|sl| sl.item == hovered) {
                    let c = slot.u + slot.size / 2.0;
                    a = a.min(c - reach);
                    b = b.max(c + reach);
                }
            }
            let a = a.floor().clamp(0.0, self.length as f32) as u32;
            let b = b.ceil().clamp(0.0, self.length as f32) as u32;
            if b > a { (a, b) } else { full }
        };
        clear_along(canvas, self.edge(), span.0, span.1);

        // Layered windows only receive the mouse on non-transparent pixels.
        // An invisible (alpha 1) fill under the shelf, and over the icons while
        // zoomed, keeps the dock hoverable even with a see-through theme.
        let far = if self.hover > 0.0 {
            slots
                .iter()
                .map(|s| near + s.lift + s.size - dy)
                .fold(shelf_d1, f32::max)
        } else {
            shelf_d1
        };
        if let Some(r) = self.rect(lo - pad, shelf_d0, hi - lo + pad * 2.0, far - shelf_d0) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(0, 0, 0, 1);
            canvas.fill_rect(r, &paint, Transform::identity(), None);
        }

        self.glass = self.rect(lo - pad, shelf_d0, hi - lo + pad * 2.0, shelf_d1 - shelf_d0);

        // Shelf: the pre-drawn start, middle and end pieces.
        if self.skin.is_none() {
            self.skin = self.build_skin(shelf_alpha);
        }
        if let Some(skin) = &self.skin {
            let start = lo - pad - shadow;
            let len = (hi - lo + pad * 2.0 + shadow * 2.0).max(skin.cap * 2.0);
            let middle = len - skin.cap * 2.0;
            let vertical = self.edge().is_vertical();
            let paint = PixmapPaint {
                quality: FilterQuality::Nearest,
                ..Default::default()
            };
            let mut blit = |pm: &Pixmap, u: f32, stretch: f32| {
                let Some(r) = self.rect(u, -dy, 1.0, skin.depth) else { return };
                let (x, y) = (r.x().round(), r.y().round());
                let t = if vertical {
                    Transform::from_row(1.0, 0.0, 0.0, stretch, x, y)
                } else {
                    Transform::from_row(stretch, 0.0, 0.0, 1.0, x, y)
                };
                canvas.draw_pixmap(0, 0, pm.as_ref(), &paint, t, None);
            };
            let start = start.round();
            blit(&skin.start, start, 1.0);
            if middle >= 0.5 {
                blit(&skin.middle, start + skin.cap, middle.round());
            }
            blit(&skin.end, start + skin.cap + middle.round(), 1.0);
        }

        let quality = match s.quality {
            Quality::Low => FilterQuality::Nearest,
            Quality::Average => FilterQuality::Bilinear,
            Quality::High => FilterQuality::Bicubic,
        };
        let rest_opacity = s.icon_opacity.clamp(10, 100) as f32 / 100.0;

        for slot in &slots {
            let Some(i) = slot.item else { continue };
            if slot.separator && theme.short_separator {
                // The Mac's: a short solid line with round ends, level with
                // the icons.
                let width = (1.5 * self.scale).max(1.5);
                let height = base * 0.78;
                let mid = near + base / 2.0 - dy;
                let r = self.rect(slot.u + slot.size / 2.0 - width / 2.0, mid - height / 2.0, width, height);
                if let Some(path) = r.and_then(|r| rounded_rect(r, width / 2.0)) {
                    let mut paint = Paint {
                        anti_alias: true,
                        ..Default::default()
                    };
                    paint.set_color(faded(theme.separator, shelf_alpha));
                    canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
                continue;
            }
            if slot.separator {
                // Whole pixels, no anti-aliasing: tiny-skia's thin-line path
                // asserts on fractional rectangles this narrow.
                let width = self.scale.round().max(1.0);
                // A thin line across the shelf that fades out toward its far
                // side, like a classic dock separator. If the shelf is thin,
                // about an icon's height instead.
                let d0 = self.shelf_start() + 1.0;
                let d1 = (self.shelf_depth() - 1.0).max(near + base * 0.9);
                let r = self
                    .rect(
                        (slot.u + slot.size / 2.0 - width / 2.0).round(),
                        d0 - dy,
                        width,
                        d1 - d0,
                    )
                    .and_then(|r| {
                        Rect::from_xywh(r.x().round(), r.y().round(), r.width().round().max(1.0), r.height().round().max(1.0))
                    });
                if let Some(r) = r {
                    let paint = Paint {
                        anti_alias: false,
                        shader: gradient(
                            self.pt(0.0, d1 - dy),
                            self.pt(0.0, d0 - dy),
                            faded(theme.separator, 0.0),
                            faded(theme.separator, shelf_alpha),
                        ),
                        ..Default::default()
                    };
                    canvas.fill_rect(r, &paint, Transform::identity(), None);
                }
                continue;
            }

            let size = slot.size * slot.pulse;
            let inset = (slot.size - size) / 2.0;
            let d = near + slot.lift + slot.bounce + inset - dy;
            let Some(r) = self.rect(slot.u + inset, d, size, size) else {
                continue;
            };

            // A folder files are being dragged into lights up like an open one.
            let drop_into = self.incoming.as_ref().and_then(|c| c.into);
            let glow = if self.open_folder == Some(i) || drop_into == Some(i) {
                1.0
            } else if s.hover_glow && hovered == Some(i) {
                smoothstep(self.hover)
            } else {
                0.0
            };
            if glow > 0.0 {
                draw_glow(canvas, r, theme.glow, glow);
            }

            // "Zoom opaque": icons turn solid as they zoom (or when hovered,
            // for hover styles that don't zoom).
            let hover_boost = if hovered == Some(i) { smoothstep(self.hover) } else { 0.0 };
            let opacity = if s.zoom_opaque {
                rest_opacity + (1.0 - rest_opacity) * slot.factor.max(hover_boost)
            } else {
                rest_opacity
            };
            match self.icons.get(i).and_then(|icon| icon.as_ref()) {
                Some(icon) => {
                    let pixmap = icon.pick(size);
                    draw_icon(canvas, pixmap, r, opacity, BlendMode::SourceOver, quality);
                    if slot.flash > 0.0 {
                        draw_icon(canvas, pixmap, r, slot.flash * 0.75, BlendMode::Plus, quality);
                    }
                }
                None => draw_placeholder(canvas, r),
            }

            // In the gap between the icons and the shelf's rim, inside the glass.
            if s.running_indicators && self.running.get(i).copied().unwrap_or(false) {
                let rim = (theme.border_width * self.scale).max(1.0);
                let floor = self.shelf_start() + rim;
                let centre = self.pt(slot.u + slot.size / 2.0, (floor + near) / 2.0 - dy);
                draw_dot(canvas, centre, 1.9 * self.scale, theme.indicator);
            }
        }

        // The dragged icon itself floats in its own window (ghost.rs), so it
        // can follow the cursor off the dock.

        // Files dragged in from another program, waiting in their gap.
        // They grow with their gap, centred in it.
        if let Some(incoming) = &self.incoming {
            let gap_slot = slots.iter().find(|sl| sl.open_gap);
            let grown = self.gaps.iter().find(|g| g.open).map_or(0.0, |g| smoothstep(g.t));
            if let (Some(_), Some(slot)) = (incoming.at, gap_slot) {
                let n = incoming.icons.len() as f32;
                let size = base * grown;
                let step = (base + self.spacing()) * grown;
                let first = slot.u + slot.size / 2.0 - (step * n - self.spacing() * grown) / 2.0;
                for (k, icon) in incoming.icons.iter().enumerate() {
                    let u = first + k as f32 * step;
                    let d = near + (base - size) / 2.0 - dy;
                    let Some(r) = self.rect(u, d, size, size) else { continue };
                    match icon {
                        Some(icon) => draw_icon(
                            canvas,
                            icon.pick(base),
                            r,
                            0.75 * grown,
                            BlendMode::SourceOver,
                            quality,
                        ),
                        None => draw_placeholder(canvas, r),
                    }
                }
            }
        }

        if s.labels && self.hover > 0.0 {
            if let Some(i) = hovered {
                if let Some(slot) = slots.iter().find(|sl| sl.item == Some(i)) {
                    // Sit past the icon's resting far side, so a bounce doesn't move it.
                    let far_side = near + slot.lift + slot.size - dy;
                    let centre = slot.u + slot.size / 2.0;
                    self.draw_label(canvas, i, centre, far_side);
                }
            }
        }
        span
    }

    /// Pre-draws the shelf for the current theme, size and edge: a soft
    /// shadow, the glass with its gradient, and the rim.
    fn build_skin(&self, alpha: f32) -> Option<ShelfSkin> {
        let theme = &self.theme;
        let shadow = self.shadow().round();
        let radius = (self.base() * theme.radius).max(0.0);
        let d0 = self.shelf_start();
        let d1 = self.shelf_depth();
        let cap = (shadow + radius + 2.0 * self.scale).ceil().max(2.0);
        let depth = (d1 + shadow).ceil().max(1.0);
        let (len, h) = (cap as u32 * 2 + 1, depth as u32);
        // Drawn as for a bottom dock: d = 0 is the bottom row.
        let mut pm = Pixmap::new(len, h)?;
        let glass = Rect::from_ltrb(shadow, depth - d1, len as f32 - shadow, depth - d0)?;
        let path = rounded_rect(glass, radius)?;
        if shadow > 0.0 {
            let mut mask = Pixmap::new(len, h)?;
            let mut paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            paint.set_color(faded(theme.shadow, alpha));
            mask.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            blur(&mut mask, (shadow / 2.0).max(1.0) as usize);
            // Only outside the glass, so the glass stays clear.
            paint.blend_mode = BlendMode::Clear;
            mask.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
            pm.draw_pixmap(0, 0, mask.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        let mut paint = Paint {
            anti_alias: true,
            shader: gradient(
                Point::from_xy(0.0, glass.top()),
                Point::from_xy(0.0, glass.bottom()),
                faded(theme.shelf_far, alpha),
                faded(theme.shelf_near, alpha),
            ),
            ..Default::default()
        };
        pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        if theme.border_width > 0.0 && theme.border[3] > 0 {
            paint.shader = Shader::SolidColor(faded(theme.border, alpha));
            let width = (theme.border_width * self.scale).max(1.0);
            let inner = Rect::from_ltrb(
                glass.left() + width / 2.0,
                glass.top() + width / 2.0,
                glass.right() - width / 2.0,
                glass.bottom() - width / 2.0,
            )
            .and_then(|r| rounded_rect(r, (radius - width / 2.0).max(0.0)));
            if let Some(inner) = inner {
                let stroke = Stroke {
                    width,
                    ..Default::default()
                };
                pm.stroke_path(&inner, &paint, &stroke, Transform::identity(), None);
            }
        }
        let pm = orient(&pm, self.edge());
        let piece = |at: u32, n: u32| {
            let r = if self.edge().is_vertical() {
                tiny_skia::IntRect::from_xywh(0, at as i32, h, n)
            } else {
                tiny_skia::IntRect::from_xywh(at as i32, 0, n, h)
            }?;
            pm.clone_rect(r)
        };
        let c = cap as u32;
        Some(ShelfSkin {
            start: piece(0, c)?,
            middle: piece(c, 1)?,
            end: piece(c + 1, c)?,
            cap,
            depth,
        })
    }

    fn draw_label(&mut self, canvas: &mut Pixmap, index: usize, centre_u: f32, far_side: f32) {
        let name = self.config.items[index].name.clone();
        if name.trim().is_empty() {
            return;
        }
        let s = self.config.settings.clone();
        let key = format!(
            "{name}\u{0}{}|{}|{:?}|{:?}|{}|{:?}|{}|{}",
            self.font_key, s.label_size, s.label_color, s.label_outline,
            s.label_outline_opacity, s.label_shadow, s.label_shadow_opacity, self.scale
        );
        if self.label_cache.as_ref().is_none_or(|(cached, _)| *cached != key) {
            let max_w = MAX_LABEL_WIDTH * self.scale;
            self.label_cache = self
                .font
                .as_ref()
                .and_then(|f| f.render_styled(&name, &s, self.scale, max_w))
                .map(|pm| (key, pm));
        }
        let Some((_, text)) = &self.label_cache else {
            return;
        };

        let alpha = smoothstep(self.hover);
        let (bx, by) = self.bubble_pad();
        let w = text.width() as f32 + bx * 2.0;
        let h = text.height() as f32 + by * 2.0;
        // Along/across the dock depends on its orientation.
        let (along, across) = if self.edge().is_vertical() { (h, w) } else { (w, h) };
        let u = (centre_u - along / 2.0).clamp(2.0, (self.length as f32 - along - 2.0).max(2.0));
        let Some(r) = self.rect(u, far_side + 2.0 * self.scale, along, across) else {
            return;
        };
        let (x, y) = (r.x().round(), r.y().round());

        if s.label_background {
            if let Some(path) = Rect::from_xywh(x, y, w, h).and_then(|r| rounded_rect(r, h / 2.0)) {
                let mut paint = Paint {
                    anti_alias: true,
                    ..Default::default()
                };
                paint.set_color(faded(self.theme.label_bg, alpha));
                canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                if self.theme.label_border[3] > 0 {
                    paint.set_color(faded(self.theme.label_border, alpha));
                    let stroke = Stroke {
                        width: self.scale.max(1.0),
                        ..Default::default()
                    };
                    canvas.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }

        let paint = PixmapPaint {
            opacity: alpha,
            quality: FilterQuality::Nearest,
            ..Default::default()
        };
        canvas.draw_pixmap(
            (x + bx).round() as i32,
            (y + by).round() as i32,
            text.as_ref(),
            &paint,
            Transform::identity(),
            None,
        );
    }
}

struct Entry {
    item: Option<usize>,
    len: f32,
    /// A gap that's opening, not closing.
    open_gap: bool,
}

/// How much each pixel along the dock grows around the cursor, following the
/// classic Bubble / Plateau / Flat zoom: within `width`
/// pixels centred on the cursor a pixel grows by `amplitude * g(t)` where t
/// runs 0..1 across that width and g is sin(πt) for Bubble, min(2·sin(πt), 1)
/// for Plateau and 1 for Flat. Dividing by the icon size turns that into how
/// far the pixel stretches, so an icon right under the cursor reaches about
/// the zoom size and its neighbours less.
struct Wave {
    style: HoverStyle,
    centre: f32,
    width: f32,
    amplitude: f32,
}

impl Wave {
    /// Total growth of every pixel before `x` (the integral of the wave).
    fn integral(&self, x: f32) -> f32 {
        if self.amplitude <= 0.0 || self.width <= 0.0 {
            return 0.0;
        }
        let w = self.width;
        let t = ((x - self.centre) / w + 0.5).clamp(0.0, 1.0);
        let area = match self.style {
            HoverStyle::Flat => t,
            HoverStyle::Plateau => {
                // 2·sin(πt) reaches 1 at t = 1/6 and leaves it at t = 5/6.
                let ramp = |t: f32| 2.0 / PI * (1.0 - (PI * t).cos());
                let (a, b) = (1.0 / 6.0, 5.0 / 6.0);
                if t <= a {
                    ramp(t)
                } else if t <= b {
                    ramp(a) + (t - a)
                } else {
                    ramp(a) + (b - a) + 2.0 / PI * ((PI * b).cos() - (PI * t).cos())
                }
            }
            _ => (1.0 - (PI * t).cos()) / PI,
        };
        self.amplitude * w * area
    }
}

/// Clears the part of the canvas from `a` to `b` along the dock.
fn clear_along(canvas: &mut Pixmap, edge: Edge, a: u32, b: u32) {
    let w = canvas.width() as usize;
    let h = canvas.height() as usize;
    let data = canvas.data_mut();
    if edge.is_vertical() {
        let (a, b) = ((a as usize).min(h), (b as usize).min(h));
        data[a * w * 4..b * w * 4].fill(0);
    } else {
        let (a, b) = ((a as usize).min(w), (b as usize).min(w));
        for row in data.chunks_exact_mut(w * 4) {
            row[a * 4..b * 4].fill(0);
        }
    }
}

/// Turns a shelf drawn for a bottom dock to face another edge.
fn orient(pm: &Pixmap, edge: Edge) -> Pixmap {
    let (w, h) = (pm.width(), pm.height());
    let (ow, oh) = if edge.is_vertical() { (h, w) } else { (w, h) };
    let Some(mut out) = Pixmap::new(ow, oh) else {
        return pm.clone();
    };
    let src = pm.data();
    let dst = out.data_mut();
    for y in 0..h {
        for x in 0..w {
            // d counts rows up from the bottom (the screen edge).
            let d = h - 1 - y;
            let (ox, oy) = match edge {
                Edge::Bottom => (x, y),
                Edge::Top => (x, d),
                Edge::Left => (d, x),
                Edge::Right => (y, x),
            };
            let s = ((y * w + x) * 4) as usize;
            let o = ((oy * ow + ox) * 4) as usize;
            dst[o..o + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Softens a pixmap with three box blurs (close to a Gaussian).
fn blur(pm: &mut Pixmap, radius: usize) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut buf: Vec<[f32; 4]> = pm
        .data()
        .chunks_exact(4)
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32, p[3] as f32])
        .collect();
    let mut tmp = buf.clone();
    let box_pass = |src: &[[f32; 4]], dst: &mut [[f32; 4]], len: usize, count: usize, at: &dyn Fn(usize, usize) -> usize| {
        let r = radius as isize;
        let norm = 1.0 / (2 * radius + 1) as f32;
        for line in 0..count {
            for i in 0..len {
                let mut acc = [0.0f32; 4];
                for k in -r..=r {
                    let j = i as isize + k;
                    if j >= 0 && (j as usize) < len {
                        let p = src[at(line, j as usize)];
                        for c in 0..4 {
                            acc[c] += p[c];
                        }
                    }
                }
                dst[at(line, i)] = acc.map(|v| v * norm);
            }
        }
    };
    for _ in 0..3 {
        box_pass(&buf, &mut tmp, w, h, &|line, i| line * w + i);
        box_pass(&tmp, &mut buf, h, w, &|line, i| i * w + line);
    }
    for (d, p) in pm.data_mut().chunks_exact_mut(4).zip(&buf) {
        let a = p[3].round().clamp(0.0, 255.0);
        for c in 0..3 {
            d[c] = p[c].round().clamp(0.0, a) as u8;
        }
        d[3] = a as u8;
    }
}

fn index_at(slots: &[Slot], u: f32, half_gap: f32) -> Option<usize> {
    slots
        .iter()
        .position(|s| u >= s.u - half_gap && u < s.u + s.size + half_gap)
}

fn approach(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

/// One step of a critically damped spring pulling `value` (0..1) toward
/// `target`: it starts gently, never overshoots on its own, and keeps its
/// velocity when the target flips halfway, so a quick in-and-out of the
/// mouse eases round instead of reversing with a jolt. `speed` is 1 / the
/// time it should take (it's ~98% there by then). Solved exactly, so it's
/// smooth whatever the frame time. Returns the new value and velocity.
fn spring(value: f32, vel: f32, target: f32, speed: f32, dt: f32) -> (f32, f32) {
    if !speed.is_finite() {
        return (target, 0.0);
    }
    // (1 + wt)e^-wt falls to 2% at wt ≈ 5.8.
    let w = 5.8 * speed;
    let e0 = value - target;
    let c = vel + w * e0;
    let decay = (-w * dt.max(0.0)).exp();
    let e = (e0 + c * dt) * decay;
    let v = (vel - w * c * dt) * decay;
    let x = target + e;
    // Settled, or pushed past an end by leftover speed: stop there.
    // (0.4% of the zoom is well under a pixel.)
    if e.abs() < 4e-3 && v.abs() < 5e-2 {
        return (target, 0.0);
    }
    if !(0.0..=1.0).contains(&x) {
        return (x.clamp(0.0, 1.0), 0.0);
    }
    (x, v)
}

pub fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn color(c: Rgba) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

pub fn faded(c: Rgba, alpha: f32) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], (c[3] as f32 * alpha.clamp(0.0, 1.0)) as u8)
}

/// Draws `icon` scaled into `r`.
pub fn draw_icon(
    canvas: &mut Pixmap,
    icon: &Pixmap,
    r: Rect,
    opacity: f32,
    blend: BlendMode,
    quality: FilterQuality,
) {
    let s = r.width() / icon.width() as f32;
    let (transform, quality) = if (s - 1.0).abs() < 0.01 {
        // Exact size: snap to whole pixels so resting icons stay crisp.
        (
            Transform::from_translate(r.x().round(), r.y().round()),
            FilterQuality::Nearest,
        )
    } else {
        (Transform::from_row(s, 0.0, 0.0, s, r.x(), r.y()), quality)
    };
    let paint = PixmapPaint {
        opacity: opacity.clamp(0.0, 1.0),
        blend_mode: blend,
        quality,
    };
    canvas.draw_pixmap(0, 0, icon.as_ref(), &paint, transform, None);
}

fn draw_glow(canvas: &mut Pixmap, r: Rect, glow: Rgba, strength: f32) {
    let centre = Point::from_xy(r.x() + r.width() / 2.0, r.y() + r.height() / 2.0);
    radial(canvas, centre, r.width() * 0.75, glow, strength);
}

/// A small glowing dot, used for running indicators.
fn draw_dot(canvas: &mut Pixmap, centre: Point, radius: f32, c: Rgba) {
    radial(canvas, centre, radius * 2.2, c, 0.35);
    let mut pb = PathBuilder::new();
    pb.push_circle(centre.x, centre.y, radius);
    if let Some(path) = pb.finish() {
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(color(c));
        canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn radial(canvas: &mut Pixmap, centre: Point, radius: f32, c: Rgba, strength: f32) {
    let shader = RadialGradient::new(
        centre,
        centre,
        radius,
        vec![
            GradientStop::new(0.0, faded(c, strength)),
            GradientStop::new(1.0, faded(c, 0.0)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    );
    let (Some(shader), Some(area)) = (
        shader,
        Rect::from_xywh(centre.x - radius, centre.y - radius, radius * 2.0, radius * 2.0),
    ) else {
        return;
    };
    let paint = Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    canvas.fill_rect(area, &paint, Transform::identity(), None);
}

pub fn draw_placeholder(canvas: &mut Pixmap, r: Rect) {
    let inset = r.width() * 0.08;
    let Some(rect) = Rect::from_xywh(
        r.x() + inset,
        r.y() + inset,
        r.width() - inset * 2.0,
        r.height() - inset * 2.0,
    ) else {
        return;
    };
    if let Some(path) = rounded_rect(rect, r.width() * 0.2) {
        let paint = Paint {
            anti_alias: true,
            shader: gradient(
                Point::from_xy(0.0, rect.top()),
                Point::from_xy(0.0, rect.bottom()),
                Color::from_rgba8(110, 130, 175, 255),
                Color::from_rgba8(55, 65, 100, 255),
            ),
            ..Default::default()
        };
        canvas.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    }
}

pub fn gradient(from_pt: Point, to_pt: Point, from: Color, to: Color) -> Shader<'static> {
    if from_pt == to_pt {
        return Shader::SolidColor(to);
    }
    LinearGradient::new(
        from_pt,
        to_pt,
        vec![GradientStop::new(0.0, from), GradientStop::new(1.0, to)],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(to))
}

pub fn rounded_rect(r: Rect, radius: f32) -> Option<Path> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rt - rad, t);
    pb.quad_to(rt, t, rt, t + rad);
    pb.line_to(rt, b - rad);
    pb.quad_to(rt, b, rt - rad, b);
    pb.line_to(l + rad, b);
    pb.quad_to(l, b, l, b - rad);
    pb.line_to(l, t + rad);
    pb.quad_to(l, t, l + rad, t);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::spring;

    fn run(mut x: f32, mut v: f32, target: f32, frames: usize, dt: f32) -> (f32, f32) {
        for _ in 0..frames {
            (x, v) = spring(x, v, target, 5.0, dt);
        }
        (x, v)
    }

    #[test]
    fn the_zoom_opens_smoothly_and_settles_on_time() {
        // 200 ms zoom at 144 Hz: rises steadily, never past 1, done by 0.3 s.
        let (mut x, mut v, mut last) = (0.0f32, 0.0f32, 0.0f32);
        for _ in 0..44 {
            (x, v) = spring(x, v, 1.0, 5.0, 1.0 / 144.0);
            assert!(x >= last && x <= 1.0);
            last = x;
        }
        assert_eq!((x, v), (1.0, 0.0));
    }

    #[test]
    fn the_frame_rate_does_not_change_the_motion() {
        let (a, _) = run(0.0, 0.0, 1.0, 6, 1.0 / 60.0);
        let (b, _) = run(0.0, 0.0, 1.0, 24, 1.0 / 240.0);
        assert!((a - b).abs() < 1e-3, "{a} vs {b}");
    }

    #[test]
    fn leaving_halfway_in_turns_round_without_a_jump() {
        let (x, v) = run(0.0, 0.0, 1.0, 10, 1.0 / 144.0);
        assert!(v > 0.0);
        let (x2, v2) = spring(x, v, 0.0, 5.0, 1.0 / 144.0);
        // Still carried a little further up by its momentum, then back down.
        assert!(x2 >= x && (x2 - x) < 0.05);
        assert!(v2 < v);
        let (end, vel) = run(x2, v2, 0.0, 200, 1.0 / 144.0);
        assert_eq!((end, vel), (0.0, 0.0));
    }
}
