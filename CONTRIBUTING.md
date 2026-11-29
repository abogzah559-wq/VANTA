# Contributing to 3zT Rig

3zT Rig is Windows-only: the app and the sensor service use Windows APIs,
WMI and the PawnIO driver. You need a Windows 10 (2004 or later) or
Windows 11 x64 machine to build and test it.

## What you need

| You change… | You need |
| --- | --- |
| The app (`src-egui/`, `tzt-core/`) | Rust (the version in `rust-toolchain.toml` installs itself) and the Visual Studio C++ Build Tools |
| The sensor service (`sensor-sidecar/`) | Also the .NET 10 SDK, and the dev service (`tools\dev-sidecar.ps1`, run elevated) |
| Docs | Nothing to build |

```powershell
git clone https://github.com/abogzah559-wq/3zT-Rig
cd 3zT-Rig
cargo build
target\debug\3zt-rig.exe
```

Small fixes can go straight to a pull request. For anything bigger, open an
issue first so we can agree on the approach.

## Before you open a pull request

```powershell
cargo xtask verify
```

runs formatting, clippy (no warnings allowed), the Rust and .NET tests and
the dependency audit — the same checks CI runs. Also try the change in the
running app, not only in tests.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/):
`type(scope): subject`, for example `fix(overlay): keep the bar on the
primary monitor`. Types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`,
`build`, `ci`, `chore`. The changelog is built from them.

## Code

The rules are in [STANDARDS.md](STANDARDS.md). The short version:

- No `unsafe` outside FFI files, and every `unsafe` block gets a
  `// SAFETY:` comment.
- Errors are returned, not unwrapped.
- Pure logic lives in plain functions with unit tests.
- Every dialog is built from `ui_kit.rs` — see
  [docs/ui-design-system.md](docs/ui-design-system.md).
- Anything that writes to hardware follows
  [docs/hardware-safety.md](docs/hardware-safety.md).

## Layout

| Path | What it is |
| --- | --- |
| `src-egui/` | The app: overlay, dashboard, tray, settings and updater (Rust, egui) |
| `tzt-core/` | Shared logic: settings, profiles, hardware, wallpaper, media |
| `sensor-sidecar/` | The Windows service that reads sensors and controls fans, power and lighting (.NET 10) |
| `xtask/` | Build, test and release tasks (`cargo xtask …`) |
| `build/` | The NSIS installer |
| `docs/` | Architecture and protocol notes |
