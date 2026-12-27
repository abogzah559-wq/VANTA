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

- **GitHub private vulnerability reporting** — [Report a vulnerability](https://github.com/abogzah559-wq/VANTA/security/advisories/new) (preferred)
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

VANTA runs with the user's own rights. A change that needs an administrator's goes to a copy of `vanta.exe` started through Windows' own prompt with a typed request (one of a fixed set of operations), whose hash is on its command line. It installs a Windows service (`vanta-fps`) that reads frame times and, when the user turns it on, the processor's temperature and power through the PawnIO kernel driver, and, while the experimental Explorer styling is on, loads `vanta_shell.dll` into Windows' own shell processes on Windows 11. Security issues most relevant to this project:

- Privilege escalation through the elevated task or the frame service
- The shell engine being loaded into a process other than Windows' own shell programs
- Installer or auto-updater tampering (supply chain)
- Kernel driver misuse via PawnIO
- Unintended data exposure in clips, the debug log or the report
