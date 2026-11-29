<div align="center">

# 3zT Rig

**A lightweight hardware monitor, game overlay and control center for Windows gaming PCs.**

[![Release](https://img.shields.io/github/v/release/abogzah559-wq/3zT-Rig?include_prereleases&label=release)](https://github.com/abogzah559-wq/3zT-Rig/releases)
[![License](https://img.shields.io/badge/license-MIT-3A3130)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows&logoColor=white)](https://github.com/abogzah559-wq/3zT-Rig/releases)

</div>

3zT Rig shows what your PC is doing without getting in the way: a small bar
at the top of the screen with the numbers you pick, a full dashboard when you
want it, and the controls for fans, power and lighting in one place. It is a
native Rust app — no browser engine, no account, no telemetry.

## Features

- **Game overlay** — a compact, click-through strip of the metrics you choose
  (CPU, GPU, RAM, temperatures, clocks, power, network and more) on top of
  your game. Shortcuts can be changed or turned off in Settings.
- **Dashboard** — live CPU, GPU, RAM, storage, network and motherboard
  sensors as floating panels, on a second screen, or drawn into the desktop
  wallpaper.
- **Control Center** — profiles (Silent, Balanced, Gaming, Eco and your own)
  with fan curves, Windows power plans, AMD Ryzen, Radeon and GeForce power
  tuning and RGB lighting.
- **Profiles that follow you** — switch automatically while a program runs,
  with a wallpaper per profile or per screen.
- **Peripherals** — battery levels of wireless headsets, keyboards, mice and
  Bluetooth devices, with a low-battery alert.
- **Session history** — record a session and chart it afterwards.
- **Updates in the app** — when a new version is out, 3zT Rig tells you and
  lets you install it now or later. Every update is checked against a
  signature before it is installed.

## Install

Download the latest installer from the
[Releases page](https://github.com/abogzah559-wq/3zT-Rig/releases) and run
it. The installer also registers the sensor service, which reads the
hardware sensors.

Requirements: Windows 10 (version 2004 or later) or Windows 11, 64-bit.

Windows may warn about an unknown publisher because the installer is not
code-signed yet: choose **More info** → **Run anyway**.

## Build from source

You need Rust (the pinned version installs itself), the Visual Studio C++
Build Tools and the .NET 10 SDK.

```powershell
git clone https://github.com/abogzah559-wq/3zT-Rig
cd 3zT-Rig
cargo xtask build      # sensor service + release app
cargo xtask verify     # formatting, clippy, tests, audit
```

The installer is built with NSIS 3.13:
`makensis /DVERSION=<version> build\installer.nsi`.

More in [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/](docs/).

## Privacy

Everything stays on your PC. 3zT Rig makes one kind of network request on
its own: checking GitHub for a newer release, which you can turn off in
Settings.

## Feedback

Found a bug or want a feature? Open an
[issue](https://github.com/abogzah559-wq/3zT-Rig/issues), or reach me on
[Discord](https://discord.gg/87m).

## Credits

3zT Rig is built on [RIGStats](https://github.com/dvalfrid/rigstats) 1.54.0
by Daniel Valfridsson (MIT License). Sensor readings use
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
and the [PawnIO](https://github.com/namazso/PawnIO) driver. Third-party
licenses are listed in `THIRD-PARTY-NOTICES.txt`.

## License

[MIT](LICENSE)
