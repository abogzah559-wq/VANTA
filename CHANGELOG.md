# Changelog

## [0.3.1](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.3.1)

### New

* Right-click an app on the VANTA bar for Properties and End task, as on
  Windows' taskbar. End task also ends an app that does not answer.
* Every page lists your screens the same way: Windows' own number, the name,
  the size, and which one is the main screen.
* Aesthetics > Direction: the bar follows Windows, or runs from the left or
  from the right.
* The app buttons' outline has its own opacity.

### Fixed

* A new install speaks Windows' language. Choosing a language in VANTA no
  longer moves Start and the clock to the other side of the bar.
* The bar's "Clear" material is clear: no tint, no shade, no edge, in every
  layout.
* Tray icons "Side by side" shows every one of them and no arrow, also the
  icon of a program that runs as Windows itself.
* A window no longer flashes when it is minimised.
* An app's name no longer stays over its menu.
* In Arabic, a part of a whole ("12 / 32 GB"), a range and a path read from
  the left, as a size does.
* Deleting a recording that is gone already is no error, and a notice says
  when a file you open was moved or deleted.
* The overview counts an app's memory as Task Manager does.
* Tray icons come back within a second or so after Explorer starts again.
* The input language stays on the bar after Windows asks for permission.
* Game Mode and "shake to minimise" turned off and on again are no longer
  listed as changed.
* When the microphone does not start because of its effect, the page says so.

## [0.3.0](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.3.0)

### New

* The island stands by itself, with the game overlay on or off. At rest it is
  a slim glass pill at the top edge of the main screen: the time, the cover of
  the song that is playing, or the people and the timer of your Discord call.
  It can also hide while nothing happens.
* The island opens to two pages, Music and Discord. Choose which ones are on,
  their order and the one that opens first. While only the other one has
  something to show, that one opens.
* Music: cover, title, artist, previous, play or pause, next, and a seek bar
  with times. Long titles scroll.
* Discord: the people in your voice channel, a green ring around whoever is
  speaking, the call's timer, and Mute, Deafen and Leave. A direct message
  drops down from the island and goes again. You connect it with a Discord
  application of your own; the Island page has a short guide.
* The island has its own language, English or Arabic.
* Where the overlay is at the top middle too, its readings sit in the island's
  pill.

### Fixed

* Opened by the pointer, the island closes a moment after the pointer leaves,
  also after a click inside it.
* Seeking in a song no longer jumps back for a moment.
* A right click on VANTA's icon on the VANTA bar opens its menu at the icon.
  On an Arabic Windows it opened at the other end of the screen.

## [0.2.5](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.5)

### New

* Every tray icon stands beside the clock on the VANTA bar, small or large.
  "Behind an arrow" keeps Windows' way.
* The bar in the middle of the screen is an island as wide as what it holds,
  and clicks pass between the islands to what is behind them.
* Bar material "None": no glass and no tint, with an outline if you like.
  "Clear" is clear now.
* Magnify on hover has a strength and a number of neighbours, and the row no
  longer slides sideways under the pointer.
* The bar's Start button and its outline can be turned on or off.
* General > Motion: follow Windows, on or off. It starts on.
* Every clip and recording is opened and looked at after it is saved. A notice
  says what is wrong, with a report to copy.
* A notice says once which of VANTA's shortcuts another program has.

### Fixed

* A replay could be longer than asked for and play black. A graphics card's
  encoder that hands pictures over out of order, or without key frames, is
  replaced by another.
* A running app no longer gets a second button beside its pin.
* The arrow beside the clock opens the hidden icons, not the keyboard
  layouts. They open over the bar, and a second click closes them.
* A pinned app that is not running shows its name under the pointer.
* The input language stays on the bar after Windows asks for permission.
* A split bar at the screen's edge no longer shows a light line at its ends.
* A large settings window uses its width: up to three columns.
* The Overview keeps its last minute, and the Game card shows a dash when no
  game runs.
* The widgets panel has no empty Wi-Fi and Bluetooth card on a PC without
  them, and "Recent" in an app's menu is in VANTA's language.

### Removed

* Wallpaper Engine's library, and the kits, bar themes, overlay templates and
  themes that came with VANTA. Your own stay, and so does every control.
* The island's old pages. It has what is playing until its new pages come. The
  focus timer stays in the widgets panel.

