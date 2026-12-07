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
(https://pawnio.eu), which the installer offers as an optional choice and
installs with PawnIO's own, unmodified setup. Two signed modules from
PawnIO.Modules (https://github.com/namazso/PawnIO.Modules, `IntelMSR.bin`
and `AMDFamily17.bin`, LGPL-2.1-or-later) are used unmodified; they can be
replaced with any compatible build.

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

## Meteocons

The weather pictures in `src-egui/assets/weather/` are Meteocons by Bas
Milius (https://github.com/basmilius/weather-icons), under the MIT licence.

## opentaskbar

The dock (`src-egui/src/bin/dock.rs`) follows the idea of opentaskbar (MIT).
No code was taken from it.
## Lucent

Parts of VANTA's widgets panel are adapted from Lucent
(https://github.com/Ayoub-Yone/Lucent): listing and ejecting removable
drives (`src-egui/src/widgets/usb.rs`), reading and switching virtual
desktops (`src-egui/src/widgets/desktops.rs`) and dragging files out of the
shelf (`src-egui/src/widgets/shelf.rs`). The choice of the panel's pieces
follows Lucent's widgets; their interface and the rest of their code are
VANTA's own.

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