<div align="center">

# VANTA

**A light game overlay, instant replay and Windows customiser for gaming PCs, written in Rust.**

[![Release](https://img.shields.io/github/v/release/abogzah559-wq/3zT-Rig?include_prereleases&label=release)](https://github.com/abogzah559-wq/3zT-Rig/releases)
[![License](https://img.shields.io/badge/license-MIT-3A3130)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows&logoColor=white)](https://github.com/abogzah559-wq/3zT-Rig/releases)

</div>

VANTA shows what your PC is doing without getting in the way, keeps the
last minutes of your game ready to save, and lets you shape how Windows
looks and behaves, all from one window. It is a native Rust app: no browser
engine, no account, no telemetry, and nothing is ever loaded into a game.

I built it to be light first. Anything that is not on screen or not turned
on does no work, and every feature was measured next to a game before it
went in. The numbers are in [Performance](#performance).

## Features

### In the game

- **Overlay**: a small click-through strip with the readings you choose
  (FPS, 1% low, frame time, CPU, GPU, RAM, temperatures, clocks, power,
  network and more). <kbd>Alt</kbd>+<kbd>E</kbd> shows or hides it. Seven
  shapes in any colour, or no background at all. Frame rates come from a
  small service that reads Windows' own graphics events.
- **The island**: point at the notch and it opens with what is playing, its
  cover and controls, and buttons to save a clip, record or take a
  screenshot.
- **Instant replay and recording**: <kbd>Alt</kbd>+<kbd>F10</kbd> saves the
  last minutes, <kbd>Alt</kbd>+<kbd>F9</kbd> records,
  <kbd>Alt</kbd>+<kbd>F1</kbd> takes a screenshot, and
  <kbd>Alt</kbd>+<kbd>Q</kbd> opens a panel with all of it over the game.
  Video is captured and encoded on the graphics card (NVENC, AMF or Quick
  Sync) with the PC's sound and, if you want, your microphone. Clips go to a
  folder per game.
- **Alerts**: a quiet card when a temperature or load passes the limit you
  set.
- **Session history**: record a session and chart it afterwards.

### Windows

- **Tweaks**: about a hundred well-known Windows settings for privacy,
  games, the taskbar and the system, each explained in a sentence. VANTA
  records what was there before, so every one can be undone, and a list
  shows everything it has changed.
- **Game Optimizer**: a clean-up and a set of game settings in three steps,
  the third of which puts everything back.
- **Screen**: brightness and contrast over DDC/CI, and colour (red, green,
  blue, gamma, black level) written into a colour profile that Windows
  loads by itself, with or without VANTA.
- **Reset everything**: one button puts Windows back as it was before
  VANTA first changed it.

### Looks

- **Taskbar** (Windows 11): colour, glass, rounded and floating shapes,
  part by part; the Start menu, quick settings, File Explorer and Settings
  in glass too.
- **Clock and weather on the taskbar**: VANTA's own clock with a full
  editor (Gregorian or Hijri date, sizes, weights, position) and a weather
  piece in place of Windows' own.
- **Windows' own look**: corners, border and title bar material of every
  window; windows that stick to edges and to each other while dragged.
- **Accent colour**, dark and light mode, taskbar alignment, search,
  seconds on the clock and the other switches Windows hides in five places.
- **Kits**: ten ready looks that change all of the above with one click,
  and your own, saved to a small file you can share.
- **App icons**: give any app on the desktop, Start menu or taskbar another
  icon, from a library of about 69,000 open icons that is searched as you
  type, with suggestions for every app at once.
- **Dock**: a row of pinned and open programs with live window previews.
- **Tools panel**: <kbd>Alt</kbd>+<kbd>W</kbd> opens a panel with a
  launcher and calculator, calendar, prayer times, world clocks, a focus
  timer, clipboard history, notes, a file shelf, screen time, virtual
  desktops and more. Each piece has its own switch, and the panel is off
  until you turn it on.
- **Backgrounds**: any video behind the desktop icons, decoded by the
  graphics card and paused while you game; pictures kept at full quality; a
  background per profile or per screen.

### The app itself

- English and Arabic (right to left), light or dark, interface size from
  85% to 130%.
- Profiles that switch by themselves while a game runs.
- Updates inside the app, each checked against a signature before it is
  installed.
- Its own installer and uninstaller. Removing VANTA can put Windows back
  first.

## Install

Download the latest installer from the
[Releases page](https://github.com/abogzah559-wq/3zT-Rig/releases) and run
it. Every release lists the installer's SHA-256.

Requirements: 64-bit Windows 10 (version 2004 or later) or Windows 11.

Windows may warn about an unknown publisher because the installer is not
code-signed by a certificate authority: choose **More info**, then **Run
anyway**.

The installer asks before it does two optional things:

- installing the [PawnIO](https://github.com/namazso/PawnIO) driver, which
  reads the processor's temperature and power (without it those two
  readings stay empty and everything else works);
- letting the recorder save into folders that Windows' "Controlled folder
  access" protects. This is off unless you choose it.

## Windows 10 and Windows 11

Everything that reaches inside the Windows 11 shell (the taskbar's look,
glass menus, the taskbar clock and weather, window corners and borders, the
hidden tray icons) exists on Windows 11 only. On Windows 10 those options
are not shown at all; the overlay, capture, tweaks, screen, icons, dock,
tools and backgrounds are.

The taskbar engine depends on how a given Windows build draws its taskbar,
so it only runs on builds it was tried on. On any other build the options
are off, with a "Try on this Windows" choice that runs the engine at your
own risk under a safety breaker: if Explorer closes right after the engine
loads, twice in a row, VANTA turns it off again by itself.

What was tested for this release, and on which builds, is listed in the
[release notes](https://github.com/abogzah559-wq/3zT-Rig/releases).

## What antivirus software may notice

VANTA is open about the two things it does that security software watches
for:

- **A library inside Explorer.** Windows 11 draws its taskbar with XAML
  inside `explorer.exe`, and no setting from outside reaches how it looks.
  When you turn on a taskbar or glass look, VANTA asks Windows to load
  `vanta_shell.dll` into Explorer (and into the Start menu, quick settings
  and Settings processes for their looks) through Windows' own XAML
  diagnostics interface, the one developer tools use. It is loaded into
  those shell processes only, never into a game or any other app, and only
  while one of those looks is on.
- **A service that reads frame rates.** `vanta-fps.exe` runs as a Windows
  service and reads the graphics events Windows already publishes (ETW). It
  sleeps unless the overlay is showing frame rates.

The mouse hook used by a few taskbar and window options is never installed
while a full-screen game is in front. All of it is in this repository to
read.

## Performance

Measured on one PC (Core i5-14400F, RTX 4070 SUPER, 2560x1440) with a test
program that keeps the graphics card at 100%, ten minutes a state:

| State | VANTA CPU (of one core) | Wake-ups / s |
|---|---|---|
| In the tray, nothing shown | 1.3% | 221 |
| Overlay on, at the desktop | 1.6% | 167 |
| Instant replay on, at the desktop | 1.1% | 139 |
| In a full-screen game, overlay and replay on | 1.2% | 155 |

In the game the recorder is a second process: 6% of one core and about a
third of the graphics card's encoder. The test program ran at 208 fps alone
and 189 fps with the overlay and a 20-minute instant replay on (-9%), the
1% low went from 172 to 154 fps, and the longest frame was 11 ms.

How it is measured is in [docs/performance.md](docs/performance.md).

## Build from source

You need Rust (the pinned version installs itself) and the Visual Studio
C++ Build Tools.

```powershell
git clone https://github.com/abogzah559-wq/3zT-Rig
cd 3zT-Rig
cargo xtask build      # release build of the app and its helpers
cargo xtask verify     # formatting, clippy, tests, audit
cargo xtask installer  # packs the release build into the installer
```

More in [CONTRIBUTING.md](CONTRIBUTING.md) and [docs/](docs/).

## Privacy

Everything stays on your PC. VANTA makes network requests only for things
you can see and turn off:

- checking GitHub for a newer release;
- the weather piece, which asks [Open-Meteo](https://open-meteo.com/) for
  the city you chose;
- the icon library, which fetches the shapes of icons you look at from
  [Iconify](https://iconify.design).

## Known limits

- Recording a screen that is rotated is not supported.
- A recording in progress is lost if the PC loses power (the MP4 is
  finished when recording stops).
- Wi-Fi, Bluetooth and "eject" pieces of the tools panel were written
  against Windows' documentation and could not be tried on real hardware
  yet.
- Developed and tried on one Windows 11 PC. On Windows 10 the Windows 11
  options are hidden and the rest uses the same code, but this release has
  not been run on a real Windows 10 install or installed on a clean PC yet.
- The tweaks that change the whole PC (services, policies, power plan) are
  written to be undone and are covered by tests of what they write, but
  only the per-user ones were switched on and off again on a real PC for
  this release. "What VANTA changed" lists each one with an undo, and
  "Reset everything" undoes them all.

## Feedback

Found a bug or want a feature? Open an
[issue](https://github.com/abogzah559-wq/3zT-Rig/issues), or reach me on
[Discord](https://discord.gg/87m).

## Credits

VANTA started from [RIGStats](https://github.com/dvalfrid/rigstats) 1.54.0
by Daniel Valfridsson (MIT). Parts of the tools panel are adapted from
[Lucent](https://github.com/Ayoub-Yone/Lucent) (MIT). The processor's
temperature and power are read through the
[PawnIO](https://github.com/namazso/PawnIO) driver. The icon library
searches [Iconify](https://iconify.design)'s open collections (only those
under MIT, Apache 2.0, CC0 or ISC) and draws them with
[resvg](https://github.com/linebender/resvg). Weather data is by
[Open-Meteo.com](https://open-meteo.com/) (CC BY 4.0), with location data
based on [GeoNames](https://www.geonames.org), drawn with
[Meteocons](https://github.com/basmilius/weather-icons) by Bas Milius
(MIT).

Everything is listed with its licence in [THIRD_PARTY.md](THIRD_PARTY.md);
the licences of the Rust libraries ship with the app as
`THIRD-PARTY-NOTICES.txt`.

## License

[MIT](LICENSE)
