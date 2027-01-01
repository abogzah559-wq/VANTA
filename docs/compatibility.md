# Compatibility

What works on each version of Windows, what was tested, and the known limits.

## Windows 10 and Windows 11

VANTA needs 64-bit Windows 11, or Windows 10 version 2004 or later.

| Feature | Windows 11 | Windows 10 |
|---|---|---|
| VANTA bar, clock, weather | Yes | Yes, without the tray icons, the input language and the Show desktop button |
| Overlay, island, alerts | Yes | Yes |
| Capture | Yes | Yes. Windows draws a yellow border around a captured window |
| Microphone | Yes | Yes |
| App icons, wallpaper | Yes | Yes |
| Widgets panel | Yes | Yes, without the tray icons |
| Tweaks | The ones for Windows 11 | The ones for Windows 10 |
| Window corners, borders, title bar material | Yes | No. Windows 10 does not have them |
| Styling the Windows taskbar and Start menu (experimental) | Only on the builds it was tested on | No |

The Windows 10 column describes how VANTA is written. Nobody has tested it on
Windows 10 yet.

## What was tested

| System | What was tested |
|---|---|
| Gaming PC: Windows 11, i5-14400F, RTX 4070 SUPER, three screens, USB microphone | One evening with 0.2.0: the overlay and the bar over a game, recording with NVENC, the microphone, three screens, two hours of opening its pages, and removal. The faults found were fixed for that release. The fixes were tested again only on the laptop and in the virtual machine |
| Laptop: Windows 11, i7-10510U, Intel UHD and GeForce MX250, 1920x1080 at 125% | Daily use during development, the automated tests, a six-hour recording run, and the laptop figures in [performance.md](performance.md) |
| Virtual machine: clean Windows 11 in Arabic, no graphics card, no internet | Install, every page in both languages, every tweak on and off, and removal. Also an upgrade from 0.1.0, high contrast, and an account without administrator rights |
| Windows 10 | **Not tested** |
| HDR screen | **Not tested.** HDR recording and HDR calibration were checked by their numbers only |
| AMD graphics, ARM PCs | **Not tested** |

After removal in the virtual machine, 2,104 places in Windows were compared with
their state before VANTA. None was different. The PawnIO driver stays if you
chose it, because it is a separate project and other programs may use it.

## Known limits

- **Exclusive mode.** A program that takes the microphone for itself (Windows
  calls this "exclusive mode") hears it without VANTA. Few programs do this.
- **Parts of the Windows taskbar.** The VANTA bar reads the tray icons, the
  input language and Show desktop from the Windows taskbar. A Windows update
  can change how they work. That part of the bar then hides, and the rest keeps
  working.
- **No graphics card.** Recording then runs on the processor and uses a large
  part of it.
- **Protected games.** A few games do not let Windows capture their window.
  VANTA captures the screen instead, with anything that covers the game.
- **Microphone delay.** Neural noise removal delays your voice by 42 ms, more
  than the other two engines. The Microphone page shows the delay on your PC.
