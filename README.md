<div align="center">

<img src="assets/driftdock-64.png" alt="DriftDock icon" width="64" height="64">

# DriftDock

**A lightweight, zooming app dock for Windows.**

Fast, small and written in Rust.

[![Latest release](https://img.shields.io/github/v/release/albertlaooo/DriftDock?include_prereleases)](https://github.com/albertlaooo/DriftDock/releases)
[![Downloads](https://img.shields.io/github/downloads/albertlaooo/DriftDock/total)](https://github.com/albertlaooo/DriftDock/releases)
![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078d4)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-dea584)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[Download](https://github.com/albertlaooo/DriftDock/releases) ·
[Report a bug](https://github.com/albertlaooo/DriftDock/issues)

</div>

---

## Features

- **Smooth zoom:** icons grow under the mouse with Bubble, Plateau or Flat zoom, a single-icon zoom, a lift, or no effect at all.
- **Themes:** Default, Crystal, Smoked Glass, Frosted Glass, Glass Dark, Glass Light, Midnight Blue, Flat Black, Neon, Invisible, or your own colours.
- **Folders as stacks:** a folder on the dock opens its contents as a grid, a list or a fan.
- **Drag and drop:** drop files on the dock to add them, drag icons to reorder them, and drag one off to remove it.
- **Running apps:** indicators show what's open, and clicking an open app can switch to it instead of starting a new copy.
- **Any edge, any monitor:** put the dock on any side of any screen, always on top or behind windows, with auto-hide.
- **Live settings:** every change shows on the dock as you make it.
- **Light on resources:** only the part of the screen the dock covers is redrawn, and the dock never steals focus.
- **Automatic updates:** the dock checks GitHub for new releases and can install them for you.

## Screenshot

<p align="center">
  <img src="docs/settings.png" alt="DriftDock settings window" width="700">
</p>

## Installation

1. Download `DriftDock-<version>-setup.exe` from the [releases page](https://github.com/albertlaooo/DriftDock/releases).
2. Run it. It installs for your user only, so no administrator prompt appears.

DriftDock is installed into `%LOCALAPPDATA%\Programs\DriftDock`, gets Start menu entries, and can start when you sign in.
To uninstall, use **Windows Settings › Apps**. Your settings are kept.

> **Requirements:** Windows 10 or Windows 11 (64-bit).

### "Windows protected your PC"

DriftDock isn't [code-signed](#code-signing-policy) yet, so Windows doesn't know who published it and may warn you when you download or run the installer.
Only download it from the [releases page](https://github.com/albertlaooo/DriftDock/releases). To check your copy, compare its SHA-256 with the one shown there:

```powershell
Get-FileHash .\DriftDock-<version>-setup.exe
```

If they match and you want to go on, choose **More info › Run anyway**.

On Windows 11, **Smart App Control** can also block unsigned programs, with no "Run anyway". It checks each program separately, so the dock can work while **Dock Settings** is blocked. There's no safe way around that until DriftDock is signed.

## Usage

| Action | What it does |
|---|---|
| **Click** an icon | Launches it, or opens a folder's contents |
| **Drag** an icon | Moves it along the dock. Drag it off the dock to remove it |
| **Drop files** on the dock | Adds them where you drop them |
| **Right-click** the dock | Item options, Add Item, Dock Settings, Screen Position, AutoHide, Lock Items, Quit |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>R</kbd> | Hides or shows the dock |

Turn on **Lock Items** to stop icons from being moved by accident. Hold <kbd>Ctrl</kbd> while dragging to move one anyway.

## Settings

Right-click the dock and choose **Dock Settings...**. Use the search box to find any setting quickly.

| Page | What you can change |
|---|---|
| **Items** | Add apps, files and folders. Edit name, target, arguments, icon and folder view |
| **Appearance** | Theme, shelf opacity and height, icon size, spacing and quality, labels |
| **Animation** | Zoom on hover, zoomed size, zoom reach, speed, glow, launch effect |
| **Placement** | Monitor, screen edge, layering, centering, distance from edge, auto-hide |
| **General** | Run at startup, portable mode, running indicators, lock items, updates |
| **About** | Version and where your settings live |

Settings are saved in `%APPDATA%\DriftDock\config.toml`.
In **portable mode** they're saved in `DriftDock.toml` next to the program instead, so you can carry DriftDock on a USB drive.

## Building from source

You need [Rust](https://rustup.rs/) (stable) on Windows.

```powershell
git clone https://github.com/albertlaooo/DriftDock.git
cd DriftDock
cargo build --release
.\target\release\driftdock.exe
```

This builds `driftdock.exe` (the dock) and `driftdock-settings.exe` (the settings window). Keep them in the same folder.

## Code signing policy

DriftDock is applying to the SignPath Foundation for code signing. Releases published so far are **not signed**. Once it's accepted, the following applies to signed releases:

Free code signing provided by [SignPath.io](https://signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- **Committers and reviewers:** [Albert Lao](https://github.com/albertlaooo)
- **Approvers:** [Albert Lao](https://github.com/albertlaooo)

Signed files are built from this repository by the [Build workflow](.github/workflows/build.yml) on GitHub's own machines, and each release is approved by hand before it's signed.

### Privacy policy

DriftDock has no accounts, ads, analytics or telemetry. It will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it, with one exception you can turn off:

- **Update checks:** shortly after it starts and then once a day, the dock asks GitHub for the list of DriftDock releases. GitHub sees your IP address and your DriftDock version, as covered by [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement). An update is only downloaded if you choose to install it. Untick **Check for updates automatically** in the installer, or turn it off later in **Dock Settings › General**.

## Contributing

Bug reports, ideas and pull requests are welcome. Please [open an issue](https://github.com/albertlaooo/DriftDock/issues) first for larger changes.

## Acknowledgements

- [tiny-skia](https://github.com/RazrFalcon/tiny-skia), [fontdue](https://github.com/mooman219/fontdue), [egui](https://github.com/emilk/egui) and [windows-rs](https://github.com/microsoft/windows-rs)

## License

DriftDock is released under the [MIT License](LICENSE).
