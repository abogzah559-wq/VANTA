<div align="center">

# VANTA

**A lightweight hardware monitor, game overlay and control center for Windows gaming PCs.**

[![Release](https://img.shields.io/github/v/release/abogzah559-wq/3zT-Rig?include_prereleases&label=release)](https://github.com/abogzah559-wq/3zT-Rig/releases)
[![License](https://img.shields.io/badge/license-MIT-3A3130)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows&logoColor=white)](https://github.com/abogzah559-wq/3zT-Rig/releases)

</div>

VANTA shows what your PC is doing without getting in the way: a small bar
at the top of the screen with the numbers you pick, instant replay and
recording for your games, and the controls for fans, power and lighting in
one window. It is a
native Rust app — no browser engine, no account, no telemetry.

## Features

- **Game overlay** — a compact, click-through strip of the metrics you choose
  (FPS, 1% low, frame time, CPU, GPU, RAM, temperatures, clocks, power,
  network and more) on top of your game. <kbd>Alt</kbd>+<kbd>E</kbd> shows or
  hides it. Seven shapes — notch, classic notch, trapezoid, island, squircle,
  rounded and square — in any colour, or no background at all; changing the
  shape never moves the numbers. CPU and GPU readings show from the first
  second. Frame rates come from a small service that reads Windows' own
  graphics events — nothing is injected into the game.
- **The island** — point at the notch and it opens: what's playing, with its
  cover and controls, and quick buttons to save a clip, record or take a
  screenshot. It also opens for a moment when the volume changes, the track
  changes or a clip is saved.
- **Instant replay and recording** — keeps the last minutes of your game and
  saves them with <kbd>Alt</kbd>+<kbd>F10</kbd>; records with
  <kbd>Alt</kbd>+<kbd>F9</kbd>; takes screenshots with
  <kbd>Alt</kbd>+<kbd>F1</kbd>; <kbd>Alt</kbd>+<kbd>Q</kbd> opens a panel
  with all of it over the game. Video is captured and encoded on the
  graphics card (NVENC, AMF or Quick Sync) with the PC's sound, so games
  keep their frame rate. Clips go to a folder per game.
- **Control Center** — profiles (Silent, Balanced, Gaming, Eco and your own)
  with fan curves, Windows power plans, AMD Ryzen, Radeon and GeForce power
  tuning and RGB lighting.
- **Video background** — any video behind your desktop icons, decoded by the
  graphics card once for every screen. Fill, fit, stretch or centre it,
  darken it, slow it down, give it sound; it pauses on its own while you
  game, while a maximised window covers it or on battery.
- **Sharp picture backgrounds** — Windows re-saves JPEG backgrounds at 85 %
  quality; VANTA keeps them at full quality.
- **Profiles that follow you** — switch automatically while a program runs,
  with a wallpaper per profile or per screen.
- **Windows tweaks** — turn the volume with the mouse wheel over the
  taskbar, and keep any window on top with <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>T</kbd>.
- **Peripherals** — battery levels of wireless headsets, keyboards, mice and
  Bluetooth devices, with a low-battery alert.
- **Session history** — record a session and chart it afterwards.
- **Updates in the app** — when a new version is out, VANTA tells you and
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

Everything stays on your PC. VANTA makes one kind of network request on
its own: checking GitHub for a newer release, which you can turn off in
Settings.

## Feedback

Found a bug or want a feature? Open an
[issue](https://github.com/abogzah559-wq/3zT-Rig/issues), or reach me on
[Discord](https://discord.gg/87m).

## Credits

VANTA is built on [RIGStats](https://github.com/dvalfrid/rigstats) 1.54.0
by Daniel Valfridsson (MIT License). Sensor readings use
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
and the [PawnIO](https://github.com/namazso/PawnIO) driver. The icon
library in Apps searches [Iconify](https://iconify.design)'s open
collections (only those under MIT, Apache 2.0, CC0 or ISC; the list of
their shapes' names ships with the app, so search is instant) and draws them
with [resvg](https://github.com/linebender/resvg). The weather beside the
taskbar clock is [weather data by Open-Meteo.com](https://open-meteo.com/)
(CC BY 4.0) for a city found through its search (location data based on
[GeoNames](https://www.geonames.org)), drawn with
[Meteocons](https://github.com/basmilius/weather-icons) by Bas Milius
(MIT). Third-party
licenses are listed in `THIRD-PARTY-NOTICES.txt`.

## License

[MIT](LICENSE)
