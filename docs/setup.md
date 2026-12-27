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
| The installer, from a finished release build | `cargo xtask package` |
| Is the release build fit to ship (every file, no DLL Windows lacks, sizes) | `cargo xtask check-build` |
| Strings: every key in both languages, every key used | `cargo xtask i18n-check` |
| Screen code rules (strings from `locales/`, colours from the tokens) | `cargo xtask ui-lint` |
| App and tray icons, drawn from `assets/brand/eagle.svg` | `cargo xtask icon` |
| Resource use of the running app | `cargo xtask measure` (see [performance.md](performance.md)) |
| Listed words in files, commits and tags | `cargo xtask no-trace --words <file>` |
| Third-party notices | `cargo xtask notices` (needs `cargo-about`) |
| Git hooks | `cargo xtask setup` (needs `lefthook`) |

## Running a local build

A build under `target\` never registers its start with Windows and never
installs the frame service. That means:

- Frame rates show only if an installed VANTA has registered the frame
  service (`vanta-fps`), or you run `target\debug\vanta-fps.exe` elevated
  yourself.
- Only one VANTA runs at a time. Close the installed one before starting
  the build.

Settings and state live in `%APPDATA%\com.vanta.app` for both, so a local
build sees the installed copy's settings. With `VANTA_DATA_DIR` set to
another folder it keeps to that one, and runs beside the installed copy.

## Seeing the controls

A development build shows the UI toolkit's Gallery, every control and token,
instead of the app:

```powershell
target\debug\vanta.exe --gallery              # --lang ar for Arabic, --light for light
```

## The Windows 11 shell engine

`vanta_shell.dll` is loaded into Explorer while Aesthetics → Advanced →
"Experimental Explorer styling" is on. A fault in it takes the taskbar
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
cargo xtask package
```

writes `target\installer\VANTA-Setup.exe`. The installer is
`vanta-setup.exe` (`apps/vanta-setup`) with the release files pressed onto its
end; run without them, the same program is the uninstaller. The files are
listed once, in `crates/vanta-core/src/files.rs`.

Try it in a virtual machine, not on the PC you work on: it installs for
everyone, adds a service and a sign-in task. `cargo xtask verify-clean
snapshot <file>` before, and `cargo xtask verify-clean compare <file>` after
`uninstall.exe /uninstall /S`, tell what of VANTA is left.

For tests: `/S` shows no window, `/D=<folder>` (last) chooses the folder,
`/user` installs for you alone without administrator rights, `/nomicrophone`,
`/nocapture`, `/nodesktop` and `/nostart` leave a part out, `/driver` and
`/taskbar` add one. With `/uninstall`: `/keepwindows` leaves Windows as VANTA
set it, `/erase` takes your settings away too.
