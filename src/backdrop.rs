//! A click-through window that sits right behind the dock's shelf and blurs
//! whatever is under it, like frosted glass. It draws through Windows'
//! compositor: a "host backdrop" blur (the one Windows' own acrylic uses),
//! clipped to a smooth rounded rectangle that follows the shelf as it grows
//! and moves. The shelf's tint and rim are drawn on top by the dock window,
//! so the two read as one piece of glass.

use windows::Foundation::Numerics::Vector2;
use windows::System::DispatcherQueueController;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{Compositor, CompositionRoundedRectangleGeometry, SpriteVisual};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, HWND_BOTTOM, LWA_ALPHA, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    WM_NCHITTEST, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{Interface, PCWSTR, w};

pub const CLASS: PCWSTR = w!("DriftDockBackdrop");

/// Clicks go straight through to the dock. (HTTRANSPARENT alone only passes
/// them to this thread's windows; WS_EX_LAYERED | WS_EX_TRANSPARENT is what
/// lets them reach the desktop and other programs underneath.)
pub extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// Where the blur goes: its window (screen pixels, the dock window's own
/// rectangle) and the rounded shape inside it (x, y, width, height in window
/// pixels, and the corner radius).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub window: RECT,
    pub shape: [f32; 4],
    pub radius: f32,
}

pub struct Backdrop {
    hwnd: HWND,
    instance: HINSTANCE,
    /// The window it sits behind.
    dock: HWND,
    /// Where it is now, or None while hidden.
    placed: Option<Placement>,
    /// The rounded shape the blur is clipped to.
    shape: CompositionRoundedRectangleGeometry,
    // Kept alive for as long as the blur shows.
    _visual: SpriteVisual,
    _target: DesktopWindowTarget,
    /// Made once: a thread can only have one dispatcher queue, so rebuilds
    /// reuse these and only replace the window and what's drawn in it.
    compositor: Compositor,
    _queue: DispatcherQueueController,
}

impl Backdrop {
    pub fn new(instance: HINSTANCE, dock: HWND) -> Option<Backdrop> {
        // The compositor needs a dispatcher queue on this (the window's) thread.
        let queue = unsafe {
            CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })
        }
        .ok()?;
        let compositor = Compositor::new().ok()?;
        let (hwnd, target, visual, shape) = Self::make(instance, &compositor)?;
        Some(Backdrop {
            hwnd,
            instance,
            dock,
            placed: None,
            shape,
            _visual: visual,
            _target: target,
            compositor,
            _queue: queue,
        })
    }

    /// A new blur window, filled with the blurred backdrop and clipped to a
    /// rounded rectangle.
    #[allow(clippy::type_complexity)]
    fn make(
        instance: HINSTANCE,
        compositor: &Compositor,
    ) -> Option<(HWND, DesktopWindowTarget, SpriteVisual, CompositionRoundedRectangleGeometry)> {
        // The window covers the dock's whole window, far past the shelf, so it
        // must be invisible to the mouse everywhere: layered and transparent
        // together. Without WS_EX_LAYERED it swallowed clicks and drags meant
        // for the desktop around the dock.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                instance,
                None,
            )
            .ok()?
        };
        // A layered window shows nothing until it's given an opacity.
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        // Peek would otherwise fade the glass out from under the dock.
        crate::show_desktop::exclude_from_peek(hwnd);
        match Self::compose(hwnd, compositor) {
            Some((target, visual, shape)) => Some((hwnd, target, visual, shape)),
            None => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                None
            }
        }
    }

    /// Sets up the window's compositor content: one visual filled with the
    /// blurred backdrop, clipped to a rounded rectangle.
    fn compose(
        hwnd: HWND,
        compositor: &Compositor,
    ) -> Option<(DesktopWindowTarget, SpriteVisual, CompositionRoundedRectangleGeometry)> {
        // Windows 11 only lets a window's backdrop brush see what's behind it
        // when the window asks for that; otherwise it shows black.
        let on: windows::Win32::Foundation::BOOL = true.into();
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                &on as *const _ as *const core::ffi::c_void,
                size_of::<windows::Win32::Foundation::BOOL>() as u32,
            );
        }
        let interop: ICompositorDesktopInterop = compositor.cast().ok()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false) }.ok()?;
        let visual = compositor.CreateSpriteVisual().ok()?;
        visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 }).ok()?;
        let brush = compositor.CreateHostBackdropBrush().ok()?;
        visual.SetBrush(&brush).ok()?;
        let shape = compositor.CreateRoundedRectangleGeometry().ok()?;
        let clip = compositor.CreateGeometricClipWithGeometry(&shape).ok()?;
        visual.SetClip(&clip).ok()?;
        target.SetRoot(&visual).ok()?;
        Some((target, visual, shape))
    }

    /// Swaps in a fresh blur window. A blur made while Windows was still
    /// starting up (signing in) can come out black and stays that way, so
    /// this is done again once Windows is ready. The new window takes the old
    /// one's place before the old one goes, so nothing flickers. False if a
    /// new one couldn't be made; the old one then stays.
    pub fn rebuild(&mut self) -> bool {
        let Some((hwnd, target, visual, shape)) = Self::make(self.instance, &self.compositor) else {
            return false;
        };
        let old = std::mem::replace(&mut self.hwnd, hwnd);
        self._target = target;
        self._visual = visual;
        self.shape = shape;
        let area = self.placed.take();
        self.place(area);
        unsafe {
            let _ = DestroyWindow(old);
        }
        true
    }

    /// Puts the blur right behind the dock, or hides it with None.
    ///
    /// The blur's window covers the dock's whole window and stays put; only
    /// the rounded clip inside it follows the shelf. Moving or resizing the
    /// window every frame of a zoom let the blur land a frame apart from the
    /// shelf (two windows, two trips through the compositor), so the glass
    /// wobbled; a clip change is a cheap compositor property instead.
    pub fn place(&mut self, at: Option<Placement>) {
        let Some(p) = at.filter(|p| {
            p.window.right > p.window.left && p.window.bottom > p.window.top && p.shape[2] > 0.0 && p.shape[3] > 0.0
        }) else {
            if self.placed.take().is_some() {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            return;
        };
        let old = self.placed;
        if old == Some(p) {
            return;
        }
        if old.map(|o| o.shape) != Some(p.shape) {
            let [x, y, w, h] = p.shape;
            let _ = self.shape.SetOffset(Vector2 { X: x, Y: y });
            let _ = self.shape.SetSize(Vector2 { X: w, Y: h });
        }
        if old.map(|o| o.radius) != Some(p.radius) {
            let _ = self.shape.SetCornerRadius(Vector2 { X: p.radius, Y: p.radius });
        }
        if old.map(|o| o.window) != Some(p.window) {
            let r = p.window;
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    self.dock,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                );
            }
        }
        self.placed = Some(p);
    }

    /// The blur's window while it shows.
    pub fn shown(&self) -> Option<HWND> {
        self.placed.map(|_| self.hwnd)
    }

    /// Down to the very bottom of the stacking order, ahead of the dock
    /// going there, so the dock never passes below it. (Below the dock,
    /// the blur would pick up the dock's own glass and show it twice.)
    pub fn sink(&self) {
        if self.placed.is_some() {
            unsafe {
                let _ = SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }
    }
}

/// Puts the blur window `blur` right behind the dock, after the dock moved
/// in the stacking order.
pub fn restack(blur: HWND, dock: HWND) {
    unsafe {
        let _ = SetWindowPos(blur, dock, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
