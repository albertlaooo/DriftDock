//! Checking GitHub for a newer release of DriftDock, and installing it.
//!
//! The check asks the GitHub API for the latest published release and
//! compares its tag (like `v0.2.0`) with this build's version. When the
//! release carries an installer (`DriftDock-<version>-setup.exe`) and this
//! copy was itself installed with one, the update can be downloaded and run:
//! the installer closes the dock, replaces the files and starts it again.
//! Portable copies only get a link to the release page.
//!
//! Everything goes through Windows' own WinHTTP, so it follows the system
//! proxy settings and adds nothing to the download size.

use std::ffi::c_void;
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_TOPMOST, MB_YESNO, MessageBoxW,
    SW_SHOWNORMAL,
};
use windows::core::{HSTRING, PCWSTR};

/// The GitHub repository releases are published to, as `owner/name`.
pub const REPO: &str = "albertlaooo/DriftDock";

/// This build's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Release files whose name ends like this are installers.
const INSTALLER_SUFFIX: &str = "-setup.exe";

/// Installers are a few megabytes; refuse anything absurd.
const MAX_INSTALLER: u64 = 200 << 20;

/// The releases page, for when a check can't say anything more specific.
pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

/// What a check found.
#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    /// This build is the latest release (or newer).
    UpToDate,
    /// No release has been published yet.
    NoReleases,
    /// A newer release: its version (without the leading "v"), its page, and
    /// its installer if it has one.
    Available { version: String, url: String, installer: Option<Installer> },
}

/// A release's installer file.
#[derive(Debug, Clone, PartialEq)]
pub struct Installer {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lower-case hex SHA-256, when GitHub reports one.
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// Like "sha256:ab12...".
    #[serde(default)]
    digest: Option<String>,
}

/// Asks GitHub for the newest release. Blocks for up to about 15 seconds, so
/// call it off the UI thread.
///
/// Drafts are skipped. Pre-releases (tags like `v0.2.0-beta`) are offered only
/// to builds that are pre-releases themselves, so testers move along with
/// each test build while everyone else only sees stable releases.
pub fn check() -> Result<Status, String> {
    // Not /releases/latest: GitHub leaves pre-releases out of that one.
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let mut body = Vec::new();
    let code = fetch(&url, "application/vnd.github+json", &mut body, 4 << 20)?;
    match code {
        200 => {}
        404 => return Ok(Status::NoReleases),
        403 | 429 => return Err("GitHub is limiting requests right now; try again later".into()),
        _ => return Err(format!("GitHub answered with HTTP {code}")),
    }
    let releases: Vec<Release> =
        serde_json::from_slice(&body).map_err(|e| format!("couldn't read GitHub's answer: {e}"))?;
    Ok(pick(releases, CURRENT))
}

/// The newest release in `releases` that `current` should move to.
fn pick(releases: Vec<Release>, current: &str) -> Status {
    let want_pre = is_pre(current);
    let mut candidates = releases
        .into_iter()
        .filter(|r| !r.draft && (want_pre || !r.prerelease))
        .peekable();
    if candidates.peek().is_none() {
        return Status::NoReleases;
    }
    let version = |r: &Release| r.tag_name.trim_start_matches(['v', 'V']).to_string();
    let newest = candidates
        .reduce(|best, r| if is_newer(&version(&r), &version(&best)) { r } else { best })
        .expect("checked above");
    let latest = version(&newest);
    if !is_newer(&latest, current) {
        return Status::UpToDate;
    }
    let installer = newest
        .assets
        .into_iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(INSTALLER_SUFFIX))
        .map(|a| Installer {
            sha256: a
                .digest
                .as_deref()
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase),
            name: a.name,
            url: a.browser_download_url,
            size: a.size,
        });
    Status::Available { version: latest, url: newest.html_url, installer }
}

/// Whether a version is a pre-release, like `0.1.0-alpha`.
fn is_pre(v: &str) -> bool {
    v.split('+').next().unwrap_or("").contains('-')
}

/// Whether version `a` is newer than `b`. Compares dotted numbers
/// (`0.10.0` > `0.9.3`). A release is newer than its own pre-release
/// (`0.1.0` > `0.1.0-alpha`); otherwise anything after a `-` or `+` is ignored.
pub fn is_newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    }
    let a_is_release = !is_pre(a) && is_pre(b);
    let (a, b) = (parts(a), parts(b));
    let len = a.len().max(b.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    for i in 0..len {
        match at(&a, i).cmp(&at(&b, i)) {
            std::cmp::Ordering::Equal => continue,
            o => return o.is_gt(),
        }
    }
    a_is_release
}

// ---- installing ---------------------------------------------------------------

/// Whether this copy was installed by the installer (its uninstaller sits
/// next to the program), so an update can replace it in place.
pub fn is_installed() -> bool {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else {
        return false;
    };
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("unins") && name.ends_with(".exe")
        })
    })
}

