# tools/

Standalone PowerShell maintenance scripts for VANTA. These are developer/admin
helpers — not part of the app build (build/test tasks live in `cargo xtask`).
Run them with PowerShell 7+ (`pwsh`).

## `smoke-app.ps1`

**Start-up smoke test** for the egui app — run it before and after a change
to start-up, window modes or `main.rs` structure. It launches
`target\debug\vanta.exe` once per start mode and checks each:

| Mode | Checks (besides: still running, no `[ERROR]` or panic in the log) |
| --- | --- |
| `normal` | main window on-screen, no wallpaper host |
| `wallpaper` | main window parked, `vanta-wallpaper` running and attached to WorkerW |
| `wallpaper-floating` | floating panels on the wallpaper layer (#170): main window parked, host running, a panel attached to WorkerW, no panel window in the main app |
| `floating` | main window parked, a floating panel shown |
| `overlay` | main window on-screen, overlay shown |
| `just-updated` | `--just-updated=…` opens the update window |

It stops every running VANTA first (the installed app too — single-instance
guard), switches modes by editing `vanta-settings.json`, and restores the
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

**What VANTA costs the PC** (#463, #462): samples every `vanta*` process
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
prints the CPU of `vanta` and `vanta-wallpaper` (% of one core) over a
20 s window at each of `-At` seconds after start. AMD's driver takes a whole
core for ~30–120 s after a process starts rendering (#515), so a window right
after start measures that burst, not the steady cost — compare the later
windows. Stops every running VANTA first (the installed app too) and puts
your settings back afterwards. If the PC sleeps during a window, that window
is reported as invalid and the run ends: the process's CPU time stops while
the clock runs on, so it and every later window would be wrong.

```powershell
pwsh -File tools\measure-startup-cpu.ps1 -Exe "$env:ProgramFiles\VANTA\vanta.exe"
pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\vanta.exe -Layer normal
pwsh -File tools\measure-startup-cpu.ps1 -Exe .\target\release\vanta.exe -At 1,12,24,36 -Window 10
```

## `clean-tray-ghosts.ps1`

Removes ghost/orphaned VANTA entries from the Windows system-tray icon
settings (HKCU) and from Installed Apps / Programs & Features (HKLM) when an
uninstaller is missing. Shows what it will keep vs delete, asks for confirmation,
then restarts Explorer. Self-elevates to admin. See
[`docs/developer-troubleshooting.md`](../docs/developer-troubleshooting.md#ghost-entries-in-other-system-tray-icons)
for when to use it.

```powershell
pwsh -ExecutionPolicy Bypass -File tools\clean-tray-ghosts.ps1
```
