# tools/

Standalone PowerShell maintenance scripts for VANTA. They are developer
helpers, not part of the build (build and test tasks live in `cargo xtask`).
Run them with PowerShell 7+ (`pwsh`).

## `measure-resources.ps1`

**What VANTA costs the PC**: samples every `vanta*` process every
`-Interval` seconds for `-Minutes` and writes a CSV with CPU (% of one
core, averaged over each interval by Windows), working set, private bytes,
threads and handles, and for the app its GPU memory and GPU use. It then
prints a summary per process. Read-only: it only reads Windows'
performance counters.

```powershell
pwsh -File tools\measure-resources.ps1 -Minutes 30 -Label release-normal
```

How the numbers in the README were taken is in
[docs/performance.md](../docs/performance.md).

## `clean-tray-ghosts.ps1`

Removes orphaned VANTA entries from Windows' system-tray icon settings
(HKCU) and from Installed Apps (HKLM) when an uninstaller is missing. It
shows what it will keep and what it will delete, asks for confirmation,
then restarts Explorer. It asks for administrator rights itself.

```powershell
pwsh -ExecutionPolicy Bypass -File tools\clean-tray-ghosts.ps1
```
