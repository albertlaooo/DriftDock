//! Pulls icons out of files using the Windows shell, the same way Explorer does.

use std::ffi::c_void;

use tiny_skia::Pixmap;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY,
    SIIGBF_THUMBNAILONLY,
};
use windows::core::HSTRING;

use driftdock::config::{DockItem, ItemKind, expand_env};

/// An icon rendered at the dock's resting size and at its fully zoomed size,
/// so both states stay sharp.
pub struct Icon {
    pub small: Pixmap,
    pub large: Pixmap,
}

impl Icon {
    pub fn pick(&self, size: f32) -> &Pixmap {
        if size <= self.small.width() as f32 * 1.15 {
            &self.small
        } else {
            &self.large
        }
    }
}

/// The Recycle Bin in the shell namespace.
pub const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

/// An item's icon at both sizes. With `square`, every icon is made into the
/// same rounded square (see `squarify`).
pub fn for_item(item: &DockItem, small_px: u32, large_px: u32, square: bool) -> Option<Icon> {
    // A shortcut whose icon file has gone would show a blank page. A dead
    // copy left behind by an app update is refreshed from the Start menu;
    // otherwise the program's own icon is used.
    let source = match item.kind {
        ItemKind::App => {
            crate::running::repair_shortcut(&item.path);
            crate::running::icon_fallback(&item.path).unwrap_or_else(|| expand_env(&item.path))
        }
        _ => expand_env(&item.path),
    };
    if item.kind == ItemKind::Folder && item.icon.is_none() && driftdock::folders::is_owned(&item.path) {
        if let Some(icon) = folder_grid(item, small_px, large_px, square) {
            return Some(icon);
        }
    }
    let load_at = |px: u32| match &item.icon {
        // A custom image: use its picture, or fall back to its file icon (.ico, .exe).
        Some(icon) => {
            let p = expand_env(icon);
            load(&p, px, SIIGBF_THUMBNAILONLY).or_else(|| load(&p, px, SIIGBF_ICONONLY))
        }
        None => match item.kind {
            ItemKind::Separator => None,
            ItemKind::Settings => crate::builtin::gear(px),
            ItemKind::Quit => crate::builtin::power(px),
            // The shell gives the empty or full bin to match its current state.
            ItemKind::RecycleBin => load(RECYCLE_BIN, px, SIIGBF_ICONONLY),
            ItemKind::App | ItemKind::Folder => load(&source, px, SIIGBF_ICONONLY),
        },
    };
    let (small, mut large) = (load_at(small_px)?, load_at(large_px)?);
    // An icon with no picture bigger than the resting size comes back from
    // the shell at its small size, centred in a faint square frame. Zoomed,
    // that looked like a shrunken icon in a box. Enlarge the small picture
    // instead.
    if !grew(&small, &large) {
        if let Some(up) = enlarge(&small, large.width()) {
            large = up;
        }
    }
    if !square {
        return Some(Icon { small, large });
    }
    // Both sizes get the same treatment, decided once. The shell's pictures
    // of one icon at two sizes can differ a little (padding, a shadow), and
    // deciding each on its own made the zoomed icon flip to a smaller
    // picture on a bordered tile.
    let filled = is_filled_square(&large).or(is_filled_square(&small));
    let shape = |pm: Pixmap| match filled {
        Some(filled) => squarify(&pm, filled).unwrap_or(pm),
        None => pm,
    };
    Some(Icon {
        small: shape(small),
        large: shape(large),
    })
}

/// Size custom icons from programs (.exe, .dll, .lnk) are saved at: the
/// largest the shell usually has, so the zoomed icon stays sharp.
const KEPT_ICON_PX: u32 = 256;

