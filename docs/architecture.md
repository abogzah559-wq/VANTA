# Architecture

VANTA is a Rust workspace that builds one app, four small helper programs
and one library. Each helper exists because its work must not live in the
app's process: it has to keep running without the app, run elevated, or run
inside another process.

## What gets built

| File | Crate | What it is |
| --- | --- | --- |
| `vanta.exe` | `src-egui` | The app: tray icon, main window, overlay, island, panels, and the threads that watch Windows |
| `vanta-video.exe` | `src-egui` (`bin/video.rs`) | The video background player. Started by the app, exits with it |
| `vanta-dock.exe` | `src-egui` (`bin/dock.rs`) | The dock. Starts with Windows once turned on, so it works with the app closed |
| `vanta-setup.exe` | `src-egui` (`bin/setup.rs`) | The installer and, without its payload, the uninstaller |
| `vanta-capture.exe` | `capture` | Instant replay, recording and screenshots, encoded on the graphics card |
| `vanta-fps.exe` | `fps-service` | A Windows service that reads frame times from Windows' graphics events (ETW) |
| `vanta_shell.dll` | `shell-engine` | The Windows 11 shell engine, loaded into Explorer and the shell's own processes |

`tzt-core` holds what several of them share: the settings file, the tweaks
catalogue and engine, readings, backgrounds. `xtask` holds the build, test
and release tasks.

## The app

The UI is [egui](https://github.com/emilk/egui) on wgpu. The main window,
the overlay and each panel are viewports of one process.

### Nothing runs unless it is needed

This is the rule the code is organised around.

- **The hub** (`hub.rs`) is one thread with one hidden window. It receives
  what Windows announces (a window came to the front, a window opened or
  closed, a setting changed, the taskbar was rebuilt, a process ended) and
  passes it to whoever asked. Features subscribe to the hub; they do not
  poll.
- **The pace** (`poll.rs`) decides how often readings are taken: `Asleep`
  when nothing shows a reading, `Slow` for the tray and alerts, `Full`
  while the overlay or a live page is on screen. Whatever draws a reading
  calls `poll::looked()`; when nobody has looked for a while the pace
  drops.
- **The main loop** draws a frame when there is news and one safety frame
  every 30 seconds otherwise.
- **The frame service** waits on a named event
  (`Global\VANTA-FPS-Wanted`) and reads nothing until the app sets it.
- The mouse hook used by a few taskbar and window options is installed
  only while one of them is on and no full-screen game is in front
  (`tweaks.rs`, `hook_wanted`). The window-snap hook lives only while a
  window is being dragged.

### Readings

`tzt-core/src/readings.rs` is the record of one tick. It is filled from
Windows (its counters, the energy meter, D3DKMT for graphics cards),
NVIDIA's NVML when present, and the PawnIO driver for the processor's
temperature and power when the user installed it.

### Settings and state

Everything is under `%APPDATA%\com.vanta.app`:

- `settings.json` is the settings file, written through
  `settings::atomic_write`.
- Every feature that changes Windows first records how Windows was
  (`looks-before.json`, `tweaks-backup.json`, the accent colour, the
  original icons and so on) through `settings::write_whole`: a temporary
  file beside the target, flushed, then renamed. A power cut leaves either
  the old file or the new one.

### Changing Windows, and putting it back

What VANTA changes in Windows stays when VANTA is closed or removed. Each
feature therefore has an undo, and `system_reset.rs` calls every one of
them: that is the "Reset everything" button and the uninstaller's "Put
Windows back as it was". A new feature that changes Windows is not finished
until it is wired in there.

Tweaks (`tzt-core/src/tweaks`) are data: each is a list of registry values,
services or commands with an "on" and an "off". Turning one on stores what
was there; turning it off writes that back. VANTA asks for administrator
rights once and saves a task in the Task Scheduler (`VANTA\Run`) that
starts it with the highest rights from then on, so tweaks apply without a
prompt each time (`elevation.rs`).

## The shell engine (Windows 11)

Windows 11 draws its taskbar, Start menu and quick settings with XAML
inside its own processes. `vanta_shell.dll` is loaded into them through
Windows' XAML diagnostics interface and sets property values on the
elements VANTA's rules name; it clears them when a rule goes.

- `shell-engine/src/host.rs` is the side the app runs. `only_the_shell` is
  the single gate every load passes: the target must be one of Windows' own
  shell programs, running from Windows' own folder.
- One engine per process: the engine reserves a name per process id and a
  second copy leaves at once.
- `shell_guard.rs` is the safety breaker. The engine loads only on Windows
  builds listed in `TESTED_BUILDS` (or the one build the user chose to try
  at their own risk), and stops being loaded when Explorer closes right
  after a load, twice in a row.
- The Start menu and quick settings run in app containers. They get a copy
  of the engine in a folder they may read, with their rules beside it
  (`shell_hosts.rs`).

Some looks need no engine at all: window corners, borders and title bars
are attributes Windows lets any program set on a window (`window_look.rs`);
VANTA's clock and weather are its own small windows placed on the taskbar
(`taskbar_clock.rs`).

## Capture

`vanta-capture.exe` is started by the app while the instant replay is on,
or for one recording or screenshot. They talk in lines: commands on the
recorder's standard input, events on its standard output
(`capture/src/protocol.rs`). It grabs the screen and the PC's sound and
encodes on the graphics card. Instant replay is a ring of encoded pieces
(`ring.rs`) limited both by time and by size; the size is budgeted from the
peak bitrate, so the memory the settings page promises is not exceeded.

## Rules the code relies on

Each has one place that enforces it and a test that guards it.

1. Every change VANTA makes to Windows has an undo wired into the reset.
2. Nothing is loaded outside Windows' shell processes.
3. One engine per process.
4. No mouse hook while a full-screen game is in front.
5. A written icon holds every size Windows asks for.
6. The replay never holds more than its window, in time or in size.
7. Settings and state files are never left half-written.
8. One failing listener does not take the hub down.
9. Nothing works while it is not shown or not turned on.

## Layout

| Path | What it is |
| --- | --- |
| `src-egui/src/` | The app. `windows/` holds the pages, `app/` the overlay, island and panels, `widgets/` the tools panel's pieces, `bin/` the helper programs |
| `src-egui/src/windows/ui_kit.rs`, `theme.rs` | Every control and token the UI is built from |
| `src-egui/i18n/ar.txt` | The Arabic text, one `English<TAB>Arabic` line each |
| `tzt-core/` | Shared logic |
| `shell-engine/` | The Windows 11 shell engine |
| `capture/` | The recorder |
| `fps-service/` | The frame service |
| `xtask/` | `cargo xtask build`, `verify`, `installer`, `notices`, `sign-update` |
| `build/` | Third-party notices template, the PawnIO setup, the previous NSIS installer script |
| `third_party/` | Patched copies of `epaint`, `egui-wgpu`, `egui-winit` and `tray-icon` |
