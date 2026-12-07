# Setup

## Requirements

- 64-bit Windows 10 (2004 or later) or Windows 11
- Rust: <https://rustup.rs>. The toolchain version is pinned in
  `rust-toolchain.toml`, so `rustup` installs the right one the first time
  you run `cargo` here.
- Visual Studio 2022 Build Tools with "Desktop development with C++"

## Commands

| Purpose | Command |
| --- | --- |
| Debug build of the app | `cargo build` |
| Run it | `target\debug\vanta.exe` |
| Release build of the app and its helpers | `cargo xtask build` |
| Tests | `cargo xtask test` |
| Lint (warnings are errors) | `cargo xtask clippy` |
| Format | `cargo xtask fmt` |
| Everything CI checks | `cargo xtask verify` |
| The installer, from a finished release build | `cargo xtask installer` |
| Third-party notices | `cargo xtask notices` (needs `cargo-about`) |
| Git hooks | `cargo xtask setup` (needs `lefthook`) |

## Running a local build

A build under `target\` never asks for administrator rights, never
registers the scheduled task and never installs the frame service. That
means:

- Tweaks that change the whole PC's settings ask for administrator rights
  each time.
- Frame rates show only if an installed VANTA has registered the frame
  service (`vanta-fps`), or you run `target\debug\vanta-fps.exe` elevated
  yourself.
- Only one VANTA runs at a time. Close the installed one before starting
  the build.

Settings and state live in `%APPDATA%\com.vanta.app` for both, so a local
build sees the installed copy's settings.

## Seeing one page

Debug builds open a page at start with `TZT_RIG_OPEN`:

```powershell
$env:TZT_RIG_OPEN = 'settings:capture'   # or control:<page>, about, status, updates, history
target\debug\vanta.exe
```

## The Windows 11 shell engine

`vanta_shell.dll` is loaded into Explorer. A fault in it takes the taskbar
down, so while working on it:

- Explorer keeps the library loaded until Explorer itself restarts. After
  rebuilding the engine, restart Explorer to load the new one.
- The engine only loads on the Windows builds listed in
  `shell_guard::TESTED_BUILDS`. On another build, use "Try on this
  Windows" in the app.
- If the taskbar does not come back: `taskkill /f /im explorer.exe`, then
  start `explorer.exe` from Task Manager. The safety breaker stops VANTA
  loading the engine again after two failures in a row.

## Building the installer

```powershell
cargo xtask build
cargo xtask installer
```

writes `target\release\VANTA_<version>_x64-installer.exe`. The installer is
`vanta-setup.exe` with the release files zipped onto its end; run without
them, the same program is the uninstaller.