/// Gives every custom icon the dock's own copy in `config::icons_dir`, so it
/// survives its original being deleted. Pictures are copied; anything else is
/// drawn the way the dock shows it and saved as a PNG. With `prune`, copies no
/// item uses are deleted. True if items changed.
pub fn adopt_icons(config: &mut driftdock::config::Config, prune: bool) -> bool {
    use driftdock::config::{is_image, is_kept_icon, keep_icon, store_icon};
    let mut changed = false;
    for item in &mut config.items {
        let Some(icon) = item.icon.clone() else { continue };
        let src = std::path::PathBuf::from(expand_env(&icon));
        if is_kept_icon(&icon) || !src.is_file() {
            continue;
        }
        let kept = if is_image(&src) {
            keep_icon(&icon)
        } else {
            let p = src.to_string_lossy();
            load(&p, KEPT_ICON_PX, SIIGBF_THUMBNAILONLY)
                .or_else(|| load(&p, KEPT_ICON_PX, SIIGBF_ICONONLY))
                .and_then(|pm| pm.encode_png().ok())
                .and_then(|png| {
                    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    store_icon(&stem, "png", &png)
                })
                .unwrap_or(icon.clone())
        };
        if kept != icon {
            item.icon = Some(kept);
            changed = true;
        }
    }
    if prune {
        driftdock::config::prune_icons(config);
    }
    changed
}

/// Cache key: everything that decides what an item's icon looks like.
/// `bin_full` makes Recycle Bin icons reload when the bin fills or empties.
/// A dock folder's icon shows what's in it, so its key also holds when the
/// folder last changed (adding or removing something updates that) and the
/// order it's arranged in.
pub fn cache_key(item: &DockItem, small_px: u32, large_px: u32, bin_full: bool, square: bool) -> String {
    let state = item.kind == ItemKind::RecycleBin && bin_full;
    let contents = if item.kind == ItemKind::Folder && item.icon.is_none() && driftdock::folders::is_owned(&item.path) {
        format!("|{}|{:?}", modified(&item.path), item.order.iter().take(4).collect::<Vec<_>>())
    } else {
        String::new()
    };
    format!("{:?}|{}|{:?}|{small_px}|{large_px}|{state}|{square}{contents}", item.kind, item.path, item.icon)
}

/// Turns any icon into the same rounded square, like the Mac's dock. An icon
/// that's already a filled square is trimmed to its edges, scaled to the
/// tile and given the tile's corners. Any other shape (a circle, a folder, a
/// glass) sits centred on a light rounded tile. Every tile is the same size,
/// so the row looks even. Whether `pm` counts as a filled square comes from
/// `is_filled_square`.
pub fn squarify(pm: &Pixmap, filled: bool) -> Option<Pixmap> {
    use tiny_skia::{FillRule, FilterQuality, Mask, PixmapPaint, Rect, Transform};
    let n = pm.width().min(pm.height());
    if n < 8 {
        return None;
    }
    // A filled square is trimmed to its solid body, leaving out any soft
    // shadow; anything else keeps everything visible.
    let (x0, y0, bw, bh) = bounds(pm, if filled { 128 } else { 24 })?;

    let size = n as f32;
    let inset = (size * 0.04).round();
    let tile = Rect::from_xywh(inset, inset, size - inset * 2.0, size - inset * 2.0)?;
    let radius = tile.width() * 0.225;
    let path = rounded(tile, radius)?;
    let mut out = Pixmap::new(n, n)?;
    let content = pm.clone_rect(tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, bw as u32, bh as u32)?)?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..Default::default()
    };
    if filled {
        // Stretch the square to the tile and round its corners the same way.
        let mut mask = Mask::new(n, n)?;
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        let t = Transform::from_row(
            tile.width() / bw as f32,
            0.0,
            0.0,
            tile.height() / bh as f32,
            tile.x(),
            tile.y(),
        );
        out.draw_pixmap(0, 0, content.as_ref(), &paint, t, Some(&mask));
    } else {
        out = light_tile(n)?.0;
        // The picture, centred, filling most of the tile.
        let room = tile.width() * 0.72;
        let scale = room / bw.max(bh) as f32;
        let (dw, dh) = (bw as f32 * scale, bh as f32 * scale);
        let t = Transform::from_row(scale, 0.0, 0.0, scale, (size - dw) / 2.0, (size - dh) / 2.0);
        out.draw_pixmap(0, 0, content.as_ref(), &paint, t, None);
    }
    Some(out)
}

