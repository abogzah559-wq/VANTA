# How it works

A short overview of what VANTA does to Windows, and what antivirus software may
notice. For the code, see [architecture.md](architecture.md).

## The main parts

- **The bar is VANTA's own window.** VANTA hides the Windows taskbar through
  Windows' own functions and loads nothing into Explorer. One experimental
  option does style the Windows taskbar from inside Explorer. It is off by
  default, and its page says what it does.
- **The microphone effect runs in the Windows audio engine**, like the effects
  that come with sound cards. Windows loads an effect that Microsoft has not
  signed only when a setting of its audio engine allows it
  (`DisableProtectedAudioDG`). When you turn the microphone on, VANTA asks for
  an administrator once, changes that setting and checks that sound comes
  through. If no sound comes through, it puts everything back. Turning the
  microphone off also puts everything back.
- **The driver is optional.** Only the processor's temperature and power need
  it.
- **Nothing is loaded into a game.** Capture and the overlay work from outside.
  The source code contains an experiment that captures a game from inside it.
  It is not part of the releases, because anti-cheat software may take it for
  something else.
- **Administrator rights are requested each time.** A second copy of VANTA does
  the work, and it accepts only a fixed set of tasks. The app itself never runs
  as administrator.

## What antivirus software may notice

Security software looks for some of the things VANTA does. This is the list:

| What | Why | When |
|---|---|---|
| `vanta-fps.exe`, a Windows service | Reads the graphics events that Windows publishes (ETW) for the frame rate, and the processor's temperature and power if you chose the driver | It sleeps unless a reading is needed |
| `vanta_apo.dll`, loaded by the Windows audio engine | Processes the microphone | While microphone processing is on |
| `vanta_shell.dll`, loaded into Explorer and the Windows shell | Styles the Windows taskbar, Start menu and quick settings | Only with the experimental option |
| PawnIO, a signed driver from another project | Reads the processor's temperature and power | Only if you choose it |
| Keyboard and mouse input | See below | See below |

### Keyboard and mouse

- Normal shortcuts are registered with Windows, so VANTA does not see your other
  keys.
- If a shortcut is a single key such as Right Ctrl, or a side button of the
  mouse, VANTA listens for it through Windows' raw input. This also works in
  games.
- A mouse hook is active only while an option needs it, such as a double click
  on the desktop, and not while a full-screen game is in front. Window snapping
  uses one only while you drag a window.
- While you record a shortcut or pick a colour from the screen, VANTA reads the
  keyboard and mouse until you finish.
- If you choose to show keys or clicks in a recording, VANTA follows them only
  while it records a screen, never in a game. They are not saved anywhere except
  in the picture.