## [0.2.4](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.4)

### Fixed

* VANTA's memory grows about half as much over a long day. Drawings of the
  settings window stayed behind each time it had been closed. In twelve hours
  with everything on, opening every page again and again, it now goes from 47
  to 50 MB; in 0.2.3 it went from 49 to 55.

## [0.2.3](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.3)

### Fixed

* The apps' icons beside the clock show on the VANTA bar where Windows runs
  from right to left, as in Arabic. In 0.2.0 to 0.2.2 none of them did.
* While its bar was on, VANTA kept something in memory for every window that
  opened on the computer, about 1 MB for each thousand of them.
* Where Windows runs from right to left, the card over VANTA's icon on
  Windows' own taskbar opens at the icon, not at the other end of the screen.

## [0.2.2](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.2)

### Fixed

* Quitting VANTA or turning its bar off with a menu open could end it with an
  error while a screen reader or another program that reads windows was
  running; it then started again by itself.

## [0.2.1](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.1)

### Fixed

* Edge, Chrome, Brave and Vivaldi have their own icon and name on the VANTA
  bar, and their shortcuts can be pinned by dropping them on it. In 0.2.0 a
  globe stood in their place.
* A browser pinned from Start opens its windows under its own button, not in a
  second one beside it. Another profile of it still has its own.
* An app's previews no longer come over its menu on the VANTA bar.
* Windows' search box is no longer drawn over the VANTA bar's icons: while the
  bar is on, what is typed shows in the search's own window. The box is back
  with Windows' taskbar.
* A line of the welcome window was in English in the Arabic app.

## [0.2.0](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.2.0)

VANTA written again. Every screen is drawn by a toolkit of its own on
Windows' compositor, in place of egui, which drew each frame anew; and what
0.1.0 did by restyling Windows' taskbar the new VANTA bar does as a taskbar of
its own.
Your settings from 0.1.0 are read once and carried over; what VANTA had
changed in Windows can still be undone.

### The VANTA bar (new)

* A taskbar in place of Windows', with nothing loaded into Explorer: pins,
  open apps, live previews, jump lists, hidden icons, network, sound,
  battery, input language, notifications.
* Bottom or top, docked, floating or in islands; nine looks and every part by
  itself; edit it by dragging.
* Moves as Windows 11's does. Windows go into their buttons as Windows does
  it, or by one of the other ways.
* Clock with faces, Gregorian and Hijri dates, world clocks; weather with the
  hours and days ahead.
* On every screen or the main one alone, whichever way the screens stand:
  beside each other, or one above another.
* Gets out of the way of a full-screen window, follows a restarted Explorer,
  a changed display and waking up.

### In the game

* The overlay is a plate the pointer passes through, with themes of its own:
  yours too, from a picture or a video, in a file you can give away.
* The island opens from it: now playing, each app's sound, devices, do not
  disturb, quick actions.
* The way a game reaches the screen is read, and a "low impact" rule per game
  keeps the overlay from costing it anything.

### Capture

* H.264, HEVC and AV1; quality by choice of size or by rate; MP4 or MKV.
* A window, a screen, a part you draw. The PC and the microphone on tracks
  of their own; apps you name stay out.
* A recording survives a crash, a power cut and a full drive.
* The instant replay is kept in memory or on a drive, when you say so, and
  saves half a minute, a minute, five minutes or all of it.
* Screenshots of the screen, a window or a part; HDR kept, with a copy for
  everybody else.
* A gallery with a player, exact cuts, and your name for each game's folder.
* Marks, pauses, a new file after so many minutes, the pointer, your keys,
  your camera and a picture over the video.

### The microphone (new)

* Every app that records hears your microphone through VANTA, with no virtual
  device: noise suppression, clicks, gate, equaliser, compressor, de-esser,
  automatic level, limiter.
* Three engines against noise: Neural (DeepFilterNet 3), which hears a voice
  best and is 42 ms late in all; Lightweight (RNNoise), 12 ms; Classic, 8 ms.
* Profiles, a studio with meters, "listen to yourself", hold to talk, hold to
  mute, and a key that switches all of it off while held.
* If the effect has a fault, your voice goes on as it came, and Windows gets
  its own effects back.

### Looks

* Kits, app icons with a shape suggested for every app, icon packs,
  Wallpaper Engine wallpapers, and a video background that pauses by itself.

