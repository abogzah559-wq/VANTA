# Performance

VANTA runs next to games, so what it costs is measured, not assumed. This
page says how, and gives the numbers for the current release.

## What is measured

The installed release build, in four states, ten minutes each:

1. **Tray only**: VANTA running, overlay off, instant replay off.
2. **Overlay on**: the overlay shown on the desktop.
3. **Instant replay at the desktop**: replay on, set to games only, no game
   running (it should cost nothing).
4. **In a full-screen game**: overlay and instant replay on, with a
   stand-in game in front.

For each VANTA process, and for Explorer (the shell engine lives there):

- CPU, as a percentage of one core, from the process's own CPU time over
  the whole stretch (not sampled peaks);
- private memory;
- bytes written to disk;
- GPU use;
- wake-ups per second (context switches of its threads), which is what
  disturbs a game even when CPU use looks small.

The stand-in game is a small program that draws full screen as fast as it
can with a load that keeps the graphics card at 100%, and logs every frame
time. It is run once alone and once with VANTA, which gives the average
frame rate, the 1% low and the longest frame for both.

## Rules for a fair run

- Nothing is built, tested or opened while a run is in progress.
- The settings file is put back byte for byte at the end.
- A run that was disturbed is thrown away and repeated, not averaged in.
- Numbers are only compared between runs with the same game load.

## Results

One PC: Core i5-14400F, RTX 4070 SUPER, 16 GB, 2560x1440, Windows 11.

| State | VANTA CPU | Private memory | Wake-ups / s |
|---|---|---|---|
| 1. Tray only | 1.34% | 380 MB | 221 |
| 2. Overlay on | 1.56% | 387 MB | 167 |
| 3. Instant replay at the desktop | 1.13% | 381 MB | 139 |
| 4. In a full-screen game | 1.17% | 407 MB | 155 |

CPU is a percentage of one core (this processor has 16 threads).

In state 4 the recorder (`vanta-capture`) is a process of its own: 6.0% of
one core, 208 MB, 36.5% of the graphics card's video encoder, and 13.8 MB/s
written for a 20-minute replay of a picture that changes completely every
frame (a real game writes about a fifth of that; a replay short enough to
fit in memory writes nothing). The frame-rate service used 0.18% and
Explorer, with the shell engine in it, 0.02%.

| Stand-in game | Average | 1% low | Longest frame |
|---|---|---|---|
| Alone | 207.9 fps | 172.3 fps | - |
| With the overlay and a 20-minute replay | 189.0 fps | 153.8 fps | 11.2 ms |

That is 9.1% fewer frames with the graphics card already at 100%.

## What the numbers mean

- **At the desktop VANTA is asleep.** It draws when Windows announces
  something and takes readings only while something shows them.
- **Instant replay at the desktop costs nothing** when set to games only:
  nothing is captured and nothing is written.
- **In a game, the cost is the encoder's.** Recording on the graphics card
  takes a share of a card that is already at 100%; that is the frame-rate
  difference. A card with headroom shows less.
- The test PC's drive stops taking writes for a moment every few minutes,
  with VANTA stopped as well. The stand-in game normally logs every second
  from its drawing thread, so it waits for the drive then; the frame
  figures above are from a run without that log, where no frame took more
  than 25 ms.

## Measuring it yourself

`tools\measure-resources.ps1` samples every VANTA process with Windows'
performance counters and prints a summary:

```powershell
pwsh -File tools\measure-resources.ps1 -Minutes 10 -Label my-run
```
