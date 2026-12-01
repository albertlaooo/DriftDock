//! Loads icons and reads shortcut targets on worker threads, so the dock
//! shows up at once and never waits on the Windows shell. Each finished
//! piece is posted back with `WM_LOADED`.
//!
//! The dock's own icons go through one thread. Folder popup icons have a few
//! threads of their own, so a popup fills in quickly and never waits behind
//! the dock's work.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use tiny_skia::Pixmap;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::dock::IconJob;
use crate::icons::{self, FileIconKey, Icon};

/// Posted to the dock window whenever something has finished loading.
pub const WM_LOADED: u32 = WM_APP + 5;

/// Threads loading folder popup icons side by side.
const FILE_WORKERS: usize = 3;

pub enum Done {
    Icon { key: String, icon: Option<Icon> },
    Target { path: String, modified: Option<SystemTime>, target: Option<String> },
    File { key: FileIconKey, icon: Option<Pixmap> },
}

enum Job {
    Icon(IconJob),
    Target(String),
}

/// A popup icon, from the batch of the popup that asked for it.
struct FileJob {
    batch: u64,
    key: FileIconKey,
}

pub struct Loader {
    jobs: Sender<Job>,
    files: Sender<FileJob>,
    /// The current popup's batch; jobs from older batches are dropped.
    batch: Arc<AtomicU64>,
    done: Receiver<Done>,
}

/// Lets the window know something is ready.
fn notify(raw: isize) {
    unsafe {
        let _ = PostMessageW(HWND(raw as *mut core::ffi::c_void), WM_LOADED, WPARAM(0), LPARAM(0));
    }
}

impl Loader {
    pub fn new(hwnd: HWND) -> Option<Loader> {
        let (jobs, todo) = channel::<Job>();
        let (finished, done) = channel::<Done>();
        let raw = hwnd.0 as isize;
        let dock_finished = finished.clone();
        std::thread::Builder::new()
            .name("driftdock-loader".into())
            .spawn(move || {
                // The shell's icon and shortcut readers need COM on this thread.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                // Stored icons unused for a month are leftovers.
                icons::prune_disk(std::time::Duration::from_secs(30 * 24 * 60 * 60));
                for job in todo {
                    let done = match job {
                        Job::Icon(j) => {
                            let icon = icons::for_item(&j.item, j.small, j.large, j.square);
                            if let Some(icon) = &icon {
                                icons::to_disk(&j.item, j.small, j.large, j.bin_full, j.square, icon);
                            }
                            Done::Icon { key: j.key, icon }
                        }
                        Job::Target(path) => {
                            let modified = std::fs::metadata(driftdock::config::expand_env(&path))
                                .and_then(|m| m.modified())
                                .ok();
                            let target = crate::running::resolve_target(&path);
                            Done::Target { path, modified, target }
                        }
                    };
                    if dock_finished.send(done).is_err() {
                        break;
                    }
                    notify(raw);
                }
            })
            .ok()?;

        let (files, file_todo) = channel::<FileJob>();
        let file_todo = Arc::new(Mutex::new(file_todo));
        let batch = Arc::new(AtomicU64::new(0));
        for n in 0..FILE_WORKERS {
            let todo = Arc::clone(&file_todo);
            let batch = Arc::clone(&batch);
            let finished = finished.clone();
            // Without these the popup still works: its icons just stay blank.
            let _ = std::thread::Builder::new()
                .name(format!("driftdock-files-{n}"))
                .spawn(move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                    }
                    loop {
                        let Ok(job) = todo.lock().map_err(drop).and_then(|rx| rx.recv().map_err(drop)) else {
                            break;
                        };
                        // The popup that wanted it has closed.
                        if job.batch != batch.load(Ordering::Relaxed) {
                            continue;
                        }
                        let icon = icons::file_icon(&job.key.path, job.key.px);
                        if finished.send(Done::File { key: job.key, icon }).is_err() {
                            break;
                        }
                        notify(raw);
                    }
                });
        }
        Some(Loader { jobs, files, batch, done })
    }

    /// Queues work: icons first, since they're what you see.
    pub fn send(&self, icons: Vec<IconJob>, targets: Vec<String>) {
        for job in icons {
            let _ = self.jobs.send(Job::Icon(job));
        }
        for path in targets {
            let _ = self.jobs.send(Job::Target(path));
        }
    }

    /// Loads a newly opened popup's icons, in the order given, dropping
    /// whatever an earlier popup still had waiting.
    pub fn send_files(&self, keys: Vec<FileIconKey>) {
        let batch = self.batch.fetch_add(1, Ordering::Relaxed) + 1;
        for key in keys {
            let _ = self.files.send(FileJob { batch, key });
        }
    }

    /// The popup closed: skip the icons it was still waiting for.
    pub fn cancel_files(&self) {
        self.batch.fetch_add(1, Ordering::Relaxed);
    }

    /// Everything finished since the last call.
    pub fn results(&self) -> Vec<Done> {
        self.done.try_iter().collect()
    }
}
