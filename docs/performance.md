# Performance

VANTA runs next to games, so what it costs is measured, not assumed. This
page says what it may cost, how that is measured, and what came out for the
current release.

## What it may cost

Every state has a budget. A change that goes over it is a bug.

| State | Processor, of one core | Wake-ups a second | Private memory |
|---|---|---|---|
| In the notification area, nothing else on | 0.1 % | 2 | 25 MB |
| The bar with the clock and the weather, nothing moving | 0.3 % | 5 | 45 MB |
| The overlay on | 0.5 % | 8 | 5 MB more |
| The settings window open, nothing moving | 0.3 % | - | 110 MB |
| Instant replay armed | 1 % | - | the replay's size and 60 MB |
| Microphone, Neural | 6 % | - | 40 MB, in Windows' audio engine |
| In a game, all of it but the recorder | 1.5 % | 60 | - |

VANTA starts in 400 ms at most, and its window shows in 250 ms.

## What came out

For 0.2.0, on a laptop with an i7-10510U (four cores, 2019) and Windows 11, on
mains power, three minutes each:

| State | Processor | Wake-ups a second | Private memory |
|---|---|---|---|
| In the notification area, nothing else on | 0.01 % | 1.9 | 10 MB |
| The same after the settings window was open | 0.00 % | 2.2 | 25 MB |
| The overlay on, its readings new every second | 0.14 % | 24 | 18 MB |
| The settings window open on the Overview, its charts moving | 0.35 % | 18 | 83 to 91 MB |

VANTA started in 32 to 49 ms (527 ms the first time, when nothing of it was in
memory yet), and its window showed 76 ms after the click, 65 ms the second
time.

A six-hour run of the recorder with a replay on the drive held 171 to 175 MB.

In a virtual machine with Windows 11, the bar with its clock and the weather
took 0.03 %, 5.3 wake-ups and 26 MB. There 0.3.0, as it is installed and with
the island showing the time, took 0.01 % and 21 MB over three minutes.

On a gaming PC with an i5-14400F, an RTX 4070 SUPER and three screens, two
minutes each, by its owner, with the build of a day before the release:

| State | Processor | Wake-ups a second | Private memory |
|---|---|---|---|
| In the notification area, nothing else on | 0.00 % | 1.2 | 29 MB |
| A bar on each screen, the clock and the weather | 0.15 % | 57 | 54 MB |
| The same and the overlay | 0.97 % | 50 | 55 MB |
| The settings window open on the Overview | 1.26 % | 33 | 102 MB |
| Instant replay armed, 60 pictures a second | 5.24 % | 377 | 215 MB |
| Microphone, Neural, in Windows' audio engine | 11.5 and 28 % | - | 21 MB |
| Microphone, Lightweight, the same | 14.7 % | - | 9 MB |

In a game held at 120 frames a second the overlay left the
rate at 120 and the way its frames reach the screen as it was; the bar's part
was 0.6 %. With the stand-in below, recording 2560x1440 at 60 pictures a
second took it from 119.8 to 112.8 frames, 5.8 %, with no picture lost.

What is over its budget:

- **The overlay's wake-ups**, 24 for 8. A temperature is asked of the graphics
  card's driver, which waits several times for its answer, and the plate is
  drawn by the processor, which leaves the card to the game. They are short:
  all of them together are the 0.14 %.
- **The settings window with its charts moving**, 0.35 % for 0.3 %, and the
  wake-ups after it was open, 2.2 for 2.
- **On the PC**: the wake-ups of three bars, the overlay's and the settings
  window's part of the processor, the armed replay and the microphone. The
  replay's 5.24 % of one core is 0.33 % of that processor: each of the 60
  pictures a second goes through the card's encoder, which takes the
  processor just under a millisecond. The microphone's figures are of all that
  runs in Windows' audio engine, where another program's effects ran too.

## How it is measured

- The release build as the installer puts it, each state for some minutes.
- The processor's part comes from each process' own time over the whole
  stretch, not from peaks that were looked at now and then. It is of one
  core.
- Memory is private bytes: what only VANTA has.
- A wake-up is a change of thread. It is what disturbs a game even where the
  processor's part looks small.
- For the cost in a game there is a stand-in that draws the same picture
  with the same work in every frame (`cargo xtask present --fps 120`). VANTA
  is off, on, off, on over it, and the frames are Windows' own count.

A fair run: nothing is built, tested or opened meanwhile; a run that was
disturbed is thrown away, not averaged in; figures of two PCs are not
compared.

## Why it costs little

- **It wakes on events.** Windows says when a window opens, a drive is
  plugged in or the volume changes; VANTA does not go and look. The few
  timers there are, each with its reason, are in [timers.md](timers.md).
- **What nobody sees does not run.** A plate that is hidden, a page that is
  closed and a widget that is off take no readings and draw nothing.
- **Movement is Windows' own.** A moving thing is handed to the compositor
  once; VANTA sleeps while it moves.
- **The recorder is a program of its own**, there only while something is
  recorded or a replay is armed. The graphics card's encoder does the work,
  and a frame that shows nothing new is not encoded again.

## Measuring it yourself

`cargo xtask measure` weighs every process of VANTA and prints a summary. It
first waits until the PC has had no input for 10 minutes and nothing fills a
screen, and stops at the first input; `--no-guard` skips both.

```powershell
cargo xtask measure --minutes 10 --label my-run
```

`cargo xtask soak app --hours 12` uses VANTA for a night and weighs it after
each round, to see whether anything grows.