### The PC

* Device health: drives, clean-up, memory, start-up, battery, temperatures,
  drivers, network and Windows' own files, with a score, a report and a
  weekly check.
* A drive's button has Windows check its file system and repair it, and tells
  an SSD which blocks are free. It says what was done. The life an SSD has
  used does not come back: no program can do that, and this one says so.
* Tweaks reviewed one by one against Microsoft's documentation: those without
  an effect on today's Windows are gone, and each says what it risks.
* Screen: a guided calibration, for HDR screens too.

### Fixed

* Frame rates go on when Windows' clock is set, or the PC wakes up, while a
  game runs. In 0.1.0 they stayed away until its service began again.

### Safety

* One list of everything VANTA changed, each with its Undo, and "Reset
  everything". The change is written down before it is made.
* A small second program gives Windows' taskbar back if VANTA ends without
  doing so; Ctrl+Alt+Shift+V does it by hand.
* The app never runs with administrator rights. What needs them is one of a
  fixed set of jobs, asked for each time.

### The app

* A new installer: one window, for everyone or only for you, and if
  something goes wrong half way it takes back what it did.
* Command palette (Ctrl+K), every shortcut on one page with a warning when
  two are the same, interface size from 85 % to 150 %.
* English and Arabic, switched while it runs, with fonts for both.
* Works with a screen reader and the keyboard alone.
* An option that cannot act just now is grey, and the line beside it says what
  it waits for; a shortcut of something that is off says so too.

### Gone since 0.1.0

* Looks for Windows' own taskbar, its clock and its weather: the VANTA bar,
  its clock and its weather take their place. The Start menu, quick settings
  and File Explorer in glass stay as an experimental option.
* The dock: the VANTA bar floats and lets icons grow under the pointer.
* The Game Optimizer's three steps: each of its settings is one of the
  Tweaks, on its own and with its own Undo.
* A profile for each game, session recording and its charts, and the
  numbers for the round trip to the internet and the drives' reading and
  writing on the first page.
* Colour by separate red, green and blue sliders: the guided calibration
  sets the screen instead. What you had set stays until you change it.

## [0.1.0](https://github.com/abogzah559-wq/VANTA/releases/tag/v0.1.0)

First release of VANTA. It started from RIGStats 1.54.0 and was rebuilt
around three things: staying out of a game's way, changing how Windows
looks and behaves, and always being able to put Windows back.

### In the game

* Overlay with the readings you choose, in seven shapes, shown or hidden
  with Alt+E. Frame rates come from a service that reads Windows' own
  graphics events; nothing is loaded into the game.
* The island: what is playing, with controls, and quick capture buttons.
* Instant replay (Alt+F10), recording (Alt+F9) and screenshots (Alt+F1),
  encoded on the graphics card, with a panel over the game (Alt+Q).
* Alerts when a temperature or load passes a limit you set.
* Session history with charts.

### Windows

* About a hundred tweaks for privacy, games, the taskbar and the system,
  each undoable, with a list of everything VANTA changed.
* Game Optimizer in three steps; the third puts everything back.
* Screen page: brightness and contrast over DDC/CI, and colour kept in a
  profile Windows loads by itself.
* "Reset everything" puts Windows back as it was before VANTA.

### Looks

* Windows 11 taskbar: colour, glass, rounded and floating shapes, part by
  part; glass for the Start menu, quick settings, File Explorer and
  Settings.
* VANTA's own clock and weather on the taskbar.
* Window corners, borders and title bars; windows that stick to edges and
  to each other.
* Accent colour and the taskbar and theme switches in one place.
* Ten kits that change the whole look with one click, plus your own, saved
  to a file.
* Another icon for any app, from a library of about 69,000 open icons, with
  suggestions for every app at once.
* Dock with live window previews.
* Tools panel (Alt+W) with fourteen pieces, each with its own switch.
* Video and picture backgrounds, per profile or per screen.

### The app

* English and Arabic, light or dark, interface size from 85% to 130%.
* Welcome tour.
* Its own installer and uninstaller; removing VANTA can put Windows back
  first. Saving clips into protected folders is asked, never assumed.
* Updates inside the app, checked against a signature.

### Performance

* The app wakes up when Windows announces something, not on a timer, and
  takes readings only while something shows them.
* Inside a game the overlay draws once a second.
