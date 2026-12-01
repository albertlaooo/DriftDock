//! A small click-through window that carries a dragged icon anywhere on
//! screen, and plays a puff of smoke when the icon is dropped off the dock.
//! The dock's own window only covers the dock, so it can't draw either.

use std::f32::consts::TAU;

use tiny_skia::{
    BlendMode, Color, FilterQuality, GradientStop, Paint, Pixmap, Point, RadialGradient, Rect,
    SpreadMode, Transform,
};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_TOPMOST, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow,
    WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::dock::{draw_icon, draw_placeholder};
use crate::surface::Surface;

pub const CLASS: PCWSTR = w!("DriftDockGhost");

/// What the ghost window carries: an icon (or the placeholder for one that
/// didn't load), or a separator's line in its colour.
#[derive(Clone, Copy)]
pub enum Picture<'a> {
    Icon(Option<&'a Pixmap>),
    Line([u8; 4]),
}

/// How long the puff of smoke lasts.
pub const PUFF_SECS: f32 = 0.45;

/// Mouse clicks go straight through to whatever is underneath.
pub extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The window size that fits an icon of `icon_px` and its puff of smoke.
pub fn size_for(icon_px: f32) -> u32 {
    (icon_px * 2.5).ceil().max(16.0) as u32
}

pub struct Ghost {
    hwnd: HWND,
    surface: Surface,
    canvas: Pixmap,
    size: u32,
    shown: bool,
}

impl Ghost {
    pub fn new(instance: HINSTANCE, size: u32) -> Option<Self> {
        let surface = Surface::new(size, size).ok()?;
        let canvas = Pixmap::new(size, size)?;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                size as i32,
                size as i32,
                None,
                None,
                instance,
                None,
            )
            .ok()?
        };
        Some(Ghost { hwnd, surface, canvas, size, shown: false })
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    /// The dragged icon, centred on `centre` (screen pixels).
    pub fn show_icon(&mut self, icon: Picture, px: f32, centre: POINT, opacity: f32) {
        self.canvas.fill(Color::TRANSPARENT);
        let c = self.size as f32 / 2.0;
        self.icon(icon, px, c, opacity);
        self.present(centre);
    }

    /// The puff of smoke, `t` of the way through (0..1): the icon swells and
    /// fades while soft clouds billow out from it and thin away.
    pub fn show_puff(&mut self, icon: Picture, px: f32, centre: POINT, t: f32) {
        let t = t.clamp(0.0, 1.0);
        let out = 1.0 - (1.0 - t).powi(3);
        let fade = (1.0 - t).powi(2);
        self.canvas.fill(Color::TRANSPARENT);
        let c = self.size as f32 / 2.0;

        self.icon(icon, px * (1.0 + 0.35 * out), c, 0.45 * (1.0 - t).powi(3));

        const CLOUDS: usize = 9;
        for k in 0..CLOUDS {
            // Alternate big and small clouds, a little off an even ring.
            let big = k % 2 == 0;
            let angle = k as f32 * TAU / CLOUDS as f32 + if big { 0.0 } else { 0.25 };
            let dist = px * (0.12 + if big { 0.6 } else { 0.45 } * out);
            let r = px * (0.2 + 0.2 * out) * if big { 1.0 } else { 0.75 };
            let p = Point::from_xy(c + angle.cos() * dist, c + angle.sin() * dist);
            // A faint grey rim keeps the cloud visible on light backgrounds.
            puff(&mut self.canvas, p, r * 1.2, [70, 76, 90], 0.22 * fade);
            puff(&mut self.canvas, p, r, [240, 243, 250], 0.75 * fade);
        }
        let core = px * (0.45 - 0.15 * t);
        puff(&mut self.canvas, Point::from_xy(c, c), core, [245, 247, 252], 0.65 * fade);
        self.present(centre);
    }

    pub fn hide(&mut self) {
        if self.shown {
            self.shown = false;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }

    fn icon(&mut self, icon: Picture, px: f32, c: f32, opacity: f32) {
        let Some(r) = Rect::from_xywh(c - px / 2.0, c - px / 2.0, px, px) else {
            return;
        };
        let icon = match icon {
            Picture::Icon(icon) => icon,
            Picture::Line(colour) => {
                // A separator: its thin upright line, as on the dock.
                let w = (px * 0.05).max(2.0);
                if let Some(line) = Rect::from_xywh(c - w / 2.0, c - px * 0.4, w, px * 0.8) {
                    let mut paint = tiny_skia::Paint {
                        anti_alias: true,
                        ..Default::default()
                    };
                    let a = (colour[3] as f32 * opacity.clamp(0.0, 1.0)).round() as u8;
                    paint.set_color_rgba8(colour[0], colour[1], colour[2], a.max(1));
                    self.canvas.fill_rect(line, &paint, tiny_skia::Transform::identity(), None);
                }
                return;
            }
        };
        match icon {
            Some(icon) => draw_icon(
                &mut self.canvas,
                icon,
                r,
                opacity,
                BlendMode::SourceOver,
                FilterQuality::Bicubic,
            ),
            None if opacity > 0.3 => draw_placeholder(&mut self.canvas, r),
            None => {}
        }
    }

    fn present(&mut self, centre: POINT) {
        let half = self.size as i32 / 2;
        let pos = POINT { x: centre.x - half, y: centre.y - half };
        let area = (0, 0, self.size, self.size);
        if let Err(err) = self.surface.present(self.hwnd, &self.canvas, pos, area) {
            eprintln!("could not draw the dragged icon: {err}");
            return;
        }
        if !self.shown {
            self.shown = true;
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

impl Drop for Ghost {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// A soft round cloud of colour `rgb`, solid-ish in the middle and fading out.
fn puff(canvas: &mut Pixmap, centre: Point, radius: f32, rgb: [u8; 3], alpha: f32) {
    if alpha <= 0.0 || radius <= 0.0 {
        return;
    }
    let colour = |a: f32| Color::from_rgba8(rgb[0], rgb[1], rgb[2], (a.clamp(0.0, 1.0) * 255.0) as u8);
    let shader = RadialGradient::new(
        centre,
        centre,
        radius,
        vec![
            GradientStop::new(0.0, colour(alpha)),
            GradientStop::new(0.55, colour(alpha * 0.7)),
            GradientStop::new(1.0, colour(0.0)),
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
    let paint = Paint { shader, anti_alias: true, ..Default::default() };
    canvas.fill_rect(area, &paint, Transform::identity(), None);
}
