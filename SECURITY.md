# Security Policy

## Supported Versions

Only the latest release receives security fixes.

| Version | Supported |
|---|---|
| Latest release | ✅ |
| Older versions | ❌ |

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub issues.**

Use one of these private channels:

- **GitHub private vulnerability reporting** — [Report a vulnerability](https://github.com/abogzah559-wq/3zT-Rig/security/advisories/new) (preferred)
- **Discord** — https://discord.gg/87m (ask for a private channel)

Include as much of the following as possible:

- Type of issue (e.g. privilege escalation, the shell engine loaded where it should not be, installer tampering)
- Steps to reproduce
- Affected version
- Potential impact

## Response Timeline

| | Target |
|---|---|
| Acknowledgement | Within 7 days |
| Patch release | Within 14 days of confirmed vulnerability |

## Scope

VANTA asks for administrator rights once and then starts through a scheduled task with the highest rights. It installs a Windows service (`vanta-fps`) that reads frame times, loads `vanta_shell.dll` into Windows' own shell processes on Windows 11, and can use the PawnIO kernel driver for the processor's temperature and power. Security issues most relevant to this project:

- Privilege escalation through the scheduled task, the elevated app or the frame service
- The shell engine being loaded into a process other than Windows' own shell programs
- Installer or auto-updater tampering (supply chain)
- Kernel driver misuse via PawnIO
- Unintended data exposure in clips, session logs or the debug log
