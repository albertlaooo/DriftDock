//! Runs the real dock against the real desktop: Show Desktop, a right-click,
//! and Explorer restarting. It presses keys and closes Explorer, so it only
//! runs where that's harmless: on the build server.

use std::io::Write;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const DOCK: PCWSTR = w!("DriftDockWindow");

/// Shown in the build log even when the test passes.
fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "[show desktop] {text}");
}

fn find(class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowW(class, None) }.ok().filter(|h| !h.is_invalid())
}

fn desktop() -> Option<HWND> {
    [w!("Progman"), w!("WorkerW")].into_iter().find_map(|class| {
        let mut at = HWND::default();
        loop {
            at = unsafe { FindWindowExW(None, at, class, None) }.ok().filter(|h| !h.is_invalid())?;
            if unsafe { FindWindowExW(at, None, w!("SHELLDLL_DefView"), None) }.is_ok_and(|h| !h.is_invalid()) {
                return Some(at);
            }
        }
    })
}

/// Lets this test's own window answer Windows while waiting.
fn wait(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for<T>(seconds: u64, what: impl Fn() -> Option<T>) -> Option<T> {
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        if let Some(found) = what() {
            return Some(found);
        }
        wait(50);
    }
    None
}

fn order() -> Vec<HWND> {
    let first = unsafe { GetTopWindow(None) }.ok();
    std::iter::successors(first, |&h| unsafe { GetWindow(h, GW_HWNDNEXT) }.ok().filter(|h| !h.is_invalid()))
        .take(10_000)
        .collect()
}

fn above(a: HWND, b: HWND) -> bool {
    let order = order();
    let place = |h| order.iter().position(|&o| o == h);
    matches!((place(a), place(b)), (Some(a), Some(b)) if a < b)
}

/// The visible windows, from the top down.
fn describe() -> String {
    let name = |h: HWND| {
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(h, &mut class) } as usize;
        let small = if unsafe { IsIconic(h) }.as_bool() { "(min)" } else { "" };
        let top = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        format!("{}{}{small}", String::from_utf16_lossy(&class[..len]), if top { "*" } else { "" })
    };
    order().into_iter().filter(|&h| unsafe { IsWindowVisible(h) }.as_bool()).map(name).collect::<Vec<_>>().join(" > ")
}

fn press(keys: &[VIRTUAL_KEY]) {
    let key = |k: VIRTUAL_KEY, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: flags, ..Default::default() } },
    };
    let down = keys.iter().map(|&k| key(k, KEYBD_EVENT_FLAGS(0)));
    let up = keys.iter().rev().map(|&k| key(k, KEYEVENTF_KEYUP));
    let all: Vec<INPUT> = down.chain(up).collect();
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

fn right_click(at: POINT) {
    let button = |flags| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } },
    };
    unsafe {
        let _ = SetCursorPos(at.x, at.y);
    }
    wait(400);
    unsafe { SendInput(&[button(MOUSEEVENTF_RIGHTDOWN), button(MOUSEEVENTF_RIGHTUP)], size_of::<INPUT>() as i32) };
}

struct Dock(Child);

impl Drop for Dock {
    fn drop(&mut self) {
        let _ = Command::new("taskkill").args(["/f", "/im", "driftdock.exe"]).output();
        let _ = self.0.wait();
    }
}

