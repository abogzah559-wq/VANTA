# tools/

Standalone PowerShell maintenance scripts for VANTA. They are developer
helpers, not part of the build (build and test tasks live in `cargo xtask`).
Run them with PowerShell 7+ (`pwsh`).

What VANTA costs the PC is measured with `cargo xtask measure` (see
[docs/performance.md](../docs/performance.md)).

## `clean-tray-ghosts.ps1`

Removes orphaned VANTA entries from Windows' system-tray icon settings
(HKCU) and from Installed Apps (HKLM) when an uninstaller is missing. It
shows what it will keep and what it will delete, asks for confirmation,
then restarts Explorer. It asks for administrator rights itself.

```powershell
pwsh -ExecutionPolicy Bypass -File tools\clean-tray-ghosts.ps1
```
