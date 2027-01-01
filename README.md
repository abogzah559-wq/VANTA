<div align="center">

<img src="docs/images/banner.png" width="100%" alt="VANTA">

**A taskbar, game overlay, instant replay and microphone filter for Windows, in one light app.**

[![Download](https://img.shields.io/badge/Download-VANTA--Setup.exe-7C6CFF?style=for-the-badge)](https://github.com/abogzah559-wq/VANTA/releases/latest)

[![Release](https://img.shields.io/github/v/release/abogzah559-wq/VANTA?label=release&color=7C6CFF)](https://github.com/abogzah559-wq/VANTA/releases/latest)
[![Build](https://img.shields.io/github/actions/workflow/status/abogzah559-wq/VANTA/build.yml?branch=main&label=build)](https://github.com/abogzah559-wq/VANTA/actions/workflows/build.yml)
[![Windows 10 and 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4)](#compatibility)
[![MIT licence](https://img.shields.io/badge/licence-MIT-555555)](LICENSE)

</div>

## Features

### The VANTA bar

Replaces the Windows taskbar. It has your pins, open apps with live previews, jump lists, tray icons, a clock and the weather. Place it at the top or the bottom, docked, floating or split into islands, and change its glass, colours, sizes and motion.

![The VANTA bar, docked, floating and split into islands](docs/images/bar.png)

### The island

A small panel at the top edge of the main screen. At rest it shows the time, the cover of the song that is playing, or the people and timer of your Discord call. Open it for two pages: **Music**, with playback controls and a seek bar, and **Discord**, with a green ring around whoever is speaking and buttons to mute, deafen and leave. Direct messages drop down from it. The Discord page needs a Discord application of your own; the app has a guide.

![The island open on its Music page and on its Discord page](docs/images/island.png)

<table>
<tr>
<td width="50%" valign="top">

### Game overlay

FPS, 1% low, frame time, temperatures, power and load, in a small plate that clicks pass through. Nothing is loaded into the game.<br>
<img src="docs/images/overlay.jpg" alt="The overlay in a corner of a game">

</td>
<td width="50%" valign="top">

### Instant replay and recording

Save the last moments with <kbd>Alt</kbd>+<kbd>F10</kbd>, or record with <kbd>Alt</kbd>+<kbd>F9</kbd>. H.264, HEVC or AV1, as your graphics card allows. Cut clips in the gallery.<br>
<img src="docs/images/capture.jpg" alt="The capture panel over a game">

</td>
</tr>
<tr>
<td width="50%" valign="top">

### Cleaner microphone

Removes noise, keyboard clicks and hum before your apps hear you, with no virtual device to choose. All processing stays on your PC.<br>
<img src="docs/images/microphone.png" alt="The Microphone page with its live meters">

</td>
<td width="50%" valign="top">

### Device health and tweaks

Drives, memory, start-up, battery and temperatures, with one score. About 80 Windows settings, each explained and each with an undo.<br>
<img src="docs/images/health.png" alt="The Device health page with its score">

</td>
</tr>
</table>

VANTA also changes app icons, plays video wallpapers, calibrates screens and adds a panel of small tools. It works in English and Arabic. See [all features](docs/features.md).

VANTA records what it changes in Windows, and one button puts everything back. As installed, with the island showing the time, version 0.3.0 used 0.01% of one processor core and 21 MB of memory in a virtual machine ([measurements](docs/performance.md)).

## Install

Download `VANTA-Setup.exe` from the [latest release](https://github.com/abogzah559-wq/VANTA/releases/latest) and run it.

**Requirements:** 64-bit Windows 11, or Windows 10 version 2004 or later. There is no runtime to install. Frame rates, the processor's temperature and the microphone need an install for all users, which asks for an administrator once. See [install options](docs/install.md).

### "Windows protected your PC"

The setup file is not signed with a certificate that Windows trusts, so Windows SmartScreen shows a blue window with this title and calls the publisher unknown. To continue, choose **More info**, then **Run anyway**.

To check the file first, run this in the download folder and compare the result with the SHA-256 in the release notes:

```powershell
Get-FileHash .\VANTA-Setup.exe -Algorithm SHA256
```

## Compatibility

| System | Status |
|---|---|
| Windows 11 | Tested on a gaming PC, a laptop and a clean virtual machine |
| NVIDIA and Intel graphics | Tested: GeForce RTX 4070 SUPER, GeForce MX250, Intel UHD |
| Several screens | Tested with three |
| Windows 10 (2004 or later) | Not tested. VANTA is written for it, [without some parts](docs/compatibility.md#windows-10-and-windows-11) |
| HDR screens | Not tested on a real HDR screen |
| AMD graphics, ARM PCs | Not tested |

Details and known limits: [docs/compatibility.md](docs/compatibility.md).

## Privacy

VANTA has no account and no telemetry. It connects to GitHub for updates, to Open-Meteo for the weather, to Iconify for app icons, and to Discord if you connect it. You can turn each of these off. See [docs/privacy.md](docs/privacy.md).

## Build from source

You need Rust and the Visual Studio C++ Build Tools. The pinned Rust version installs itself.

```powershell
git clone https://github.com/abogzah559-wq/VANTA
cd VANTA
cargo xtask build      # the app and its helpers
cargo xtask package    # the installer
```

More: [setup](docs/setup.md), [contributing](CONTRIBUTING.md), [how it works](docs/how-it-works.md), [performance](docs/performance.md), [troubleshooting](docs/troubleshooting.md). Report bugs and ask questions in [Issues](https://github.com/abogzah559-wq/VANTA/issues).

## Licence

[MIT](LICENSE). VANTA started from [RIGStats](https://github.com/dvalfrid/rigstats) and includes code from [Muelle](https://github.com/crafter-station/Muelle) and [Lucent](https://github.com/Ayoub-Yone/Lucent). All credits are in [THIRD_PARTY.md](THIRD_PARTY.md).