/// Win+D on and off, with the app window open. Returns what went wrong.
fn show_desktop(when: &str, dock: HWND, app: HWND) -> Vec<String> {
    let mut wrong = Vec::new();
    let Some(desktop) = desktop() else { return vec![format!("{when}: no desktop")] };
    // Attached like the dock, but nothing ever moves it: only Windows can
    // keep it above the desktop. (The dock could be raising itself, which
    // Windows allows here but not everywhere.)
    let still = unsafe {
        let style = WS_POPUP | WS_VISIBLE;
        let still =
            CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), w!(""), style, 0, 0, 20, 20, None, None, None, None).unwrap();
        SetWindowLongPtrW(still, GWLP_HWNDPARENT, desktop.0 as isize);
        still
    };
    unsafe {
        let _ = ShowWindow(app, SW_RESTORE);
        let _ = SetWindowPos(app, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
    wait(1000);
    say(&format!("{when}, before: {}", describe()));
    if !above(app, dock) {
        wrong.push(format!("{when}: the dock covers the app"));
    }
    press(&[VK_LWIN, VK_D]);
    wait(1500);
    say(&format!("{when}, on:     {}", describe()));
    if above(app, desktop) && !unsafe { IsIconic(app) }.as_bool() {
        wrong.push(format!("{when}: Show Desktop didn't start"));
    }
    if !above(dock, desktop) {
        wrong.push(format!("{when}: the desktop covers the dock"));
    }
    let kept = above(still, desktop);
    say(&format!("{when}: Windows kept an attached window above the desktop by itself: {kept}"));
    if !kept {
        wrong.push(format!("{when}: being attached isn't enough to stay above the desktop"));
    }
    press(&[VK_LWIN, VK_D]);
    wait(2500);
    say(&format!("{when}, off:    {}", describe()));
    if !above(app, dock) {
        wrong.push(format!("{when}: the dock stayed in front afterwards"));
    }
    if !above(dock, desktop) {
        wrong.push(format!("{when}: the desktop covers the dock afterwards"));
    }
    unsafe {
        let _ = DestroyWindow(still);
    }
    wrong
}

#[test]
fn the_dock_stays_in_view() {
    if std::env::var_os("GITHUB_ACTIONS").is_none() {
        return;
    }
    if wait_for(10, desktop).is_none() {
        say("SKIPPED: there's no desktop here");
        return;
    }
    let exe = std::path::Path::new(env!("CARGO_BIN_EXE_driftdock"));
    // Portable mode: its own settings, next to the program.
    let settings = "[settings]\nlayering = \"bottom\"\nposition = \"bottom\"\ncheck_updates = false\nstyle_version = 2\n";
    std::fs::write(exe.with_file_name("DriftDock.toml"), settings).unwrap();
    let app = unsafe {
        let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("Static"), w!("Test app"), style, 200, 100, 500, 300, None, None, None, None)
    }
    .unwrap();
    // What the dock is up against: Windows ignoring a background program.
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let moved = SetWindowPos(app, HWND_TOPMOST, 0, 0, 0, 0, flags).is_ok();
        let on_top = GetWindowLongW(app, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        say(&format!("background program raising itself: reported {moved}, happened {on_top}"));
        let _ = SetWindowPos(app, HWND_NOTOPMOST, 0, 0, 0, 0, flags);
    }
    let _running = Dock(Command::new(exe).spawn().unwrap());
    let dock = wait_for(20, || find(DOCK)).expect("the dock's window");
    wait(3000);

    // Never clicked, as after signing in.
    let mut wrong = show_desktop("fresh", dock, app);

    // A right-click makes a program active; the desktop mustn't come along.
    let mut r = RECT::default();
    unsafe { GetWindowRect(dock, &mut r) }.unwrap();
    let at = POINT { x: (r.left + r.right) / 2, y: r.bottom - (r.bottom - r.top) / 4 };
    // The build server's own terminal opens anywhere, also over the dock.
    for _ in 0..5 {
        let hit = unsafe { GetAncestor(WindowFromPoint(at), GA_ROOT) };
        if hit == dock {
            break;
        }
        let mut class = [0u16; 64];
        let len = unsafe { GetClassNameW(hit, &mut class) } as usize;
        say(&format!("{} covers the dock where it's clicked; minimizing it", String::from_utf16_lossy(&class[..len])));
        unsafe {
            let _ = ShowWindow(hit, SW_MINIMIZE);
        }
        wait(700);
    }
    right_click(at);
    wait(800);
    let menu = find(w!("#32768")).is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool());
    say(&format!("right-click, menu {menu}: {}", describe()));
    if !menu {
        wrong.push("right-click: no menu".into());
    }
    if !desktop().is_some_and(|d| above(app, d)) || !above(app, dock) {
        wrong.push("right-click: the desktop or dock came in front of the app".into());
    }
    press(&[VK_ESCAPE]);
    wait(500);
    wrong.extend(show_desktop("clicked", dock, app));

    // Explorer closes and comes back.
    let _ = Command::new("taskkill").args(["/f", "/im", "explorer.exe"]).output();
    wait(2000);
    say(&format!("no Explorer: {}", describe()));
    if wait_for(10, || find(DOCK)).is_none() {
        wrong.push("Explorer closed: the dock went with it".into());
    }
    if desktop().is_none() {
        let _ = Command::new("explorer.exe").spawn();
    }
    if wait_for(30, desktop).is_some() {
        wait(5000);
        match find(DOCK) {
            Some(dock) => wrong.extend(show_desktop("Explorer restarted", dock, app)),
            None => wrong.push("Explorer restarted: no dock".into()),
        }
    } else {
        say("Explorer didn't come back, so that part wasn't checked");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
