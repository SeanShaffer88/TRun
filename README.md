<h1 align="center">TRun</h1>
<p align="center"><strong>Launch your applications from a searchable native catalog.</strong></p>
<p align="center">Offline Windows launcher with per-app settings and a compact manager.</p>

<div align="center">

[English](README.md) · [Español](docs/i18n/README.es.md) · [Français](docs/i18n/README.fr.md) · [Deutsch](docs/i18n/README.de.md) · [Italiano](docs/i18n/README.it.md) · [Português (Brasil)](docs/i18n/README.pt-BR.md) · [Polski](docs/i18n/README.pl.md) · [日本語](docs/i18n/README.ja.md) · [简体中文](docs/i18n/README.zh-Hans.md)

[![Preview](https://img.shields.io/badge/preview-v0.1.1-orange)](https://github.com/SeanShaffer88/TRun/releases/tag/v0.1.1) · [![Build checks](https://github.com/SeanShaffer88/TRun/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/SeanShaffer88/TRun/actions/workflows/ci.yml) · [![Platform](https://img.shields.io/badge/platform-Windows%2011%20x64-blue)](README.md) · [![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

[Standalone EXE](https://github.com/SeanShaffer88/TRun/releases/download/v0.1.1/TRun-v0.1.1-x64.exe) · [Portable ZIP](https://github.com/SeanShaffer88/TRun/releases/download/v0.1.1/TRun-v0.1.1-x64-portable.zip) · [SHA-256](https://github.com/SeanShaffer88/TRun/releases/download/v0.1.1/SHA256SUMS.txt) · [Release notes](https://github.com/SeanShaffer88/TRun/releases/tag/v0.1.1)

</div>

Current **unsigned prerelease: 0.1.1** for Windows 11 x64. No installer required. Improved native accessibility names and focused Manage-button behavior. Physical mixed-monitor hardware, human physical key activation, associated-file launch and broader accessibility remain qualification limits; see [testing](docs/TESTING.md).

The linked localized quick guides are machine-assisted and await native-language review. The English documentation remains the detailed reference; translated documentation does not promise a localized application interface.

**A compact, offline Windows application launcher with a searchable catalog and a native editor.**

TRun is written in Rust directly against Win32. It does not require a browser, WebView, account, background service, or network connection. The Windows executable is built with a static C runtime.

## Quick start

Download the x64 executable from Releases when a preview is available, or build it below. Double-click it for Quick Launch. Click **Manage** or press **F2** to create your catalog.

- **Add app** opens the Windows file picker. Add folders to organize apps. Choose a parent folder in the inspector to move an entry.
- Set a label, target, arguments, working directory, optional icon, environment overrides, window state, and optional hotkey. Click **Apply**, then **Save**. Save also applies pending inspector edits.
- Launch from the manager or the search popup. Enter launches the selected app; Up/Down changes selection; Ctrl+Enter requests Windows administrator consent; Shift+Enter opens the target's parent folder. Escape closes the popup. F2 opens the selected app in the manager.
- Undo and Redo cover catalog changes in the current session, including adding, moving, editing, or removing an entry. Removing entries does not delete their target files.
- An optional item hotkey uses the format Ctrl+Alt+A through Ctrl+Alt+Z or Ctrl+Alt+0 through Ctrl+Alt+9. It is registered only while TRun is open, after saving, and is released when TRun closes. Windows can refuse a key already in use.
- Each environment line is KEY=VALUE. Overrides apply to normal .exe launches, not elevated launches or associated-file targets. TRun refuses unsupported combinations rather than silently dropping the overrides.

## Data and portability

By default the catalog is stored in %LOCALAPPDATA%\TRun\catalog.json. To use portable mode, create an empty file named TRun.portable beside trun.exe; catalog, layout, backups and logs then live in the adjacent Data folder. Use --data-dir PATH to select a separate catalog.

Targets, working folders and icon paths can use %TRUN_ROOT% (the executable's folder) or %TRUN_DRIVE% (its drive prefix). Relative paths resolve against the executable folder. TRun accepts local absolute paths, not UNC, device, drive-relative or alternate-data-stream targets. User-selected associated files use Windows ShellExecute; normal .exe programs use CreateProcess directly with the configured argument string, working directory and environment.

Catalog writes are validated, exclusively locked and atomically replaced with up to three prior snapshots. A stale manager refuses to overwrite changes saved by another process. Invalid JSON is never replaced automatically. Logs record fixed event descriptions, not command arguments or environment values. Logs are local and capped through rotation.

To inspect the format, see [example catalog](examples/catalog.json). It is not loaded or executed automatically.

## Commands

| Command | Action |
|---|---|
| trun.exe --popup | Open Quick Launch (default) |
| trun.exe --manager | Open Catalog Manager |
| trun.exe --manager --select ITEM_ID | Select a saved catalog entry |
| trun.exe --validate | Validate the catalog structure without executing targets |
| trun.exe --dry-run ITEM_ID | Validate target and display its launch plan without executing it |
| trun.exe --data-dir PATH | Use a separate data directory |
| trun.exe --clean | Ignore saved window placement for this start; does not delete data |
| trun.exe --log-level error\|warn\|info\|debug | Set local log filter |
| trun.exe --help | Show command options |

## Build

Windows 11 x64, Rust stable + Visual Studio MSVC build tools and Windows SDK.

    cargo build --locked --target x86_64-pc-windows-msvc --release
    cargo test --locked --target x86_64-pc-windows-msvc
    cargo clippy --locked --all-targets --target x86_64-pc-windows-msvc -- -D warnings

TRun depends on windows-sys 0.59 only (plus its platform support crates). It uses a bounded JSON parser and native Windows controls. The manifest requests asInvoker and PerMonitorV2 DPI awareness.

See [testing](docs/TESTING.md) for exact checks and preview limitations. MIT licensed.
