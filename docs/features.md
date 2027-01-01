# Features

Everything VANTA does, by area. What is missing on Windows 10 is in
[compatibility.md](compatibility.md).

Two rules apply to all of it:

- **Nothing runs unless it is needed.** A feature that is off, or that nobody
  sees, does no work.
- **Everything can be undone.** VANTA records what it changes in Windows, with
  the value that was there before. One button puts all of it back.

## The VANTA bar

A taskbar that replaces the Windows one: your pins, open apps with live
previews and jump lists, tray icons, network, sound, battery, input language
and notifications. By default it looks and moves like the Windows 11 taskbar.
You can then change:

- **Place**: bottom or top, docked or floating, in one piece or split into
  islands. Drag the parts to where you want them.
- **Look**: glass, colour, corners, app names, running marks and icon size.
  Icons can grow under the pointer.
- **Motion**: how a window goes into its button when you minimise it.
- **Clock**: seven faces, Gregorian or Hijri dates, and world clocks.
- **Weather**: the current weather and the forecast. It is off until you turn
  it on.

If VANTA closes without giving the Windows taskbar back, a small second program
does it. You can also press
<kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>.

## The island

A small panel that hangs from the top edge of the main screen. It works with or
without the performance overlay.

At rest it is a slim glass pill that shows:

- the time;
- a small cover and moving bars while music plays;
- the people and the timer of your Discord call.

Open it to see two pages:

- **Music**: cover, title, artist, previous, play or pause, next, and a seek
  bar.
- **Discord**: the people in your voice channel, a green ring around whoever is
  speaking, the call timer, and buttons to mute, deafen and leave.

A direct message from Discord drops down from the island.

The Discord page needs a Discord application of your own. The app has a guide
that shows how to make one.

## Game overlay

A small plate that clicks pass through, with the readings you choose: FPS,
1% low, frame time, processor, graphics card, memory, temperatures, power and
network. Frame rates come from Windows' own graphics events. Nothing is loaded
into the game.

**Alerts** show a quiet card when a temperature or a load stays over your limit.

## Capture

| Action | Default shortcut |
|---|---|
| Save the instant replay | <kbd>Alt</kbd>+<kbd>F10</kbd> |
| Start or stop a recording | <kbd>Alt</kbd>+<kbd>F9</kbd> |
| Take a screenshot | <kbd>Alt</kbd>+<kbd>F1</kbd> |
| Open the capture panel | <kbd>Alt</kbd>+<kbd>X</kbd> |
| Open the gallery | <kbd>Alt</kbd>+<kbd>Z</kbd> |

- **Instant replay** keeps the last seconds or minutes, in memory or on a drive
  you choose.
- **Recordings** can be paused, marked at a moment, and continued in a new file
  after a set number of minutes. If a crash or a power cut interrupts a
  recording, VANTA finishes the file at the next start.
- **Screenshots** of the screen, a window or an area you draw, HDR included.
- **Formats**: H.264, HEVC or AV1 on the graphics card, in MP4 or MKV.
- **Sound**: the PC and the microphone can each have a separate track.
- **Gallery**: a player that can cut a clip.
- Every clip and recording is checked after it is saved. A notice says if
  something is wrong with it.

## Microphone

Apps that record hear your microphone through VANTA. There is no virtual device
to choose. VANTA removes noise, keyboard clicks and hum, and adds a gate, an
eight-band equaliser, a compressor, a de-esser and a limiter.

Choose a profile, or open the studio to set every part yourself, with meters.
"Hear yourself" plays what the others hear.

There are three noise engines:

| Engine | Best for | Delay |
|---|---|---|
| Neural (DeepFilterNet 3) | The clearest voice | 42 ms |
| Lightweight (RNNoise) | Slow PCs | 12 ms |
| Classic (no model) | The least delay | 8 ms |

The Microphone page shows the delay on your PC. All processing stays on your PC.

## Look

- **App icons**: change the icon of an app on the desktop, in the Start menu and
  on the bar. Use one of about 69,000 open icons or your own picture, or let
  VANTA suggest a shape for every app at once.
- **Wallpaper**: pictures, a slideshow or a video, paused while you play.
- **Widgets panel** (<kbd>Alt</kbd>+<kbd>W</kbd>): search with a calculator,
  calendar, prayer times, world clocks, a focus timer, clipboard history,
  notes, a shelf for files, screen time and more. Each has its own switch.
- **Windows**: corners, borders, title bars, accent colour and dark mode in one
  place.

## Your PC

- **Tweaks**: about 80 well-known Windows settings. Each one says what it does
  and how risky it is.
- **Device health**: drives, clean-up, memory, start-up, battery, temperatures,
  drivers and network, with a score that says what to look at first. See how
  [the score](health-score.md) is made.
- **Screen**: brightness and contrast on the monitor itself, and a guided
  calibration for each screen.

## Language and size

English and Arabic, with a right-to-left layout for Arabic. Light or dark. The
interface size goes from 85% to 150%.
