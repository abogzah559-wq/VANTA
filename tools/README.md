# tools/

Standalone PowerShell maintenance scripts for 3zT Rig. These are developer/admin
helpers — not part of the app build (build/test tasks live in `cargo xtask`).
Run them with PowerShell 7+ (`pwsh`).

## `dev-sidecar.ps1`

Runs the **debug sensor sidecar** in place of the installed `3zt-rig-service`
service, so Control Center changes can be tested on real hardware. Needs an
elevated PowerShell. Dry-run by default (UI works, nothing is written to the
hardware); `-Live` for real writes. Ctrl+C hands everything back to the
firmware and starts the installed service again. The full workflow is in
"Live testing on real hardware" in
[`docs/control-architecture.md`](../docs/control-architecture.md).

```powershell
pwsh -File tools\dev-sidecar.ps1 -Live
```

## `smoke-app.ps1`

**Start-up smoke test** for the egui app — run it before and after a change
to start-up, window modes or `main.rs` structure. It launches
`target\debug\3zt-rig.exe` once per start mode and checks each:

| Mode | Checks (besides: still running, no `[ERROR]` or panic in the log) |
| --- | --- |
| `normal` | main window on-screen, no wallpaper host |
| `wallpaper` | main window parked, `3zt-rig-wallpaper` running and attached to WorkerW |
| `wallpaper-floating` | floating panels on the wallpaper layer (#170): main window parked, host running, a panel attached to WorkerW, no panel window in the main app |
| `floating` | main window parked, a floating panel shown |
| `overlay` | main window on-screen, overlay shown |
| `just-updated` | `--just-updated=…` opens the update window |

It stops every running 3zT Rig first (the installed app too — single-instance
guard), switches modes by editing `3zt-rig-settings.json`, and restores the
file byte for byte afterwards. Exit code = number of failed modes; a failure
prints the log's errors and the app's windows.

```powershell
cargo build --manifest-path src-egui/Cargo.toml
pwsh -File tools\smoke-app.ps1                  # all modes
pwsh -File tools\smoke-app.ps1 -Only wallpaper  # one mode
pwsh -File tools\smoke-app.ps1 -Only wallpaper,wallpaper-floating  # several
pwsh -File tools\smoke-app.ps1 -Restart         # start the installed app afterwards
```

## `measure-resources.ps1`

**What 3zT Rig costs the PC** (#463, #462): samples every `3zt-rig*` process
and `WmiPrvSE` every `-Interval` seconds for `-Minutes` and writes a CSV — CPU
(% of one core, averaged over each interval by Windows), working set, private
bytes, threads, handles, and for the app its GPU dedicated memory and GPU
engine utilization — then prints a summary per process (average and peak
CPU, memory range, handle drift). Read-only: only performance counters, no
WMI while measuring (WmiPrvSE is measured). The service's three processes
show by role when the shell may read their command lines (elevated), else
by pid. The numbers go into "Resource budget" in
[docs/architecture.md](../docs/architecture.md).

```powershell
pwsh -File tools\measure-resources.ps1 -Minutes 30 -Label release-normal
```

## `measure-startup-cpu.ps1`

**The app's CPU over time after it starts** (#663): starts `-Exe` in a window
layer (default the desktop wallpaper; `-Floating` for floating panels) and
prints the CPU of `3zt-rig` and `3zt-rig-wallpaper` (% of one core) over a
20 s window at each of `-At` seconds after start. AMD's driver takes a whole
core for ~30–120 s after a process starts rendering (#515), so a window right
after start measures that burst, not the steady cost — compare the later
windows. Stops every running 3zT Rig first (the installed app too) and puts
your settings back afterwards. If the PC sleeps during a window, that window
is reported as invalid and the run ends: the process's CPU time stops while
the clock runs on, so it and every later window would be wrong.

```powershell
pwsh -File tools\measure-startup-cpu.ps1 -Exe "$env:ProgramFiles\3zT Rig\3zt-rig.exe"
pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\3zt-rig.exe -Layer normal
pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\3zt-rig.exe -At 1,12,24,36 -Window 10
```

## `openrgb-asus-watch.ps1`

Reports ASUS lighting devices **added to OpenRGB** since the last review, so
3zT Rig can follow. Reads OpenRGB's ASUS detector sources (product ids and
names only — protocol documentation, no code copied) and compares them with
`openrgb-asus-baseline.json`, the list already reviewed. Each new entry says
which 3zT Rig driver handles its protocol family (keyboard table, monitor
table, Aura USB) — then support is mostly a table entry plus a hardware check —
or that none does yet (mice, AIO coolers, ...).

```powershell
pwsh -NoProfile -File tools/openrgb-asus-watch.ps1                  # report new entries
pwsh -NoProfile -File tools/openrgb-asus-watch.ps1 -Json            # the same, as JSON
pwsh -NoProfile -File tools/openrgb-asus-watch.ps1 -UpdateBaseline  # after review: mark all as seen
```

A new entry in a supported family becomes an issue and a pull request that
adds it as **unverified** (`Verified` stays false in its model table) — it
is marked verified only once someone has seen it work on the hardware. The
supported-devices list (`docs/supported-devices.md`, the website) is
generated from those tables, so it follows; see `LightingCatalog`.

## `clean-tray-ghosts.ps1`

Removes ghost/orphaned 3zT Rig entries from the Windows system-tray icon
settings (HKCU) and from Installed Apps / Programs & Features (HKLM) when an
uninstaller is missing. Shows what it will keep vs delete, asks for confirmation,
then restarts Explorer. Self-elevates to admin. See
[`docs/developer-troubleshooting.md`](../docs/developer-troubleshooting.md#ghost-entries-in-other-system-tray-icons)
for when to use it.

```powershell
pwsh -ExecutionPolicy Bypass -File tools\clean-tray-ghosts.ps1
```

## `keyboard-listen-guided.ps1`

A guided, read-only live check of an ASUS keyboard (#457): opens a console
with numbered steps in Swedish ("Håll ned Fn, tryck 2 …"), listens to every
collection of the keyboard except `mi_00`, sends only the documented `12 00`
and `12 01` at the start and the end, and writes prompts and input reports
to a log. Found the Azoth X's profile event (`docs/keyboard-research.md`).

```powershell
pwsh -File toolskeyboard-listen-guided.ps1                         # on the ROG Omni receiver (report 0x02)
pwsh -File toolskeyboard-listen-guided.ps1 -ProductId 1c24 -Report 0   # by cable
```

The log holds the key-state reports (`71`) of what was typed meanwhile —
don't share it beyond the issue.

## `hid-caps.ps1`

Prints every HID collection of a device and what its report descriptor
declares — usage page/usage, report lengths, each input/output/feature
usage with its report id. Read-only (the collections are opened without
access rights; nothing is sent), so it is the first step before any code
for a new device: it shows what the device can be asked or told through
*documented* HID usages — a telephony headset's LED outputs, a consumer
control's buttons — and which collections are vendor-defined (page `0xFFxx`,
whose commands must come from a schema, never from probing).

```powershell
pwsh -NoProfile -File tools/hid-caps.ps1 -Match "vid_0b05&pid_1afa"   # the ROG Delta II
```

Used for the Delta II's mute lamp (`docs/control-architecture.md`,
"Microphone mute and the mute lamp"): the collection declares the standard
LED usages, but the lamp doesn't follow them.
