# Troubleshooting

## Start here

Open VANTA, right-click its tray icon and choose **Status**. It lists
everything that is wrong right now, most serious first, and has a **Collect
diagnostics** button that saves a ZIP with the log and the settings (no
personal files).

The log is `%APPDATA%\com.vanta.app\vanta-debug.log`.

## The overlay shows no frame rate

Frame rates come from the `vanta-fps` service, which the installer
registers.

- Check it exists: `sc query vanta-fps`. If it does not, run the installer
  again.
- Some games draw through a launcher or a second process for a few seconds
  after starting; the number appears once the game's own window is in
  front.
- Nothing is loaded into the game, so anti-cheat software is not involved.

## Processor temperature or power is empty

Those two readings need the PawnIO driver, which the installer offers as an
optional choice. Run the installer again and tick "Processor temperature
and power". Everything else works without it.

## Taskbar and glass looks are off

The taskbar engine only runs on Windows 11 builds it was tried on. On
another build the page says so and offers "Try on this Windows", which runs
them at your own risk.

If the page says the looks were stopped to protect Windows, Explorer closed
right after they loaded, twice in a row, and VANTA turned them off. This
usually follows a Windows update that changed the taskbar. Press "Try
again" once; if it stops again, leave those looks off and
[open an issue](https://github.com/abogzah559-wq/3zT-Rig/issues) with your
Windows build number (`winver`).

On Windows 10 these options are not shown at all.

## The taskbar disappeared or looks wrong

Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Esc</kbd>, find **Windows
Explorer** and choose **Restart**. If it keeps happening, turn the taskbar
looks off in Aesthetics, or use **Reset everything** in General.

## A shortcut does nothing

Another program holds the same key combination. VANTA says so in Status and
on the Shortcuts page; choose another combination there. The tools panel's
shortcut (<kbd>Alt</kbd>+<kbd>W</kbd>) is only taken while the panel is
turned on.

## Recording

- **No clip is saved**: instant replay has to be on (Capture page), and if
  it is set to games only, a game has to be in front.
- **The clip is shorter than the length I chose**: when the replay is
  kept in memory, it is limited by the memory you allow as well as by time.
  Raise the memory, lower the quality, or set "Where it is kept" to Drive
  or Automatic.
- **A rotated screen** cannot be recorded yet.
- **A recording was lost after a power cut**: an MP4 is finished when the
  recording stops.
- **Clips cannot be saved to Videos or Documents**: Windows' "Controlled
  folder access" is blocking the recorder. Either choose another folder, or
  run the installer again and tick "Save clips into protected folders".

## I want Windows back as it was

**General → Reset → Reset everything** undoes every tweak and every look VANTA
applied, back to how Windows was before VANTA first changed it. The
uninstaller offers the same before it removes the program.

## Report a problem

Open an [issue](https://github.com/abogzah559-wq/3zT-Rig/issues) with what
happened, your Windows build, and the diagnostics ZIP from Status.
