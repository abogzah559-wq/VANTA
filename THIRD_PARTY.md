# Third-party notices

VANTA is written for this project. Where code, data or an idea came from
somewhere else, it is named here with its licence. The licences of the Rust
libraries VANTA is built with are collected by `cargo xtask notices` into
`THIRD-PARTY-NOTICES.txt`, which ships with the app.

## RIGStats

VANTA started from RIGStats 1.54.0 (https://github.com/dvalfrid/rigstats)
by Daniel Valfridsson, under the MIT licence. Its copyright line is kept in
[LICENSE](LICENSE).

## PawnIO

The processor's temperature and power are read through the PawnIO driver
(https://pawnio.eu), an optional component that is off until it is chosen,
in the installer or in the settings, and is installed with PawnIO's own,
unmodified setup. Two signed modules from PawnIO.Modules
(https://github.com/namazso/PawnIO.Modules, `IntelMSR.bin`
and `AMDFamily17.bin`, LGPL-2.1-or-later) are used unmodified,
inside `vanta-fps.exe`; they can be replaced with any compatible build.

## Iconify

The icon library in Apps searches the open icon collections published by
Iconify (https://iconify.design) and fetches an icon's shape from Iconify's
public API when it is shown. Only collections under MIT, Apache-2.0, CC0-1.0
or ISC are offered. The list of their icons' names ships with the app
(`assets/icon-names.zip`); each icon stays under its collection's licence.

## Open-Meteo and GeoNames

The weather piece uses weather data by Open-Meteo.com
(https://open-meteo.com/), licensed under CC BY 4.0, for a city found
through Open-Meteo's search, whose location data is based on GeoNames
(https://www.geonames.org, CC BY 4.0).

## PresentMon

How a program's frames reach the screen (its present mode,
`crates/vanta-fps/src/modes.rs`) is told from Windows' graphics events by
PresentMon's rules (https://github.com/GameTechDev/PresentMon), reduced
to what the mode needs and written again; its event identifiers and field
names are Windows'. PresentMon is under the MIT licence:

    Copyright (C) 2017-2024 Intel Corporation
    Copyright (c) 2025 NVIDIA CORPORATION & AFFILIATES

    Permission is hereby granted, free of charge, to any person obtaining a
    copy of this software and associated documentation files (the
    "Software"), to deal in the Software without restriction, including
    without limitation the rights to use, copy, modify, merge, publish,
    distribute, sublicense, and/or sell copies of the Software, and to
    permit persons to whom the Software is furnished to do so, subject to
    the following conditions:

    The above copyright notice and this permission notice shall be included
    in all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
    OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
    MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
    IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
    CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
    TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
    SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Lucent

Parts of VANTA's widgets panel are adapted from Lucent
(https://github.com/Ayoub-Yone/Lucent): listing and ejecting removable
drives (`apps/vanta/src/widgets/usb.rs`), reading and switching virtual
desktops (`apps/vanta/src/widgets/desktops.rs`) and dragging files out of the
shelf (`apps/vanta/src/widgets/shelf.rs`). The choice of the panel's pieces
follows Lucent's widgets; their interface and the rest of their code are
VANTA's own. The floating bar's corner, never rounder than half the bar's
depth (`apps/vanta/src/home/bar_layout.rs`), follows Lucent's dock
(`src/components/DockContainer.tsx`); no code was taken from it. The
clock's Analog mini face (`apps/vanta/src/home/clock_face.rs`) follows
Lucent's world clock dial (`src/widgets/UtilityWidgets.tsx`): the hands'
lengths and widths, the accent dot, the dial dark by night; no code was
taken from it.

The island's sound controls (`04` S4, `crates/vanta-shell/src/audio.rs`) are
adapted from Lucent 2.1.5's `src-tauri/src/win32/audio.rs` and
`microphone.rs`: the default output's and input's volume and mute through
`IAudioEndpointVolume` and its callback, the devices and the default one
through `IMMNotificationClient` and `IPolicyConfig`, and each app's volume
through `IAudioSessionManager2`. The thread that keeps them, its events and
its tests are VANTA's own.

```
MIT License

Copyright (c) 2026 Ayoub-Yone

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
## Muelle

The UI toolkit's device and window host (`crates/vanta-ui`: `device.rs`,
`surface.rs`, `window.rs`, `ui.rs`) is adapted from Muelle 0.1.34
(https://github.com/crafter-station/Muelle), `apps/dock/src/gfx.rs` and
`apps/dock/src/app/lifecycle.rs`: making the Direct3D, Direct2D and
composition graphics devices, drawing a composition surface with Direct2D,
and hosting a visual tree in a window without a redirection bitmap. How a
window asks Windows to give glass what is behind it (`window.rs`,
`DWMWA_USE_HOSTBACKDROPBRUSH`) follows `apps/dock/src/gfx/backdrop.rs`. The
recovery from a lost device, the DPI handling, the message loop and the
glass materials (`glass.rs`, `effects.rs`) are VANTA's own.

Hiding the Windows taskbar and giving it back (`crates/vanta-shell`:
`taskbar.rs`, `appbar.rs`) is ported from Muelle 0.1.34's
`crates/muelle-shell/src/taskbar.rs` and `appbar.rs`; the user's auto-hide
setting is kept in VANTA's change ledger instead of Muelle's own file.

Tracking the open windows and the apps they belong to (`crates/vanta-shell`:
`tracker.rs`, `taskband.rs`, `browser_profiles.rs`, `control_panel.rs`,
`command_line.rs`, `attention.rs`, and the part of `pins.rs` that tells a
web app from its browser) is ported from Muelle 0.1.34's files of the same
names in `crates/muelle-shell/src/` (and `crates/muelle-core/src/attention.rs`),
with their tests. The model the bar keeps of them, and the events that keep
it (`tasks.rs`), follow how Muelle's dock uses them
(`apps/dock/src/app/events.rs`, `lifecycle.rs`, `overlays.rs`).

Reading the user's Windows taskbar pins and keeping shortcuts dropped on the
bar (`crates/vanta-shell/src/pins.rs`, the rest of the file) is ported from
Muelle 0.1.34's `crates/muelle-shell/src/pins.rs`; starting apps and bringing
their windows forward (`launcher.rs`: `open`, `front_to_back`, `activate`,
`minimize`, `allow_foreground`) from the same parts of its `launcher.rs`,
with their tests; the bar's drop target (`apps/vanta/src/home/bar_drop.rs`)
from `apps/dock/src/drop.rs`. The order of the bar's apps
(`crates/vanta-shell/src/order.rs`) and the buttons (`bar_apps.rs`) are
VANTA's own.

The bar's icons (`crates/vanta-shell/src/icons.rs`) and their cache on disk
(`icon_cache.rs`) are ported from Muelle 0.1.34's
`crates/muelle-shell/src/icons.rs` and `icon_cache.rs`, with their tests;
the decoding of logo files (`imagery.rs`) from the decoding part of its
`imagery.rs`, with its test. What VANTA adds there (the blank-page check,
the larger sizes, the logos of packages Start does not list) and the looks
the bar draws (`apps/vanta/src/home/bar_looks.rs`) are VANTA's own.

The windows' live pictures (`crates/vanta-shell/src/thumbnails.rs`), peek
(`peek.rs`) and jump lists (`jumplist.rs`) are ported from Muelle 0.1.34's
`apps/dock/src/thumbnails.rs`, `apps/dock/src/multi_window_view/peek.rs`
and `crates/muelle-shell/src/jumplist.rs`, with their tests. The previews
over an app's button (`apps/vanta/src/home/bar_previews.rs`) are ported from
`apps/dock/src/multi_window_view.rs`: the cards and their size, the pages,
the way from the button to the cards that keeps them open. The plate that
travels from app to app and the app's menu (`bar_menu.rs`) are VANTA's own.

The bar's system area reads Windows' hidden notification area
(`crates/vanta-shell/src/tray.rs` and `tray/`), ported from Muelle 0.1.34's
`apps/dock/src/tray.rs` and `tray/`, with their tests. The network, volume,
battery, input language and taskbar settings (`status.rs`) are ported from
the parts of its `crates/muelle-shell/src/status.rs`, `system.rs` and
`keyboard.rs` the bar uses. The registry watch (`watch.rs`) is ported from
its `watch.rs`. The notifications' count (`notifications.rs`) follows its
`app_badges.rs`. Opening Windows' panels (`flyouts.rs`: the keys, Start
through the taskbar, keeping the hidden icons' flyout under its button, and
hanging it from the foot of a bar at the screen's top, giving the focus
back) is ported from its
`crates/muelle-shell/src/launcher.rs`. The taskbar's own buttons in the
notification area, keeping the input flyout at the bar, and the buttons the
bar draws
(`apps/vanta/src/home/bar_system.rs`) are VANTA's own.

Magnifying the bar's apps under the pointer
(`apps/vanta/src/home/bar_magnify.rs`) is ported from Muelle 0.1.34's
`crates/muelle-core/src/magnify.rs`: the falloff and its integral, the
reach, the largest scale and the spring, with its tests; its running in
composition expressions is VANTA's own. The bar's hiding (`bar_hide.rs`) follows its
`apps/dock/src/app/visibility.rs` and `edge_watch.rs`: the fast spring, the
edge left to bring it back, and intelligent hiding from the window in front.
The other parts of the bar's look (`bar_parts.rs`, `bar_preview.rs`,
`crates/vanta-core/src/bar_look.rs`) are VANTA's own.

The bar's motion (`04` S1.9): the hops (`apps/vanta/src/home/bar_motion.rs`)
follow Muelle 0.1.34's `crates/muelle-core/src/bounce.rs` and
`apps/dock/src/app/feedback.rs` (the hop's curve, height and counts); the
minimise effect (`apps/vanta/src/home/bar_flight.rs`) is ported from its
`apps/dock/src/flight.rs` and `apps/dock/src/flight/sharp.rs`, the genie's
geometry (`crates/vanta-core/src/genie.rs`) from
`crates/muelle-core/src/genie.rs`, with its tests, the screen copy
(`crates/vanta-shell/src/screen.rs`) from `crates/muelle-shell/src/screen.rs`,
and turning a window's transitions off (`tasks.rs`) from its
`set_window_transitions`. Windows 11's own way (the shrinking copy, the
press, the attention plate) is VANTA's own, measured from Windows.

The bar out of the way of a window filling its screen (`04` S1.10,
`apps/vanta/src/home/bar_full.rs`) follows Muelle 0.1.34's
`apps/dock/src/app/visibility.rs` (`update_fullscreen`, its AppBar notice),
with the tracker's `foreground_is_fullscreen` ported above.

The bar following what Windows changes under it (`04` S1.11,
`apps/vanta/src/home/bar.rs`) follows Muelle 0.1.34's
`apps/dock/src/app/events.rs` and `lifecycle.rs` (`TaskbarCreated`, waking
and display changes; `request_taskbar`, its waits and tries).

The island's Now playing page (`04` S4) reads Windows' media sessions
through `crates/vanta-shell/src/media.rs` and `media/selection.rs`, ported
from Muelle 0.1.34's `apps/dock/src/media.rs` and `media/selection.rs`, with
their tests; an app's name from its Start entry (`names.rs`) from its
`crates/muelle-shell/src/names.rs`. The page itself is VANTA's own. The
Devices page's accessories and their batteries
(`crates/vanta-shell/src/accessories.rs`) are ported from Muelle 0.1.34's
`crates/muelle-shell/src/accessories.rs` and
`apps/dock/src/accessories/worker.rs`, with the model's tests; the watchers
run on a thread of VANTA's process instead of a worker process, and
Windows' battery property is the only source.

```
MIT License

Copyright (c) 2026 Muelle contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## DeepFilterNet and nnnoiseless

The microphone's two noise models. "Neural" is DeepFilterNet 3 by Hendrik
Schröter and others (https://github.com/Rikorose/DeepFilterNet), whose code
and weights are dual-licensed under the MIT licence and the Apache Licence
2.0. Its three nets are kept unmodified in `crates/vanta-denoise/model/`,
where it is said which file they are from; what is around them
(`crates/vanta-denoise/src/deepfilter.rs`, `bands.rs`, `spectrum.rs`) was
written after its runtime, libDF. The nets are worked by `tract`
(https://github.com/sonos/tract, MIT or Apache-2.0), one of the Rust
libraries. "Lightweight" is RNNoise as nnnoiseless by Joe Neeman carries it
(https://github.com/jneem/nnnoiseless, BSD-3-Clause). It is kept in
`third_party/nnnoiseless/` with its licence (`COPYING`); its README says what
was changed. DeepFilterNet is under the MIT licence:

    Copyright (c) 2021 Hendrik Schröter

    Permission is hereby granted, free of charge, to any person obtaining a
    copy of this software and associated documentation files (the
    "Software"), to deal in the Software without restriction, including
    without limitation the rights to use, copy, modify, merge, publish,
    distribute, sublicense, and/or sell copies of the Software, and to
    permit persons to whom the Software is furnished to do so, subject to
    the following conditions:

    The above copyright notice and this permission notice shall be included
    in all copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
    OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
    MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
    IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
    CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
    TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
    SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The sounds its tests listen to are in the public domain
(`crates/vanta-denoise/tests/sounds/README.md`).

## Lucide

The UI toolkit's icons are Lucide 1.90.0 (https://lucide.dev,
https://github.com/lucide-icons/lucide), under the ISC licence; some of
Lucide's icons derive from Feather (https://github.com/feathericons/feather)
by Cole Bemis, under the MIT licence. The 61 icons VANTA uses are kept
unmodified as SVG files in `crates/vanta-ui/icons/lucide/`, with Lucide's
licence file beside them; their path data is built into the programs, and
the notices the installer ships carry the licence
(`build/notices/icons.txt`).

## Inter, IBM Plex Sans Arabic and JetBrains Mono

The UI toolkit bundles three fonts in `crates/vanta-ui/fonts/`, unmodified,
and loads them from memory without installing them into Windows: Inter 4.1
(https://github.com/rsms/inter, `InterVariable.ttf`), IBM Plex Sans Arabic
1.1.0 (https://github.com/IBM/plex, Regular, Medium, SemiBold and Bold;
Reserved Font Name "Plex") and JetBrains Mono 2.304
(https://github.com/JetBrains/JetBrainsMono, `JetBrainsMono[wght].ttf`).
All three are under the SIL Open Font License 1.1. Each font's copyright
line and licence text are next to it, and in the notices the installer
ships (`build/notices/fonts.txt`).