/// An `n`-pixel picture of the light rounded tile icons sit on: gently
/// shaded top to bottom, with a hairline edge. Also returns the tile's
/// rectangle inside the picture.
fn light_tile(n: u32) -> Option<(Pixmap, tiny_skia::Rect)> {
    use tiny_skia::{Color, FillRule, GradientStop, LinearGradient, Paint, Point, Rect, SpreadMode, Stroke, Transform};
    let size = n as f32;
    let inset = (size * 0.04).round();
    let tile = Rect::from_xywh(inset, inset, size - inset * 2.0, size - inset * 2.0)?;
    let path = rounded(tile, tile.width() * 0.225)?;
    let mut out = Pixmap::new(n, n)?;
    let shader = LinearGradient::new(
        Point::from_xy(0.0, tile.top()),
        Point::from_xy(0.0, tile.bottom()),
        vec![
            GradientStop::new(0.0, Color::from_rgba8(252, 252, 254, 255)),
            GradientStop::new(1.0, Color::from_rgba8(226, 228, 234, 255)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )?;
    let fill = Paint {
        shader,
        anti_alias: true,
        ..Default::default()
    };
    out.fill_path(&path, &fill, FillRule::Winding, Transform::identity(), None);
    let mut edge = Paint {
        anti_alias: true,
        ..Default::default()
    };
    edge.set_color_rgba8(0, 0, 0, 34);
    out.stroke_path(&path, &edge, &Stroke { width: (size / 64.0).max(1.0), ..Default::default() }, Transform::identity(), None);
    Some((out, tile))
}

/// A dock folder's icon: the first four things in it, small, two by two on
/// a light tile, so you can see what's inside without opening it. None for
/// an empty folder (it gets the usual folder icon).
fn folder_grid(item: &DockItem, small_px: u32, large_px: u32, square: bool) -> Option<Icon> {
    let entries = driftdock::folders::list(&item.path, &item.order, 4);
    // Each little icon is loaded once, big enough for the zoomed size.
    let mini_px = ((large_px as f32 * 0.4).ceil() as u32).max(24);
    let minis: Vec<Pixmap> = entries
        .iter()
        .filter_map(|e| {
            let source = crate::running::icon_fallback(&e.path).unwrap_or_else(|| e.path.clone());
            let pm = load(&source, mini_px, SIIGBF_ICONONLY)?;
            Some(if square { is_filled_square(&pm).and_then(|f| squarify(&pm, f)).unwrap_or(pm) } else { pm })
        })
        .collect();
    if minis.is_empty() {
        return None;
    }
    let compose = |n: u32| -> Option<Pixmap> {
        let (mut out, tile) = light_tile(n)?;
        // Two by two, with a margin round the edge and a gap between.
        let pad = tile.width() * 0.14;
        let gap = tile.width() * 0.07;
        let cell = (tile.width() - pad * 2.0 - gap) / 2.0;
        let paint = tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bicubic,
            ..Default::default()
        };
        for (k, pm) in minis.iter().enumerate() {
            let (col, row) = ((k % 2) as f32, (k / 2) as f32);
            let x = tile.x() + pad + col * (cell + gap);
            let y = tile.y() + pad + row * (cell + gap);
            let scale = cell / pm.width().max(pm.height()) as f32;
            let t = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, x, y);
            out.draw_pixmap(0, 0, pm.as_ref(), &paint, t, None);
        }
        Some(out)
    };
    Some(Icon {
        small: compose(small_px)?,
        large: compose(large_px)?,
    })
}

