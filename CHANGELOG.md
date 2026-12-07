# Changelog

## [0.1.0](https://github.com/abogzah559-wq/3zT-Rig/releases/tag/v0.1.0)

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
