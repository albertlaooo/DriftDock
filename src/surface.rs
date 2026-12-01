//! Pushes a rendered frame to a per-pixel-alpha layered window.

use std::ffi::c_void;

use tiny_skia::Pixmap;
use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::Result;

pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    pub width: u32,
    pub height: u32,
    /// Where the window's top-left sits inside the pixmap (the shown part).
    pub shown: (i32, i32),
}

impl Surface {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(None, screen);

            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // top-down rows, same as tiny-skia
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            let previous = SelectObject(dc, HGDIOBJ(bitmap.0));
            Ok(Self {
                dc,
                bitmap,
                previous,
                bits: bits as *mut u8,
                width,
                height,
                shown: (0, 0),
            })
        }
    }

    /// Copies the part `area` (x, y, width, height) of the pixmap
    /// (premultiplied RGBA) into the DIB (premultiplied BGRA) and shows just
    /// that part, with the pixmap's top-left at `pos` on screen. Showing only
    /// the part that holds the dock keeps each frame cheap for Windows too.
    pub fn present(
        &mut self,
        hwnd: HWND,
        pixmap: &Pixmap,
        pos: POINT,
        area: (u32, u32, u32, u32),
    ) -> Result<()> {
        debug_assert_eq!((pixmap.width(), pixmap.height()), (self.width, self.height));
        let (ax, ay) = (area.0.min(self.width), area.1.min(self.height));
        let aw = area.2.min(self.width - ax).max(1).min(self.width);
        let ah = area.3.min(self.height - ay).max(1).min(self.height);
        let (ax, ay) = (ax.min(self.width - aw), ay.min(self.height - ah));
        unsafe {
            let len = (self.width * self.height * 4) as usize;
            let dst = std::slice::from_raw_parts_mut(self.bits, len);
            let src_data = pixmap.data();
            let stride = self.width as usize * 4;
            for row in ay as usize..(ay + ah) as usize {
                let start = row * stride + ax as usize * 4;
                let end = start + aw as usize * 4;
                for (d, s) in dst[start..end]
                    .chunks_exact_mut(4)
                    .zip(src_data[start..end].chunks_exact(4))
                {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = s[3];
                }
            }
            let size = SIZE {
                cx: aw as i32,
                cy: ah as i32,
            };
            let src = POINT {
                x: ax as i32,
                y: ay as i32,
            };
            let pos = POINT {
                x: pos.x + ax as i32,
                y: pos.y + ay as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            self.shown = (ax as i32, ay as i32);
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&pos),
                Some(&size),
                self.dc,
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.dc);
        }
    }
}
