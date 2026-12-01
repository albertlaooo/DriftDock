//! Draws the DriftDock icon and writes `assets/driftdock.ico` (every size
//! Windows asks for) and `assets/driftdock-64.png` (the settings window's
//! icon). Run it after changing the drawing:
//!
//!     cargo run --example make_icon
//!
//! The picture: a white snow drift with a lighter one behind it, resting on
//! the dock's shelf. The drift's curve is the same shape the icons make when
//! the dock zooms. Below 24 px the back drift is dropped and the front one is
//! made taller and wider, so it still reads as one clear shape.

use std::path::Path;

use tiny_skia::{FillRule, Paint, Path as SkPath, PathBuilder, Pixmap, Transform};

const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

const TILE: (u8, u8, u8) = (0x2F, 0x6F, 0xE0);
const BACK: (u8, u8, u8) = (0x9D, 0xC0, 0xF5);
const SNOW: (u8, u8, u8) = (0xFF, 0xFF, 0xFF);

/// A rounded rectangle, drawn with cubic quarter circles.
fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> SkPath {
    let k = 0.552_284_8 * r;
    let (r2, b) = (x + w, y + h);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(r2 - r, y);
    p.cubic_to(r2 - r + k, y, r2, y + r - k, r2, y + r);
    p.line_to(r2, b - r);
    p.cubic_to(r2, b - r + k, r2 - r + k, b, r2 - r, b);
    p.line_to(x + r, b);
    p.cubic_to(x + r - k, b, x, b - r + k, x, b - r);
    p.line_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.close();
    p.finish().unwrap()
}

/// A drift like the wind leaves it: a long, gentle slope up from the left
/// foot `x0` to the crest at (`cx`, `cy`), then a steep drop to `x1`.
fn drift(x0: f32, cx: f32, cy: f32, x1: f32, base: f32) -> SkPath {
    let (rise, fall) = (cx - x0, x1 - cx);
    let mut p = PathBuilder::new();
    p.move_to(x0, base);
    p.cubic_to(x0 + rise * 0.55, base, cx - rise * 0.35, cy, cx, cy);
    p.cubic_to(cx + fall * 0.55, cy, x1 - fall * 0.2, base, x1, base);
    p.close();
    p.finish().unwrap()
}

fn paint((r, g, b): (u8, u8, u8)) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, 255);
    p.anti_alias = true;
    p
}

/// Draws the icon at `size` pixels. Everything is laid out on a 120-unit
/// square and scaled; the shelf is snapped to whole pixels so it stays crisp.
fn draw(size: u32) -> Pixmap {
    let mut pm = Pixmap::new(size, size).unwrap();
    let px = size as f32;
    let s = px / 120.0;
    let t = Transform::from_scale(s, s);
    let small = size < 24;

    // The tile. Small sizes use a slightly tighter corner so it doesn't
    // look like a circle.
    let radius = if small { 22.0 } else { 26.0 };
    pm.fill_path(&rounded_rect(0.0, 0.0, 120.0, 120.0, radius), &paint(TILE), FillRule::Winding, t, None);

    // The shelf, in whole pixels: at least 2 px tall at small sizes.
    let (shelf_top, shelf_h, shelf_x, shelf_w) = if small {
        let top = (px * 0.72).round();
        (top, 2.0_f32.max((px * 0.12).round()), (px * 0.12).round(), px - 2.0 * (px * 0.12).round())
    } else {
        let top = (86.0 * s).round();
        (top, (9.0 * s).round().max(2.0), (14.0 * s).round(), px - 2.0 * (14.0 * s).round())
    };
    let base = (shelf_top + 0.5 * shelf_h) / s;

    if !small {
        pm.fill_path(&drift(14.0, 44.0, 52.0, 70.0, base), &paint(BACK), FillRule::Winding, t, None);
        pm.fill_path(&drift(22.0, 78.0, 30.0, 104.0, base), &paint(SNOW), FillRule::Winding, t, None);
    } else {
        pm.fill_path(&drift(12.0, 76.0, 24.0, 106.0, base), &paint(SNOW), FillRule::Winding, t, None);
    }

    let bar = rounded_rect(shelf_x, shelf_top, shelf_w, shelf_h, shelf_h / 2.0);
    pm.fill_path(&bar, &paint(SNOW), FillRule::Winding, Transform::identity(), None);
    pm
}

/// An .ico holding one PNG per size (supported since Windows Vista).
fn write_ico(path: &Path, images: &[(u32, Vec<u8>)]) {
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, png) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend([dim, dim, 0, 0]);
        out.extend(1u16.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend((png.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in images {
        out.extend(png);
    }
    std::fs::write(path, out).unwrap();
}

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    std::fs::create_dir_all(&dir).unwrap();
    let images: Vec<(u32, Vec<u8>)> =
        SIZES.iter().map(|&size| (size, draw(size).encode_png().unwrap())).collect();
    write_ico(&dir.join("driftdock.ico"), &images);
    for (size, png) in &images {
        if *size == 64 {
            std::fs::write(dir.join("driftdock-64.png"), png).unwrap();
        }
    }
    // A preview of every size side by side, for checking the drawing.
    if let Some(preview) = std::env::args().nth(1) {
        let mut sheet = Pixmap::new(SIZES.iter().map(|s| s + 16).sum::<u32>() + 16, 256 + 32).unwrap();
        sheet.fill(tiny_skia::Color::from_rgba8(0xF3, 0xF3, 0xF3, 255));
        let mut x = 16;
        for &size in &SIZES {
            let icon = draw(size);
            sheet.draw_pixmap(x, 16, icon.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
            x += size as i32 + 16;
        }
        sheet.save_png(preview).unwrap();
    }
    println!("wrote {}", dir.display());
}
