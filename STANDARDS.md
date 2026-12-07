# Code Standards

## Overview

This document defines the coding, formatting, and architectural standards for this project. All contributors must follow these rules when writing, modifying, or reviewing code. VANTA is a Windows-only native Rust/egui desktop app — there is no web frontend — so these standards cover Rust and the design system (`ui_kit.rs`, `theme.rs`) every window is built from.

## Contents

- [Tools and commands](#tools-and-commands)
- [Rust](#rust)
- [egui](#egui)

---

## Tools and commands

| Purpose | Command |
|---|---|
| Format Rust (modifies files) | `cargo xtask fmt` |
| Check Rust formatting (CI) | `cargo xtask fmt-check` |
| Lint Rust | `cargo xtask clippy` |
| Run all Rust tests | `cargo xtask test` |
| Full verification (tests + clippy + fmt-check + audit) | `cargo xtask verify` |

Run `cargo xtask verify` (or at minimum `cargo xtask fmt` + `cargo xtask clippy`) before every commit. See [docs/setup.md](docs/setup.md) for the full command reference.

---

## Rust

Configured in the root `Cargo.toml`'s `[workspace.lints]` (`unsafe_code = "deny"`, `dbg_macro`, `todo`, `undocumented_unsafe_blocks` — every `unsafe` block says why it is sound in a `// SAFETY:` comment), which `src-egui` and `xtask` take with `[lints] workspace = true`; `tzt-core` keeps its own, stricter `[lints]` (the same, plus `clone_on_ref_ptr`, `redundant_clone`, `needless_pass_by_value`). `cargo xtask fmt`/`fmt-check`/`clippy` run against all three crates. `src-egui/clippy.toml` raises `too-many-arguments-threshold` to 12 — an egui draw function takes its frame's inputs as arguments — so only the three functions above that carry `#[allow(clippy::too_many_arguments)]`, each with its reason (#680).

### Rust formatting

- Standard `rustfmt` defaults (4-space indent, no project-specific `rustfmt.toml`)
- `cargo fmt` handles everything automatically — never format manually

### Rust naming

Follow Rust conventions without exception:

| Kind | Convention | Example |
|---|---|---|
| Functions, variables | `snake_case` | `held_width`, `gpu_load` |
| Types, traits, enums | `PascalCase` | `PollStats`, `Readings` |
| Constants, statics | `SCREAMING_SNAKE_CASE` | `CREATE_NO_WINDOW` |
| Modules | `snake_case` | `shell_guard`, `readings` |

### Documentation comments

- `//!` for module-level docs (top of file — describes the module's responsibility and design decisions)
- `///` for public functions and types
- Internal helpers do not need comments if the name is self-explanatory
- Explain *why*, not *what* — never restate the signature in prose

```rust
//! Module doc: describes responsibility and notable design decisions.

/// Detects the primary GPU name via WMI, falls back to PowerShell.
pub fn detect_gpu_name() -> Option<String> { ... }
```

### Rust error handling

- Return `Result<T, String>` from fallible functions (consistent with the rest of the codebase)
- Prefer `unwrap_or_else` over `unwrap` for graceful fallback
- `expect()` is acceptable at startup for genuinely fatal conditions
- Log errors via the `debug.rs` logging helpers (`log_debug`/`log_warn`/`log_error`) — never `eprintln!` or `dbg!` in production code

### Minimum Rust version

Both crates declare `rust-version = "1.89"` (raised from 1.77 for `File::lock` in the debug log, #563, and ureq 3, which needs 1.85, #545), and clippy enforces it: a standard-library API stabilised later fails `cargo xtask clippy` even though the pinned toolchain compiles it. Raise `rust-version` deliberately, not to make one call compile.

### Unsafe and global mutable state

- `unsafe_code = "deny"` applies to both crates. Raw Win32/FFI code opts out with a narrowly-scoped, documented `#[allow(unsafe_code)]` — a module-level `#![allow(unsafe_code)]` for modules that are thin FFI shims (`win_opacity.rs`, `win32_*.rs`, `gpu_process.rs`, `hotkey.rs`, `single_instance.rs`), or an item-level `#[allow(unsafe_code)]` on the single block elsewhere (e.g. `geometry.rs`, `update_check.rs`, the tray thread in `main.rs`). Everything else stays safe Rust.
- **Win32 bindings:** all FFI is written against the `windows` crate (maintained, typed handles, COM interfaces released on drop). Our code no longer uses `winapi` 0.3, unmaintained since 2019 (#702); don't add it back. It stays in the build only through `sysinfo` → `ntapi`. Tests of Win32 code check against an independent source (the `windows` crate in another shape, the registry, PowerShell) with real windows from `src-egui/src/test_win.rs`.
- Global `static` variables must use atomic types (`AtomicBool`, `AtomicI32`, `AtomicU64`) — never `static mut`
- State shared across threads (`TztRigApp` ↔ poll loop/tray/background threads) is always behind `Mutex` (via `lock_safe()`) or an `Arc<Atomic*>`

### `#[allow(...)]` attributes

Every `#[allow(...)]` must have a clear reason documented in the code (a preceding or inline comment). Do not add one to silence a lint without explaining why the lint doesn't apply here.

### Module structure

Keep modules focused on a single responsibility — see [docs/architecture.md](docs/architecture.md) for the module overview.
Keep domain logic in `tzt-core/` — `src-egui/` contains only UI and wiring, not business logic.

---

## egui

Every window and page is built from `src-egui/src/windows/ui_kit.rs` and `theme.rs`, documented in [UI design system](docs/ui-design-system.md). It follows Apple's Human Interface Guidelines for grouped lists. Key rules:

- **One home per setting:** a setting is edited in one place. Where it is also relevant on another page, add a link row (`windows::OpenRequest`), never a second editor.
- **Layout:** `ui_kit::hero` → footer → sidebar of `nav_item`s → page: `page_header`, then `group`s of `row`s (title and subtitle left, control right). Single-page dialogs keep hero / central / footer.
- **Controls by the choice:** on/off `toggle`, 2–5 short options `segmented`, longer lists `dropdown`, percentages `slider_pct`, show/hide + order `ordered_rows`. Don't hand-roll frames, toggles or tab buttons; change a value in `ui_kit`, never per dialog.
- **Words:** plain, sentence case, say what a setting does; a subtitle explains the row, a footnote the group.
- **Behaviour:** a change applies and is saved at once, and anything significant can be undone. A control must never change a value just by being drawn.
- **Buttons:** `theme::button` (primary, secondary, danger, text); the primary one on the trailing side.
- **Verify by eye:** open the page in a debug build with `TZT_RIG_OPEN=control:<page>` / `settings:<page>` / `about` / `status` / `updates` / `history` and screenshot it before handing over.
- **Frame API:** `egui::Frame::new()` / `Frame::NONE` — `Frame::none()` is gone in egui 0.37.
- **Panels:** `egui::Panel::top/bottom/left/right` and `CentralPanel`, shown in a `&mut Ui` (the viewport's root ui) — egui 0.37 removed the context-level panel API (`TopBottomPanel`, `SidePanel`, `show(ctx, …)`).
- **Ids:** `egui::Id::unique(…)` for a global id (`Id::new` is deprecated), `ui.scope_id()` instead of `ui.id()`.
- **Mutex pattern:** extract all view data from the guard into local variables before any `show()` call; `drop(guard)` before applying mutations.
