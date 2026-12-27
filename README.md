<div align="center">

<img src="assets/icon-256.png" width="96" alt="">

# VANTA

**Your taskbar, your game overlay, your replays and your microphone in one light Windows app, written in Rust.**

[![Release](https://img.shields.io/github/v/release/abogzah559-wq/VANTA?include_prereleases&label=release)](https://github.com/abogzah559-wq/VANTA/releases)
[![License](https://img.shields.io/badge/license-MIT-3A3130)](LICENSE)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?logo=windows&logoColor=white)](https://github.com/abogzah559-wq/VANTA/releases)

![VANTA's Overview page](docs/images/overview.png)

</div>

I wanted one program for the things I kept installing five programs for: a
taskbar I can shape, the frame rate in a corner of the game, the last
minutes saved when something happens, and a microphone that does not carry
my keyboard. VANTA is that program. It is native (Rust, Direct2D and
Windows' own compositor), has no account and no telemetry, and rests when
nothing of it is on the screen.

Two rules hold for all of it. **Nothing runs that is not needed**: a feature
that is off, or that nobody sees, does no work. **Everything can be undone**:
what VANTA changes in Windows is written down first, with what was there
before, and one button puts all of it back.

- [What it does](#what-it-does)
- [Install](#install)
- [Windows 10 and Windows 11](#windows-10-and-windows-11)
- [Tested on](#tested-on)
- [How it works](#how-it-works)
- [What antivirus software may notice](#what-antivirus-software-may-notice)
- [Performance](#performance)
- [Privacy](#privacy)
- [Build from source](#build-from-source)
- [Credits and licences](#credits-and-licences)

## What it does

### The VANTA bar

![The VANTA bar in three of its looks](docs/images/bar.png)

A taskbar of its own in place of Windows': your pins, your open apps with
live previews and jump lists, the hidden icons, network, sound, battery,
input language and notifications. It behaves as Windows 11's does, down to
how a button moves when you press it, and then lets you change what Windows
does not:

- at the bottom or the top, docked or floating, whole or in islands;
- nine looks, and each part by itself: glass, colour, corners, labels,
  marks, icons that grow under the pointer, how a window goes to its button;
- a clock with faces, Gregorian or Hijri dates and world clocks, and the
  weather with its forecast.

If VANTA ever ends without giving Windows' taskbar back, a small second
program does. <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>
does it by hand.

### In the game

![The Overlay page, with a preview of the plate](docs/images/overlay.png)

- **Overlay**: a small plate the pointer passes through, with the readings
  you choose: FPS, 1 % low, frame time, processor, graphics card, memory,
  temperatures, power, network. Frame rates come from Windows' own graphics
  events; nothing goes into the game.
- **The island**: rest the pointer on the plate (or press
  <kbd>Alt</kbd>+<kbd>I</kbd>) and it opens: what is playing, sound for each
  app, microphone, devices and their batteries, do not disturb.

  ![The Island page, with a preview of the island](docs/images/island.png)

- **Alerts**: a quiet card when a temperature or a load stays over your
  limit.

### Capture

![The capture panel over the desktop, recording](docs/images/capture.png)

- **Instant replay** (<kbd>Alt</kbd>+<kbd>F10</kbd>): the last seconds or
  minutes, kept in memory or on a drive of your choice.
- **Recording** (<kbd>Alt</kbd>+<kbd>F9</kbd>): hold it, mark a moment, go on
  in a new file after so many minutes. A recording cut off by a crash or a
  power cut is finished at the next start.
- **Screenshots** (<kbd>Alt</kbd>+<kbd>F1</kbd>) of the screen, a window or a
  part you draw, HDR included.
- H.264, HEVC or AV1 on the graphics card, MP4 or MKV; the game, voice chat,
  the PC and the microphone each on a track of its own if you like.
- A panel over the game (<kbd>Alt</kbd>+<kbd>X</kbd>) and a gallery
  (<kbd>Alt</kbd>+<kbd>Z</kbd>) with a player that cuts and exports.

### The microphone

![The Microphone page](docs/images/microphone.png)

Every app that records hears your microphone through VANTA, with no virtual
device to choose: noise, keyboard clicks and hum taken away, a gate, an
equaliser of eight bands, a compressor, a de-esser, a limiter. Pick a
profile, or open the studio and set all of it, with meters and a "listen to
yourself" that plays what the others hear.

Three engines take the noise: **Neural** (DeepFilterNet 3) hears a voice
best; **Lightweight** (RNNoise) is for slow PCs and makes your voice 12 ms
late, a third of what Neural does; **Classic** needs no model. All of it runs
on your PC.

### Looks

![The ten kits, as the first start offers them](docs/images/looks.png)

- **Kits**: whole looks with one click, and your own, saved to a file.
- **App icons**: another icon for any app on the desktop, the Start menu and
  the bar: from a library of about 69,000 open icons, a picture, or one shape
  suggested for every app at once.
- **Desktop**: pictures, a slideshow or a video behind the icons (paused
  while you play), and your Wallpaper Engine library.
- **Widgets panel** (<kbd>Alt</kbd>+<kbd>W</kbd>): fourteen pieces, from a
  launcher with a calculator to prayer times, a clipboard history and a
  shelf for files.
- Window corners, borders, title bars, the accent colour and dark mode in
  one place.

### The PC

- **Tweaks**: about ninety well-known settings of Windows, each with a
  sentence on what it does and what it risks.
- **Device health**: drives, clean-up, memory, start-up, battery,
  temperatures, drivers and network, with a score that says what to look at
  first.
- **Screen**: brightness and contrast on the monitor itself, and a guided
  calibration for each screen.

English and Arabic, right to left where it should be, light or dark, from
85 % to 150 %.

## Install

Download `VANTA-Setup.exe` from the
[Releases page](https://github.com/abogzah559-wq/VANTA/releases) and run it.
Its SHA-256 is in the release notes.

You need 64-bit Windows 10 (version 2004 or later) or Windows 11. Nothing
else: no runtime, no framework.

The installer is not signed by a certificate authority, so SmartScreen says
that it does not know who made it: **More info**, then **Run anyway**. The
two things it asks about are off until you turn them on:

- the [PawnIO](https://pawnio.eu) driver, for the processor's temperature
  and power. Without it those two readings stay empty;
- using the VANTA bar in place of Windows' taskbar from the start.

You can also install it for yourself only, without an administrator. The
frame rate, the processor's temperature and the microphone need one, so they
are left out then.

To take VANTA off, use Settings, Apps. It puts Windows back as it was unless
you say otherwise, and keeps your settings only if you want them kept.

## Windows 10 and Windows 11

| | Windows 11 | Windows 10 |
|---|---|---|
| VANTA bar, clock, weather | yes | yes, without the icons of the notification area, the input language and the Show desktop button |
| Overlay, island, alerts | yes | yes |
| Capture | yes | yes; Windows draws a yellow edge round a window that is captured |
| Microphone | yes | yes |
| Kits, icons, desktop, widgets | yes | yes |
| Tweaks | those of Windows 11 | those of Windows 10 |
| Window corners, borders, title bar material | yes | no: Windows 10 has none |
| Restyling Windows' own taskbar and Start menu (experimental) | on the builds it was tried on | no |

## Tested on

What was tried, and where. A gap is said to be one.

| | |
|---|---|
| A gaming PC: Windows 11, i5-14400F, RTX 4070 SUPER, three screens, a USB microphone | one evening's check: the overlay and the bar over a game, recording with NVENC, the microphone, three screens, two hours of its pages, removal. What it found is mended in this release, but tried again only on the laptop and in the virtual machine |
| A laptop: Windows 11, i7-10510U, Intel UHD and GeForce MX250, 1920x1080 at 125 % | every day of its making; the tests; a six-hour recording run; the figures below |
| A virtual machine: a clean Windows 11, in Arabic, with no graphics card and no internet | install, every page in both languages, every tweak on and off, removal; an upgrade over 0.1.0; high contrast; an account without administrator rights |
| Windows 10 | **not tried.** VANTA is written for it from version 2004 on, and knows what it does not have, but nobody has run it there |
| An HDR screen | **not tried.** Recording in HDR and the HDR calibration were checked by their numbers only |
| AMD graphics cards, ARM PCs | **not tried** |

After the removal in the virtual machine, 2,104 places in Windows were compared with how they were
before VANTA: none was different. (The PawnIO driver stays if you chose it: it is another project's, and other programs may use it.)

## How it works

- **The bar is a window of VANTA's.** Windows' taskbar is hidden through the
  ways Windows has for that, and nothing is loaded into Explorer. (There is
  an experimental option that does restyle Windows' own taskbar from inside
  Explorer. It is off, and says what it does.)
- **The microphone's effect runs in Windows' audio engine**, as the effects
  of sound card makers do. Windows only loads effects it did not sign when a
  setting of its audio engine says so (`DisableProtectedAudioDG`). Turning
  the microphone on asks for an administrator once, changes that setting,
  listens whether sound comes through, and puts everything back if it does
  not. Turning it off puts everything back too.
- **The driver is a choice.** Only the processor's temperature and power need
  it.
- **Nothing goes into a game.** Capture and the overlay work from outside.
  The source holds an experiment that takes a game's pictures from inside it;
  it is not built into the releases, because anti-cheat software may take it
  for something else.
- **What needs an administrator is asked for each time**, by a copy of VANTA
  that knows a fixed set of jobs. The app itself never runs as one.

More in [docs/architecture.md](docs/architecture.md).

## What antivirus software may notice

Some of what VANTA does is what security software looks for. This is all of
it:

- `vanta-fps.exe`, a Windows service, reads the graphics events Windows
  publishes (ETW). It sleeps unless frame rates are shown.
- `vanta_apo.dll` is loaded by Windows' audio engine while the microphone's
  processing is on.
- `vanta_shell.dll` is loaded into Explorer only with the experimental option
  above.
- Keyboard and mouse are listened to for your shortcuts and a few options.
  Not while a full-screen game is in front, except for the shortcuts you use
  in games.
- PawnIO is a signed driver of another project, installed only if you choose
  it.

## Performance

On the laptop above, three minutes each, of one core of its processor:

| | Processor | Private memory |
|---|---|---|
| In the notification area, nothing else on | 0.01 % | 10 MB |
| The overlay on, new readings every second | 0.14 % | 18 MB |
| The settings window open, its charts moving | 0.35 % | 83 to 91 MB |

It starts in 0.03 s (0.5 s the first time after a start of Windows), and its
window shows 0.08 s after the click.

What each state may cost, all the figures and how it is measured: [docs/performance.md](docs/performance.md).

## Privacy

By itself VANTA talks to three places, each listed under General, About, with
a switch:

- **GitHub**, once a day, for a newer version;
- **[Open-Meteo](https://open-meteo.com)**, for the weather of the city you
  chose;
- **[Iconify](https://iconify.design)**, for the icons you look at in the
  library.

Two more go where you send them: a calendar whose link you add, and the
connection test in Device health. Nothing else leaves your PC. Reports for a
bug are made only when you ask, with names and folders taken out, and it is
you who sends them.

## Known limits

- A program that takes the microphone for itself alone (Windows' "exclusive
  mode") hears it without VANTA. Few do.
- Notification area, input language and "Show desktop" are Windows' own
  things that VANTA's bar reads from Windows' taskbar. A Windows update can
  change how; then that part of the bar hides, and the rest goes on.
- On a PC without a graphics card the recorder works on the processor and
  takes a good part of it.
- A few games keep their pictures for themselves; those are captured as the
  screen, with what lies over them.
- Neural noise suppression makes your voice 42 ms late, more than the other
  two. The Microphone page says how much it is on your PC.

## Build from source

You need Rust (the pinned version installs itself) and the Visual Studio C++
Build Tools.

```powershell
git clone https://github.com/abogzah559-wq/VANTA
cd VANTA
cargo xtask build      # the app and its helpers
cargo xtask verify     # formatting, lints, tests, audit
cargo xtask package    # the installer
```

More in [docs/setup.md](docs/setup.md) and [CONTRIBUTING.md](CONTRIBUTING.md).

## Feedback

A bug, or something you miss? Open an
[issue](https://github.com/abogzah559-wq/VANTA/issues), or find me on
[Discord](https://discord.gg/87m).

## Credits and licences

VANTA started from [RIGStats](https://github.com/dvalfrid/rigstats) by Daniel
Valfridsson. Large parts of the bar are ported from
[Muelle](https://github.com/crafter-station/Muelle), and parts of the island
and the widgets from [Lucent](https://github.com/Ayoub-Yone/Lucent). The
icons are [Lucide](https://lucide.dev)'s; the type is
[Inter](https://github.com/rsms/inter),
[IBM Plex Sans Arabic](https://github.com/IBM/plex) and
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono). The microphone's
models are [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet) 3 and
RNNoise, as [nnnoiseless](https://github.com/jneem/nnnoiseless) has it. Weather
data by
[Open-Meteo.com](https://open-meteo.com) (CC BY 4.0), places from
[GeoNames](https://www.geonames.org). Temperatures through
[PawnIO](https://pawnio.eu). Thank you.

All of it, with its licences, is in [THIRD_PARTY.md](THIRD_PARTY.md); those of
the Rust libraries are installed with VANTA as `THIRD-PARTY-NOTICES.txt`.

VANTA itself is under the [MIT licence](LICENSE).
