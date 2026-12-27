# The health score

Device health shows one number, 0 to 100, over its cards. It is made of
what the cards read, on this computer and nowhere else.

**score = 100 − the points of everything found, and never under 0.**

Nothing adds points. What the computer does not have (a battery), or does
not say (a drive that gives no health), takes nothing off. The code is
`crates/vanta-health/src/score.rs`; a test holds this table to it.

| What is found | Points | When |
|---|---|---|
| A drive to replace soon | 50 | each drive whose verdict is "Replace soon": it warns that it is failing, its spare space is nearly used up, or it has used its rated life |
| A drive that predicts it will fail | 50 | Windows logged it in the last 30 days (disk event 52) |
| Hardware errors not corrected | 30 | Windows logged one or more in the last 30 days (WHEA) |
| A drive to watch | 20 | each drive whose verdict is "Watch" |
| A battery that lost 40 % or more | 20 | of what it held new; the most worn one, when there are two |
| Drive errors | 15 | Windows logged bad blocks, controller errors or file system damage in the last 30 days |
| Slowed for heat | 15 | the processor, the graphics card or a thermal zone was slowed for heat in the last minute, while the page was open |
| Devices that do not work | 5 each, 15 at most | Device Manager marks them with a problem; a device you disabled does not count |
| A battery that lost 20 % or more | 10 | and under 40 % |
| A volume nearly full | 10 | each volume with under a tenth free, where Explorer's bar turns red |
| Memory nearly full | 10 | 90 % or more in use |
| Hardware errors corrected | 10 | Windows logged one or more in the last 30 days (WHEA) |
| Programs that slow the sign-in | 2 each, 10 at most | those on, with a high impact |
| Drive retries | 5 | Windows logged reads or writes tried again, resets or lesser errors in the last 30 days |
| Updates waiting | 5 | one or more, optional ones not counted |
| A restart waiting | 5 | Windows Update or Windows' servicing waits for one; files other programs left do not count |

The three that took the most are named beside the number; each leads to
its card.

| Score | Says |
|---|---|
| 80 to 100 | Good |
| 50 to 79 | Needs a look |
| 0 to 49 | Needs care |

The weekly check (off until you turn it on) reads the drives' health and
the errors Windows logged, and nothing else. It says something only when a
real problem is found: one that takes 30 points or more, which only those
two can.