/// The installer to run for `status`, if this copy can update itself.
pub fn installer_for(status: &Status) -> Option<&Installer> {
    match status {
        Status::Available { installer: Some(i), .. } if is_installed() => Some(i),
        _ => None,
    }
}

/// Downloads the installer into a temporary folder and checks it arrived
/// whole. Blocks, so call it off the UI thread.
pub fn download(installer: &Installer) -> Result<PathBuf, String> {
    if installer.size > MAX_INSTALLER {
        return Err("the installer is unexpectedly large".into());
    }
    // Keep only plain characters of GitHub's file name.
    let name: String = installer
        .name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if !name.to_ascii_lowercase().ends_with(INSTALLER_SUFFIX) {
        return Err("the release's installer has an unexpected name".into());
    }
    let dir = std::env::temp_dir().join("DriftDock-update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("couldn't make {}: {e}", dir.display()))?;
    let path = dir.join(name);

    let mut file =
        std::fs::File::create(&path).map_err(|e| format!("couldn't write {}: {e}", path.display()))?;
    let result = (|| {
        let code = fetch(&installer.url, "application/octet-stream", &mut file, MAX_INSTALLER)?;
        if code != 200 {
            return Err(format!("the download failed with HTTP {code}"));
        }
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        if bytes.len() as u64 != installer.size {
            return Err("the download was incomplete".into());
        }
        if let Some(expected) = &installer.sha256 {
            if sha256_hex(&bytes)? != *expected {
                return Err("the download doesn't match the release (checksum differs)".into());
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(path),
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            Err(e)
        }
    }
}

/// Starts a downloaded installer. It shows only a progress window, closes
/// the dock and the settings window, and starts the dock again when done.
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new(path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()
        .map(drop)
        .map_err(|e| format!("couldn't start the installer: {e}"))
}

/// Downloads and starts the installer.
pub fn install(installer: &Installer) -> Result<(), String> {
    run_installer(&download(installer)?)
}

fn sha256_hex(bytes: &[u8]) -> Result<String, String> {
    let mut hash = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut hash) };
    if status.is_err() {
        return Err(format!("couldn't check the download (error {:#x})", status.0));
    }
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

// ---- remembering which version the dock already announced -------------------

/// A small file beside the settings that holds the last version the dock
/// told the user about, so the automatic check mentions each one only once.
fn notified_path() -> PathBuf {
    crate::config::path().with_file_name("update-notified.txt")
}

/// The last version the automatic check announced.
pub fn last_notified() -> Option<String> {
    std::fs::read_to_string(notified_path()).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn set_notified(version: &str) {
    let _ = std::fs::write(notified_path(), version);
}

// ---- the dock's automatic check ---------------------------------------------

/// Wait this long after the dock starts, so the check doesn't compete with
/// signing in to Windows.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);
/// Then check again this often while the dock runs.
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Runs forever on its own thread: checks for a newer release shortly after
/// start and then once a day, whenever "Check for updates automatically" is
/// on. Each new version is announced once, in a message box that offers to
/// install it (or open its release page). Failed checks stay quiet.
pub fn run_automatic_checks() {
    std::thread::sleep(FIRST_CHECK_DELAY);
    loop {
        // Read the setting each time, so turning it off in the settings
        // window takes effect without restarting the dock.
        if crate::config::load().settings.check_updates {
            if let Ok(status @ Status::Available { .. }) = check() {
                if let Status::Available { version, .. } = &status {
                    if last_notified().as_deref() != Some(version.as_str()) {
                        set_notified(version);
                        announce(&status);
                    }
                }
            }
        }
        std::thread::sleep(CHECK_INTERVAL);
    }
}

fn message(text: &str, flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE) -> bool {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("DriftDock update"), flags | MB_TOPMOST)
            == IDYES
    }
}

fn open_page(url: &str) {
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn announce(status: &Status) {
    let Status::Available { version, url, .. } = status else { return };
    let footer = "(You can turn off these checks in Dock Settings > General.)";
    if let Some(installer) = installer_for(status) {
        let ask = format!(
            "DriftDock {version} is available. You have {CURRENT}.\n\n\
             Install it now? The dock will close for a moment and start again.\n\n{footer}"
        );
        if message(&ask, MB_YESNO | MB_ICONINFORMATION) {
            if let Err(e) = install(installer) {
                let ask = format!("Couldn't install the update: {e}.\n\nOpen the download page instead?");
                if message(&ask, MB_YESNO | MB_ICONWARNING) {
                    open_page(url);
                }
            }
        }
    } else {
        let ask = format!(
            "DriftDock {version} is available. You have {CURRENT}.\n\n\
             Open the download page?\n\n{footer}"
        );
        if message(&ask, MB_YESNO | MB_ICONINFORMATION) {
            open_page(url);
        }
    }
}

// ---- HTTPS GET over WinHTTP -------------------------------------------------

/// A WinHTTP handle, closed when dropped.
struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void, what: &str) -> Result<Self, String> {
        if h.is_null() {
            Err(format!("{what} failed: {}", windows::core::Error::from_win32().message()))
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// Fetches an `https://` URL into `out`, following redirects; returns the
/// HTTP status. Gives up once more than `max` bytes arrive.
fn fetch(url: &str, accept: &str, out: &mut dyn Write, max: u64) -> Result<u32, String> {
    let rest = url.strip_prefix("https://").ok_or("only https:// addresses are allowed")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let net = |e: windows::core::Error| format!("couldn't reach {host}: {}", e.message());
    unsafe {
        let agent = HSTRING::from(format!("DriftDock/{CURRENT}"));
        let session = Handle::new(
            WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0),
            "WinHttpOpen",
        )?;
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 15_000).map_err(net)?;
        let connect = Handle::new(
            WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0),
            "WinHttpConnect",
        )?;
        let request = Handle::new(
            WinHttpOpenRequest(
                connect.0,
                &HSTRING::from("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            "WinHttpOpenRequest",
        )?;
        let headers: Vec<u16> = format!("Accept: {accept}\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
            .encode_utf16()
            .collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(net)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(net)?;

        let mut code = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut u32 as *mut c_void),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(net)?;

        let mut total = 0u64;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut read)
                .map_err(net)?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > max {
                return Err(format!("the answer from {host} was unexpectedly large"));
            }
            out.write_all(&buf[..read as usize]).map_err(|e| format!("couldn't save the download: {e}"))?;
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::{Release, Status, is_newer, pick};

    fn releases(json: &str) -> Vec<Release> {
        serde_json::from_str(json).unwrap()
    }

    const LIST: &str = r#"[
        {"tag_name": "v0.3.0", "html_url": "u3", "draft": true, "prerelease": false, "assets": []},
        {"tag_name": "v0.2.1-beta", "html_url": "u21b", "draft": false, "prerelease": true, "assets": [
            {"name": "DriftDock-0.2.1-beta-setup.exe", "browser_download_url": "d21b", "size": 5, "digest": "sha256:AB12"}
        ]},
        {"tag_name": "v0.2.0", "html_url": "u2", "draft": false, "prerelease": false, "assets": [
            {"name": "DriftDock-0.2.0-setup.exe", "browser_download_url": "d2", "size": 4}
        ]},
        {"tag_name": "v0.1.0-alpha", "html_url": "u1a", "draft": false, "prerelease": true, "assets": []}
    ]"#;

    fn version_of(s: Status) -> Option<String> {
        match s {
            Status::Available { version, .. } => Some(version),
            _ => None,
        }
    }

    #[test]
    fn picks_releases() {
        // A test build follows pre-releases too, and drafts are never offered.
        let s = pick(releases(LIST), "0.1.0-alpha");
        let Status::Available { version, url, installer } = s else { panic!("{s:?}") };
        assert_eq!((version.as_str(), url.as_str()), ("0.2.1-beta", "u21b"));
        let i = installer.unwrap();
        assert_eq!((i.url.as_str(), i.size, i.sha256.as_deref()), ("d21b", 5, Some("ab12")));
        // A stable build only moves to stable releases.
        assert_eq!(version_of(pick(releases(LIST), "0.1.0")).as_deref(), Some("0.2.0"));
        assert_eq!(pick(releases(LIST), "0.2.0"), Status::UpToDate);
        assert_eq!(pick(releases(LIST), "0.2.1-beta"), Status::UpToDate);
        // Nothing published (or only test builds) for a stable build.
        assert_eq!(pick(Vec::new(), "0.1.0-alpha"), Status::NoReleases);
        let only_pre = r#"[{"tag_name": "v0.1.0-alpha", "html_url": "u", "prerelease": true}]"#;
        assert_eq!(pick(releases(only_pre), "0.1.0"), Status::NoReleases);
        assert_eq!(pick(releases(only_pre), "0.1.0-alpha"), Status::UpToDate);
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0", "0.99.99"));
        assert!(is_newer("0.1.1", "0.1"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.2.0-beta", "0.2.0"));
        assert!(is_newer("0.1.0", "0.1.0-alpha"));
        assert!(!is_newer("0.1.0-beta", "0.1.0-alpha"));
        assert!(is_newer("0.1.1-alpha", "0.1.0"));
    }

    #[test]
    fn hashes() {
        assert_eq!(
            super::sha256_hex(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

#[cfg(test)]
mod live {
    /// Talks to GitHub: `cargo test --lib live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn checks_github() {
        println!("{:?}", super::check());
        let mut body = Vec::new();
        let code = super::fetch(
            "https://api.github.com/repos/rust-lang/rust/releases/latest",
            "application/vnd.github+json",
            &mut body,
            1 << 20,
        );
        println!("{code:?} {} bytes", body.len());
        // A release download redirects from github.com to GitHub's file host.
        let mut file = Vec::new();
        let code = super::fetch(
            "https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-x86_64-pc-windows-msvc.zip.sha256",
            "application/octet-stream",
            &mut file,
            1 << 20,
        );
        println!("download {code:?}: {}", String::from_utf8_lossy(&file).trim());
    }
}
