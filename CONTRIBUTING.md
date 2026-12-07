# Contributing to VANTA

VANTA is Windows-only. You need a 64-bit Windows 10 (2004 or later) or
Windows 11 machine to build and test it.

## What you need

- Rust. The version in `rust-toolchain.toml` installs itself the first time
  you run `cargo` here.
- The Visual Studio C++ Build Tools ("Desktop development with C++").

```powershell
git clone https://github.com/abogzah559-wq/3zT-Rig
cd 3zT-Rig
cargo build
target\debug\vanta.exe
```

A build under `target\` never asks for administrator rights and never
registers anything with Windows, so it is safe to run next to an installed
copy (close the installed one first: only one VANTA runs at a time).

Small fixes can go straight to a pull request. For anything bigger, open an
issue first so we can agree on the approach.

## Before you open a pull request

```powershell
cargo xtask verify
```

runs formatting, clippy (no warnings allowed), the tests and the dependency
audit, the same checks CI runs. Also try the change in the running app, not
only in tests.

## What a change has to respect

VANTA is meant to be light and to leave no mess. Three rules decide whether
a change goes in:

1. **Nothing works unless it is shown or turned on.** No polling where
   Windows sends an event, no thread that wakes up with nothing to do.
   Subscribe to the hub (`hub.rs`) instead of adding a timer.
2. **Every change to Windows has an undo**, wired into
   `system_reset.rs`, and records how Windows was through
   `settings::write_whole`.
3. **Nothing is loaded into a game or any other app.** The shell engine
   goes into Windows' own shell processes only.

The longer list, with the test that guards each rule, is in
[docs/architecture.md](docs/architecture.md).

## Commits

[Conventional Commits](https://www.conventionalcommits.org/):
`type(scope): subject`, for example `fix(overlay): keep the bar on the
primary monitor`. Types: `feat`, `fix`, `perf`, `refactor`, `docs`, `test`,
`build`, `ci`, `chore`.

## Code

The rules are in [STANDARDS.md](STANDARDS.md). The short version:

- No `unsafe` outside FFI code, and every `unsafe` block gets a
  `// SAFETY:` comment.
- Errors are returned, not unwrapped.
- Pure logic lives in plain functions with unit tests. A bug fix comes with
  the test that would have caught it.
- Every page is built from `ui_kit.rs` and `theme.rs`; see
  [docs/ui-design-system.md](docs/ui-design-system.md).
- User-facing text is plain English in the code and has its Arabic line in
  `src-egui/i18n/ar.txt`.
- Code taken from another project keeps its licence: MIT, Apache or BSD
  code is named in `THIRD_PARTY.md`; GPL, AGPL and LGPL code is not copied.

## Layout

| Path | What it is |
| --- | --- |
| `src-egui/` | The app, and the video player, dock and installer built from it |
| `tzt-core/` | Shared logic: settings, tweaks, readings, backgrounds |
| `shell-engine/` | The Windows 11 shell engine (`vanta_shell.dll`) |
| `capture/` | The recorder (`vanta-capture.exe`) |
| `fps-service/` | The frame service (`vanta-fps.exe`) |
| `xtask/` | Build, test and release tasks (`cargo xtask …`) |
| `docs/` | Architecture, setup, release and troubleshooting notes |
