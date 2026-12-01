//! Text rendering for labels and folder popups.

use std::path::PathBuf;

use fontdue::layout::{CoordinateSystem, Layout, LayoutSettings, TextStyle};
use fontdue::{Font, FontSettings};
use driftdock::config::Settings;
use driftdock::fonts;
use driftdock::theme::Rgba;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

pub struct LabelFont {
    font: Font,
}

impl LabelFont {
    /// Loads an installed family in the given style, falling back to Segoe UI
    /// Semibold, Segoe UI, then Arial. None means text is skipped.
    pub fn load(family: &str, bold: bool, italic: bool) -> Option<Self> {
        let chosen = fonts::find(family, bold, italic)
            .and_then(|face| Self::from_file(&face.path, face.index));
        chosen.or_else(Self::fallback)
    }

    fn fallback() -> Option<Self> {
        let dir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("Fonts");
        ["seguisb.ttf", "segoeui.ttf", "arial.ttf"]
            .iter()
            .find_map(|name| Self::from_file(&dir.join(name), 0))
    }

    fn from_file(path: &std::path::Path, index: u32) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let settings = FontSettings {
            collection_index: index,
            ..Default::default()
        };
        Font::from_bytes(bytes, settings).ok().map(|font| Self { font })
    }

    fn layout(&self, text: &str, px: f32) -> Layout {
        let mut layout = Layout::new(CoordinateSystem::PositiveYDown);
        layout.reset(&LayoutSettings::default());
        layout.append(&[&self.font], &TextStyle::new(text, px, 0));
        layout
    }

    /// Width of `text` in pixels.
    pub fn measure(&self, text: &str, px: f32) -> f32 {
        self.layout(text, px)
            .glyphs()
            .iter()
            .map(|g| g.x + g.width as f32)
            .fold(0.0, f32::max)
    }

    /// `text`, shortened with an ellipsis so it fits in `max_width` pixels.
    pub fn fit(&self, text: &str, px: f32, max_width: f32) -> String {
        if self.measure(text, px) <= max_width {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let candidate: String = chars[..mid].iter().chain(['…'].iter()).collect();
            if self.measure(&candidate, px) <= max_width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        chars[..lo].iter().chain(['…'].iter()).collect()
    }

    /// Rasterises `text` at `px` pixels in `color`, as premultiplied RGBA.
    pub fn render(&self, text: &str, px: f32, color: Rgba) -> Option<Pixmap> {
        let layout = self.layout(text, px);
        let glyphs = layout.glyphs();
        let width = glyphs
            .iter()
            .map(|g| g.x + g.width as f32)
            .fold(0.0, f32::max)
            .ceil() as u32;
        let height = layout.height().ceil() as u32;
        let mut pixmap = Pixmap::new(width.max(1), height.max(1))?;
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        let data = pixmap.data_mut();
        let [r, g, b, a] = color.map(|c| c as u32);

        for glyph in glyphs {
            if glyph.width == 0 || glyph.height == 0 {
                continue;
            }
            let (_, coverage) = self.font.rasterize_config(glyph.key);
            let (gx, gy) = (glyph.x.round() as i32, glyph.y.round() as i32);
            for y in 0..glyph.height {
                for x in 0..glyph.width {
                    let (px, py) = (gx + x as i32, gy + y as i32);
                    if px < 0 || py < 0 || px >= w || py >= h {
                        continue;
                    }
                    let i = ((py * w + px) * 4) as usize;
                    let alpha = coverage[y * glyph.width + x] as u32 * a / 255;
                    if alpha as u8 <= data[i + 3] {
                        continue;
                    }
                    data[i] = (r * alpha / 255) as u8;
                    data[i + 1] = (g * alpha / 255) as u8;
                    data[i + 2] = (b * alpha / 255) as u8;
                    data[i + 3] = alpha as u8;
                }
            }
        }
        Some(pixmap)
    }

    /// A dock label: text with the outline and drop shadow from settings.
    pub fn render_styled(&self, text: &str, s: &Settings, scale: f32, max_width: f32) -> Option<Pixmap> {
        let px = s.label_size.clamp(6, 72) as f32 * scale;
        let text = self.fit(text, px, max_width);
        let main = self.render(&text, px, s.label_color)?;

        let outline_alpha = s.label_outline_opacity.min(100) as f32 / 100.0;
        let shadow_alpha = s.label_shadow_opacity.min(100) as f32 / 100.0;
        let ring = if outline_alpha > 0.0 { scale.round().max(1.0) as i32 } else { 0 };
        let shadow = if shadow_alpha > 0.0 { (scale * 2.0).round().max(1.0) as i32 } else { 0 };
        let pad = ring + shadow;

        let mut out = Pixmap::new(main.width() + pad as u32 * 2, main.height() + pad as u32 * 2)?;
        let blit = |dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32, opacity: f32| {
            let paint = PixmapPaint {
                opacity,
                ..Default::default()
            };
            dst.draw_pixmap(x, y, src.as_ref(), &paint, Transform::identity(), None);
        };

        if shadow > 0 {
            if let Some(dark) = self.render(&text, px, s.label_shadow) {
                blit(&mut out, &dark, pad + shadow, pad + shadow, shadow_alpha);
            }
        }
        if ring > 0 {
            if let Some(edge) = self.render(&text, px, s.label_outline) {
                // Build the outline at full strength first, then fade it once,
                // so overlapping copies don't add up to a darker edge.
                let mut outline = Pixmap::new(out.width(), out.height())?;
                for dy in -ring..=ring {
                    for dx in -ring..=ring {
                        if (dx, dy) != (0, 0) && dx * dx + dy * dy <= ring * ring + 1 {
                            blit(&mut outline, &edge, pad + dx, pad + dy, 1.0);
                        }
                    }
                }
                blit(&mut out, &outline, 0, 0, outline_alpha);
            }
        }
        blit(&mut out, &main, pad, pad, 1.0);
        Some(out)
    }
}
