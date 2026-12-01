//! Paces animation frames to the display. A small thread waits for each
//! screen refresh (the compositor's next frame) and posts `WM_FRAME` to the
//! dock window, so animations run at the monitor's own rate (60, 144 Hz...)
//! instead of a coarse Windows timer's. It sleeps while nothing moves.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Posted to the dock window once per display frame while animating.
pub const WM_FRAME: u32 = WM_APP + 4;

struct Shared {
    /// Frames are wanted.
    active: AtomicBool,
    /// A WM_FRAME is waiting to be handled; don't queue another.
    pending: AtomicBool,
}

pub struct Pacer {
    shared: Arc<Shared>,
    thread: std::thread::Thread,
}

impl Pacer {
    pub fn new(hwnd: HWND) -> Option<Pacer> {
        let shared = Arc::new(Shared {
            active: AtomicBool::new(false),
            pending: AtomicBool::new(false),
        });
        let theirs = shared.clone();
        let raw = hwnd.0 as isize;
        let handle = std::thread::Builder::new()
            .name("driftdock-frames".into())
            .spawn(move || run(&theirs, raw))
            .ok()?;
        Some(Pacer {
            shared,
            thread: handle.thread().clone(),
        })
    }

    /// Asks for frames. Returns true if it was idle (so the caller can
    /// restart its clock).
    pub fn start(&self) -> bool {
        let was_idle = !self.shared.active.swap(true, Ordering::SeqCst);
        if was_idle {
            self.thread.unpark();
        }
        was_idle
    }

    pub fn stop(&self) {
        self.shared.active.store(false, Ordering::SeqCst);
    }

    /// Call when a WM_FRAME is handled, so the next one can be posted.
    pub fn frame_handled(&self) {
        self.shared.pending.store(false, Ordering::SeqCst);
    }
}

fn run(shared: &Shared, raw: isize) {
    let hwnd = HWND(raw as *mut core::ffi::c_void);
    let mut last = Instant::now();
    let mut period = refresh_period();
    loop {
        if !shared.active.load(Ordering::SeqCst) {
            while !shared.active.load(Ordering::SeqCst) {
                std::thread::park();
            }
            // The monitor may have changed while idle.
            period = refresh_period();
            last = Instant::now();
        }
        // Wait for the compositor's next frame. It returns at once when
        // there's nothing to compose, so never go faster than the display.
        unsafe {
            let _ = DwmFlush();
        }
        let since = last.elapsed();
        if since < period.mul_f32(0.75) {
            std::thread::sleep(period - since);
        }
        last = Instant::now();
        if !shared.pending.swap(true, Ordering::SeqCst) {
            unsafe {
                if PostMessageW(hwnd, WM_FRAME, WPARAM(0), LPARAM(0)).is_err() {
                    shared.pending.store(false, Ordering::SeqCst);
                }
            }
        }
    }
}

/// How long one screen refresh takes, from the compositor (60 Hz if unknown).
fn refresh_period() -> Duration {
    let mut info = DWM_TIMING_INFO {
        cbSize: size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    let hz = unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut info) }
        .ok()
        .and_then(|_| {
            let r = info.rateRefresh;
            (r.uiDenominator != 0).then(|| r.uiNumerator as f64 / r.uiDenominator as f64)
        })
        .filter(|hz| (30.0..=500.0).contains(hz))
        .unwrap_or(60.0);
    Duration::from_secs_f64(1.0 / hz)
}