/// The smallest box (x, y, width, height) holding every pixel more opaque
/// than `min_alpha`.
fn bounds(pm: &Pixmap, min_alpha: u8) -> Option<(usize, usize, usize, usize)> {
    let (w, data) = (pm.width() as usize, pm.data());
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for y in 0..pm.height() as usize {
        for x in 0..w {
            if data[(y * w + x) * 4 + 3] > min_alpha {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    (x0 <= x1 && y0 <= y1).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// Whether an icon is already a filled square (or rounded square): nearly
/// every pixel of its solid, squarish body is opaque. Soft shadows around it
/// don't count against it. `None` for a picture too small or empty to judge.
pub fn is_filled_square(pm: &Pixmap) -> Option<bool> {
    if pm.width().min(pm.height()) < 8 {
        return None;
    }
    let (x0, y0, bw, bh) = bounds(pm, 128)?;
    let (w, data) = (pm.width() as usize, pm.data());
    let solid = (y0..y0 + bh)
        .flat_map(|y| (x0..x0 + bw).map(move |x| (x, y)))
        .filter(|&(x, y)| data[(y * w + x) * 4 + 3] > 200)
        .count();
    let coverage = solid as f32 / (bw * bh) as f32;
    let squareish = bw.min(bh) as f32 / bw.max(bh) as f32 >= 0.9;
    // A body much smaller than the picture is a small mark, not a tile.
    let big = bw.max(bh) as f32 >= pm.width().min(pm.height()) as f32 * 0.5;
    Some(squareish && big && coverage >= 0.88)
}

/// Whether `large` really is `small` drawn bigger: its solid area grew with
/// the size, at least half as much as scaling would make it.
fn grew(small: &Pixmap, large: &Pixmap) -> bool {
    let solid = |pm: &Pixmap| pm.data().chunks_exact(4).filter(|p| p[3] > 200).count() as f32;
    let (s, l) = (solid(small), solid(large));
    let scale = large.width() as f32 / small.width().max(1) as f32;
    s == 0.0 || scale <= 1.15 || l >= s * scale * scale * 0.5
}

/// `pm` scaled smoothly to `px` pixels square.
fn enlarge(pm: &Pixmap, px: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(px, px)?;
    let (sx, sy) = (px as f32 / pm.width() as f32, px as f32 / pm.height() as f32);
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bicubic,
        ..Default::default()
    };
    out.draw_pixmap(0, 0, pm.as_ref(), &paint, tiny_skia::Transform::from_scale(sx, sy), None);
    Some(out)
}

/// A rounded rectangle path.
fn rounded(r: tiny_skia::Rect, radius: f32) -> Option<tiny_skia::Path> {
    let k = 0.5523 * radius;
    let (l, t, rt, b) = (r.left(), r.top(), r.right(), r.bottom());
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(l + radius, t);
    pb.line_to(rt - radius, t);
    pb.cubic_to(rt - radius + k, t, rt, t + radius - k, rt, t + radius);
    pb.line_to(rt, b - radius);
    pb.cubic_to(rt, b - radius + k, rt - radius + k, b, rt - radius, b);
    pb.line_to(l + radius, b);
    pb.cubic_to(l + radius - k, b, l, b - radius + k, l, b - radius);
    pb.line_to(l, t + radius);
    pb.cubic_to(l, t + radius - k, l + radius - k, t, l + radius, t);
    pb.close();
    pb.finish()
}

// ---- icons kept on disk ------------------------------------------------------
//
// Loading an icon through the shell takes tens of milliseconds, so finished
// icons (squared or not) are kept in an "IconCache" folder next to the
// config. A file is named after everything that decides the picture,
// including when the item's file and custom icon last changed.

fn cache_dir() -> std::path::PathBuf {
    let config = driftdock::config::path();
    config.parent().map(|p| p.join("IconCache")).unwrap_or_else(|| "IconCache".into())
}

fn modified(path: &str) -> u128 {
    std::fs::metadata(expand_env(path))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

fn disk_file(item: &DockItem, small_px: u32, large_px: u32, bin_full: bool, square: bool) -> std::path::PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cache_key(item, small_px, large_px, bin_full, square).hash(&mut h);
    modified(&item.path).hash(&mut h);
    item.icon.as_deref().map(modified).hash(&mut h);
    cache_dir().join(format!("{:016x}.icon", h.finish()))
}

/// An icon from the disk cache, if it's there and still current.
pub fn from_disk(item: &DockItem, small_px: u32, large_px: u32, bin_full: bool, square: bool) -> Option<Icon> {
    let bytes = std::fs::read(disk_file(item, small_px, large_px, bin_full, square)).ok()?;
    let rest = bytes.strip_prefix(b"SDI1")?;
    let (small, rest) = read_pixmap(rest)?;
    let (large, _) = read_pixmap(rest)?;
    Some(Icon { small, large })
}

/// Keeps an icon on disk for next time. Failures are ignored: it's a cache.
pub fn to_disk(item: &DockItem, small_px: u32, large_px: u32, bin_full: bool, square: bool, icon: &Icon) {
    let path = disk_file(item, small_px, large_px, bin_full, square);
    let mut bytes = b"SDI1".to_vec();
    for pm in [&icon.small, &icon.large] {
        bytes.extend(pm.width().to_le_bytes());
        bytes.extend(pm.height().to_le_bytes());
        bytes.extend(pm.data());
    }
    let _ = std::fs::create_dir_all(cache_dir());
    // Write beside it, then swap in, so a reader never sees half a file.
    let temp = path.with_extension("part");
    if std::fs::write(&temp, bytes).is_ok() {
        let _ = std::fs::rename(&temp, &path);
    }
}

/// Deletes stored icons nothing has used for `max_age`. The dock re-saves
/// every icon it shows each time it starts, so only ones left behind (an
/// app's old icon, an old icon size, a removed item) get that old.
pub fn prune_disk(max_age: std::time::Duration) {
    let Ok(entries) = std::fs::read_dir(cache_dir()) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let ours = path.extension().is_some_and(|e| e == "icon" || e == "part");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if ours && old {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn read_pixmap(bytes: &[u8]) -> Option<(Pixmap, &[u8])> {
    let word = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (w, h) = (word(0)?, word(4)?);
    let len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    let data = bytes.get(8..8 + len)?;
    let pm = Pixmap::from_vec(data.to_vec(), tiny_skia::IntSize::from_wh(w, h)?)?;
    Some((pm, &bytes[8 + len..]))
}

/// What a folder popup entry's icon is loaded and remembered by. The file's
/// last-write time is part of it, so an edited shortcut or updated program
/// gets its new icon.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct FileIconKey {
    pub path: String,
    pub px: u32,
    pub modified: u64,
}

/// A file's own shell icon at `px` pixels.
pub fn file_icon(path: &str, px: u32) -> Option<Pixmap> {
    load(path, px, SIIGBF_ICONONLY)
}

fn load(path: &str, px: u32, flags: SIIGBF) -> Option<Pixmap> {
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let size = SIZE {
            cx: px as i32,
            cy: px as i32,
        };
        let bitmap = factory.GetImage(size, flags).ok()?;
        let pixmap = bitmap_to_pixmap(bitmap);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        pixmap
    }
}

/// Copies a 32-bit GDI bitmap into a tiny-skia pixmap (premultiplied RGBA).
unsafe fn bitmap_to_pixmap(bitmap: HBITMAP) -> Option<Pixmap> {
    let mut bm = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        )
    };
    if got == 0 || bm.bmWidth <= 0 || bm.bmHeight == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());

    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    if lines == 0 {
        return None;
    }

    // Shell bitmaps are usually premultiplied, but not always. If any colour
    // channel exceeds alpha the data must be straight alpha.
    let has_alpha = buf.chunks_exact(4).any(|p| p[3] != 0);
    let straight = has_alpha
        && buf
            .chunks_exact(4)
            .any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]);

    for p in buf.chunks_exact_mut(4) {
        let (b, g, r) = (p[0], p[1], p[2]);
        let a = if has_alpha { p[3] } else { 255 };
        let mul = |c: u8| if straight { ((c as u16 * a as u16 + 127) / 255) as u8 } else { c.min(a) };
        p[0] = mul(r);
        p[1] = mul(g);
        p[2] = mul(b);
        p[3] = a;
    }

    let mut pixmap = Pixmap::new(w as u32, h as u32)?;
    pixmap.data_mut().copy_from_slice(&buf);
    Some(pixmap)
}
