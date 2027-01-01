# Troubleshooting

## Start here

Open VANTA and go to **General → Diagnostics**. **Export report** saves a
ZIP with the logs, the settings and what this Windows offers (no personal
files; your name and the PC's are taken out).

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

## The overlay hides while I play

A game can be set to **Low-impact**: the overlay then hides while the game
holds the mouse (hides the pointer or keeps it inside its window), so it
can never slow the game down. Press the overlay's shortcut (Alt+E unless
you changed it) to see it for 3 seconds. VANTA's overlay check chooses
Low-impact for a game when the overlay over it would change how its
frames reach the screen; a choice you make for a game is kept.

## Processor temperature or power is empty

Those two readings need the PawnIO driver. Turn on "Processor temperature
and power" in the settings, General, Optional components: it installs the
driver when it is not there. The `vanta-fps` service reads it, so check that
it runs, as above. Everything else works without it.

## The taskbar disappeared or looks wrong

Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>: it hides
everything VANTA shows and gives Windows' taskbar back, also when VANTA
itself does not answer. Then turn the VANTA bar off in Aesthetics, Taskbar.

If Windows' own taskbar is the one that is wrong, press
<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Esc</kbd>, find **Windows Explorer**
and choose **Restart**.

## Explorer styling is off or was stopped

"Experimental Explorer styling" (Aesthetics, Advanced) runs only on the
Windows 11 builds it was tried on; on another one the page says so.

If the page says that it was stopped to protect Windows, Explorer closed
right after it was loaded, twice in a row, and VANTA turned it off. This
usually follows a Windows update. Choose the looks again once; if it stops
again, leave them off and
[open an issue](https://github.com/abogzah559-wq/VANTA/issues) with your
Windows build number (`winver`).

## The microphone

- **Apps hear it raw**: a driver's update, or Windows' own switch for audio
  enhancements, took VANTA off the microphone. The Microphone page says so
  and has a **Repair** button.
- **It did not turn on**: VANTA listens for a moment whether the sound comes
  through, and puts everything back if it does not. The page says why, for
  example that another app has the microphone for itself.
- **My voice is cut or sounds like metal**: choose the Neural engine under
  Noise suppression, or lower its strength. "Record and compare" lets you
  hear what the others hear.
- **The others hear me late**: Classic is the fastest engine, Neural the
  slowest. The page says how late your voice is.
- **An app hears the microphone directly**: a program that takes the
  microphone for itself alone goes past Windows' effects, VANTA's too.

## A shortcut does nothing

Another program holds the same key combination. VANTA says so on the
Shortcuts page; choose another combination there. The widgets panel's
shortcut (<kbd>Alt</kbd>+<kbd>W</kbd>) is only taken while the panel is
turned on.

## Recording

- **No clip is saved**: instant replay has to be on (Capture page), and if
  it is set to games only, a game has to be in front.
- **The clip is shorter than the length I chose**: when the replay is
  kept in memory, it is limited by the memory you allow as well as by time.
  Raise the memory, lower the quality, or set "Where it is kept" to Drive
  or Automatic.
- **"The video isn't right"**: every file is opened again once it is saved.
  One that Windows can't show whole, that is longer than you chose, or whose
  picture is black is said to be so. "Copy report" puts what was found on
  the clipboard. If "Codec" on the Capture page is HEVC or AV1, try H.264.
- **A recording ended in a crash or a power cut**: open VANTA again. It
  finishes the file when it starts and tells you.
- **Clips cannot be saved to Videos or Documents**: Windows' "Controlled
  folder access" may be blocking the recorder. Choose another folder, or
  allow `vanta-capture.exe` in Windows Security, Ransomware protection.

## I want Windows back as it was

**General → Reset → Reset everything** undoes every tweak and every look VANTA
applied, back to how Windows was before VANTA first changed it. The
uninstaller offers the same before it removes the program.

## Report a problem

Open an [issue](https://github.com/abogzah559-wq/VANTA/issues) with what
happened, your Windows build, and the report's ZIP from Diagnostics.
