# Architecture

VANTA is a Rust workspace that builds one app, a few small helper programs
and one library. Each helper exists because its work must not live in the
app's process: it has to keep running without the app, run elevated, or run
inside another process.

## What gets built

| File | Crate | What it is |
| --- | --- | --- |
| `vanta.exe` | `apps/vanta` | The app: tray icon, main window, overlay, island, panels, and the threads that watch Windows |
| `vanta-video.exe` | `apps/vanta` (`bin/video.rs`) | The video background player. Started by the app, exits with it |
| `vanta-capture.exe` | `apps/vanta-capture` | Instant replay, recording and screenshots, encoded on the graphics card |
| `vanta-fps.exe` | `apps/vanta-fps` | A Windows service that reads frame times from Windows' graphics events (ETW), and the processor's temperature and power through the PawnIO driver when asked |
| `vanta-guard.exe` | `apps/vanta-guard` | The guard. Runs while the app holds something of Windows' (its taskbar, the microphone), gives it back if the app dies and starts the app again once; owns the panic-restore hotkey, Ctrl+Alt+Shift+V |
| `vanta_shell.dll` | `shell-engine` (crate `vanta-shell-engine`) | The Windows 11 shell engine, loaded into Explorer and the shell's own processes |
| `vanta_apo.dll` | `crates/vanta-apo` | The microphone's effect, loaded into Windows' audio engine while the user has it on: see [The microphone](#the-microphone) |
| `vanta_hook.dll` | `apps/vanta-hook` | Experimental, not built by default: a game's pictures from inside it, see [The hook](#the-hook) |

The programs of `apps/vanta` ask Windows for its segment heap in their
manifest (`build.rs`): the older heap keeps what a page of settings used
once the page is gone.

The installer is `vanta-setup.exe` (`apps/vanta-setup`), and without its
payload the uninstaller. Its window has the rights of whoever started it.
What needs an administrator's (Program Files, the service, the sign-in task)
is done by a second copy of the program without a window, which Windows asks
about once and which tells the window of its steps over a pipe. Every change
is written down before it is made (`journal.rs`), and undone when a later one
fails. Installed for one person, VANTA lives in that person's own folders and
leaves out what needs those rights: the frame rate service, the processor's
driver and the microphone's effect. Taking it off undoes the change ledger
first, unless the person says that Windows stays as VANTA set it.

`vanta-core` holds what several of them share: the settings file, the tweaks
catalogue and engine, the change ledger, the choices for the bar, clock,
weather, island and overlay. `vanta-health` reads and cleans for the Device
health page. `vanta-ui` is the UI toolkit. `xtask` holds the build, test and
release tasks.

## The app

The UI is `vanta-ui`: each window's content is a tree of Windows'
compositor visuals, laid out by the toolkit and drawn with Direct2D and
DirectWrite. Something is painted again only when it changes, and what moves
is moved by the compositor, so a window at rest costs nothing. Its controls
and rules are in [UI design system](ui-design-system.md). The app itself is
`apps/vanta/src/home`: the tray icon, the settings window and its pages, the
VANTA bar, the overlay, the island and the panels, all of one process and
one UI thread; what takes time runs on threads of its own.

`vanta.exe` never runs elevated: started that way it starts itself again
without. What needs administrator rights goes through the elevated task
(`elevated.rs`): a typed request, one of a fixed set of operations, handed to
a copy of `vanta.exe` through Windows' own prompt, one prompt a step.

### Nothing runs unless it is needed

This is the rule the code is organised around.

- **The UI thread** sleeps in Windows' message loop. It wakes for input, for
  what Windows announces and for the few timers listed in
  [timers](timers.md); there is no frame loop.
  It asks objects that live in another process (the desktop's pictures, do
  not disturb) through `vanta-core::aside`: while it waited by itself, COM
  would let its other work in, in the middle of what it was doing.
  Telling a screen reader that a window goes is such a call too, and has to be
  made here: so what Windows says of other programs' windows is noted when it
  comes and handled from the loop, and no window is closed while the state it
  belongs to is held.
- **The hub** (`hub.rs`) is one thread with one hidden window. It receives
  what Windows announces (a window came to the front, a window opened or
  closed, a setting changed, the taskbar was rebuilt, a process ended) and
  passes it to whoever asked. Features subscribe to the hub; they do not
  poll.
- **The readings** (`sensors.rs`) are taken once a second by one thread that
  lives while something shows or watches them. Each watcher says what it
  needs; what none needs is not read.
- **The frame service** waits on a named event
  (`Global\VANTA-FPS-Wanted`) and reads nothing until the app sets it.
  It follows how a game's frames reach the screen (its present mode:
  DxgKrnl's and Win32k's events, after PresentMon's rules) only while a
  second event (`Global\VANTA-FPS-Modes`) asks: the overlay's check and
  diagnostics. A console run of a development build
  (`vanta-fps --console`) with `VANTA_FPS_INSTANCE` set uses names of its
  own, beside the installed service.
- **The overlay** (`apps/vanta/src/home/overlay.rs`, `04` S5) is one
  window exactly the size of its plate, on top, never activated, that the
  pointer passes through; what it shows is one Direct2D composition
  surface, painted again only when a number it shows changes, at most
  once a second. No swap chain: the desktop compositor composes it. A
  notch's shoulders are the compositor's own shapes, drawn as the plate
  is, so no seam shows where they meet it. Its page
  (`overlay_page.rs`) shows the same plate, with readings made up for it,
  over a game's picture drawn by code (`overlay_stage.rs`,
  `game_frame.rs`). A
  slider moves the plate on the stage as it is dragged and is saved when
  let go; everything else is saved, and followed by the overlay, at once.
- **Themes** (`apps/vanta/src/home/theme.rs`, `04` S6) are the picture or
  the looping video behind the island, the overlay's plate, the clock's
  and, if asked, the VANTA bar's. A theme is a `.vantatheme` file: a zip
  of its manifest, its media, a still and a grid of the media's lightest
  values, from which the scrim that keeps text at 4.5:1 is worked out for
  every surface's size and crop. They are the user's own, in the data
  folder's `themes`. The picker
  (`theme_picker.rs`) makes one of the user's picture or video on a
  thread (`theme_media.rs`, `video_frames.rs`: Windows' own codecs, every
  frame looked at); its editor (`theme_crop.rs`) sets the point that
  stays in view, the zoom and the name.
- **The island** (`apps/vanta/src/home/island.rs`, `04` S4) hangs from the
  top edge of the main screen, whether the overlay is on or off. It is one
  window on top, as large as its largest panel and cut to what shows, so
  what is under the rest of it takes the pointer. At rest it is a pill
  (`island_rest.rs`): a call, what plays, or the time. The pointer resting
  on it, a click or Alt+I springs the same glass (`m.pop`, on the
  compositor) into the panel, whose pages (`island_pages.rs`, drawn with
  `island_parts.rs`, their colour from `island_tint.rs`) are Music and
  Discord. An overlay at the same place hands it its readings
  (`take_readings`) and shows no plate of its own. It is not there while a
  window fills the screen or a game plays, unless asked to be. The media
  sessions are watched while the Music page is on, and Windows' audio
  events for the microphone's mute, which the overlay and the tray icon
  show. It speaks its own language (`island_words.rs`). The pages draw from
  the `Shared` they are made with, so the island's own page of settings
  (`island_page.rs`, its Discord in `island_discord.rs`) shows the same
  ones on its stage (`island_stage.rs`), in a small tree and scene of their
  own, with a `Shared` made up for it: nothing is read from the PC there,
  and nothing in it takes the pointer.
- **Discord** (`apps/vanta/src/discord/`): the island speaks with the
  Discord app on the same PC over its named pipe (`pipe.rs`, `wire.rs`), as
  an application of the user's own: Discord lets no other program's in
  without its approval. One thread (`client.rs`) connects, signs in once
  (`sign_in.rs`; the tokens stay in Windows' Credential Manager,
  `vault.rs`) and hears the call (`call.rs`) and the direct messages. It
  sleeps until the pipe says something. `web.rs` is all that goes to the
  internet: the sign-in, and the people's pictures (`pictures.rs`).
- One mouse hook serves every option done from outside other programs: the
  Tweaks page's handy extras and the desktop's double click
  (`home/mouse.rs`; `home/extras.rs` is the options themselves). It is
  installed only while one of them is on and no full-screen game is in front
  (`hook_wanted`), and what it hears is done on a thread of its own. While
  the VANTA bar is on, the wheel and the middle click over the taskbar are
  the bar's own messages, without the hook. The window-snap hook lives only
  while a window is being dragged.
- Hiding the taskbar while a window fills the screen (`taskbar_extras.rs`)
  turns Windows' own auto-hide on through the change ledger, as a source of
  its own beside the bar's, and `vanta-guard` gives it back if VANTA ends
  without doing so.

### Readings

`apps/vanta/src/sensors.rs` hands each watcher a `Reading`. It is filled
from Windows, as Task Manager's is (the processors' times, memory, the
graphics cards' engine counters, drives, the network adapter), NVIDIA's NVML
when present, and the PawnIO driver for the processor's temperature and
power when the user turned it on. That driver opens for
administrators and SYSTEM only, and VANTA runs as neither: the
`vanta-fps` service opens it while the app asks (`Global\VANTA-CPU-Wanted`,
once a second), reads once for each time, and publishes the reading in
`Global\VANTA-CPU` (`crates/vanta-fps/src/processor.rs`).

### Backup

`apps/vanta/src/backup.rs` puts every choice in one `.vanta` file (a zip):
the settings and the other files of choices, the kits and themes taken
from files, the app icons with their pictures and shapes. What Windows had
before VANTA is never in it. A restore is laid out in a folder of its own
(`restore-pending`), VANTA starts again, and the new start moves it in
before anything reads its file; what was chosen before is kept in
`before-restore.vanta`, so it can be undone.

### Settings and state

Everything is under `%APPDATA%\com.vanta.app`:

- `settings.json` is the settings file, written through
  `settings::atomic_write`.
- `ledger.json` is the change ledger: how Windows was before each change
  (see below). It and every other file of state is written through
  `settings::write_whole`: a temporary file beside the target, flushed, then
  renamed. A power cut leaves either the old file or the new one.

### Logs, crashes and the report

- `vanta-debug.log`, in the same folder, is the log (`vanta-core::debug`).
  Past 1 MB it becomes `vanta-debug-prev.log` and a new one starts, so
  the two never hold more than 2 MB.
- When `vanta.exe` ends on a panic or an exception nothing handled, it
  writes a minidump and the last 200 lines of the log to
  `%LOCALAPPDATA%\VANTA\crash` (`vanta-core::crash`). The dump is
  written by a second `vanta.exe` (`--crash-dump`) while the crashing
  thread waits: one written from inside the process can wait forever on
  a lock held by a thread Windows suspended for it.
- General → Diagnostics → "Export report" (`apps/vanta/src/report.rs`)
  zips the logs, the crash logs (not the dumps), the settings and the
  capability table (`vanta-core::os::caps`: which features this Windows
  has). Every file is rewritten first: paths start with `%APPDATA%` and
  the like or become `<path>`, and the user's and the PC's names become
  `<user>` and `<computer>`.

### Changing Windows, and putting it back

What VANTA changes in Windows stays when VANTA is closed or removed. Every
change therefore goes through the ledger (`vanta-core::ledger`), which
records what it found before it writes. General → "What VANTA changed"
(`apps/vanta/src/home/changed.rs`) lists the changes with an Undo each, and
"Reset everything", a slide to confirm, puts them all back; the uninstaller
offers the same. `cargo xtask ledger-check` fails on a registry write
outside the ledger. What 0.1.0 had changed, and recorded in files of its own,
is read into the ledger once (`ledger/migrate.rs`).

Tweaks (`crates/vanta-core/src/tweaks`) are data: each is a list of registry values,
services or commands with an "on" and an "off". Turning one on stores what
was there; turning it off writes that back.

## The shell engine (Windows 11)

This is an experiment the user turns on: Aesthetics → Advanced →
"Experimental Explorer styling". Off, nothing of VANTA's is loaded into
another program.

Windows 11 draws its taskbar, Start menu and quick settings with XAML
inside its own processes. `vanta_shell.dll` is loaded into them through
Windows' XAML diagnostics interface and sets property values on the
elements VANTA's rules name; it clears them when a rule goes.

- `shell-engine/src/host.rs` is the side the app runs. `only_the_shell` is
  the single gate every load passes: the target must be one of Windows' own
  shell programs, running from Windows' own folder.
- One engine per process: the engine reserves a name per process id and a
  second copy leaves at once.
- `shell_guard.rs` is the safety breaker. The engine loads only on Windows
  builds listed in `TESTED_BUILDS` (or the one build the user chose to try
  at their own risk), and stops being loaded when Explorer closes right
  after a load, twice in a row.
- The Start menu and quick settings run in app containers. They get a copy
  of the engine in a folder they may read, with their rules beside it
  (`shell_hosts.rs`).

## The VANTA bar

With Aesthetics → Taskbar → "VANTA bar" on, VANTA draws its own taskbar in
Windows' place (`apps/vanta/src/home/bar.rs`). `crates/vanta-shell` hides
Windows' taskbar and gives it back (`taskbar.rs`): it is made invisible and
click-through, auto-hide is turned on and Windows' search box made an icon
(Windows draws it over the bar otherwise) through the change ledger (source
`vanta-bar`), which keeps the user's own settings until they are put back.
The guard holds the taskbar first (`Held::Taskbar`), so a VANTA that
dies, the panic hotkey and the session's end all give it back. Each screen
then gets a bar registered as an AppBar along its bottom (`appbar.rs`), so
maximised windows end at it. Off, Windows' taskbar is never touched.

While the bars are shown, the bar keeps a model of the open apps and their
windows (`tasks.rs`): grouped by app (the program's path, or the app's
`shell:AppsFolder\` identity for Store apps, web apps and Control Panel
items, `tracker.rs`), in the order they first appeared, each window
minimised or not, on another virtual desktop or not, flashing, and with
the progress bar and overlay icon its app set. Only Windows' events update
it: the shell hook and window events, each burst read once. No timer runs
while nothing changes. Apps' calls to their taskbar buttons come to the bar
while Windows' taskbar is hidden (`taskband.rs`); the guard sends them back
to Explorer with the taskbar.

The bar shows the apps as buttons (`apps/vanta/src/home/bar_apps.rs`): the
pinned apps first, then the apps that run, in one list VANTA owns
(`order.rs`). It is saved in `bar-pins.json` in VANTA's data folder; the
first time, it is read from Windows' taskbar pins (`pins.rs`). Clicks start
apps and bring their windows forward or minimise them (`launcher.rs`), as
Windows 11's taskbar does; a dragged button reorders the list, and a
shortcut dropped on the bar (`bar_drop.rs`) pins its app.

Each button's icon is read off the UI thread at the pixel size it is drawn
(`icons.rs`): what Windows' taskbar draws at its own size, the app's largest
picture made smaller above it, a Store app's logo from its package, and
never Windows' blank page. Icons are kept on disk in VANTA's local folder
(`icon_cache.rs`) until an app's files change. An app given a look in Apps
(a shortcut pointing at an icon in VANTA's `icons` folder) is drawn with it
in every state (`bar_looks.rs`). The Overview reads icons the same way.

Resting on an app shows its windows over its button
(`apps/vanta/src/home/bar_previews.rs`): DWM draws each window's live
picture into the previews' own window (`thumbnails.rs`), so nothing is
captured or kept, and resting on a picture shows that window full size
where it is (`peek.rs`). The same plate travels from app to app. Right-click
opens the app's menu (`bar_menu.rs`) with its jump list, read through the
interfaces Explorer uses (`jumplist.rs`); when this Windows lacks them, the
list hides itself and the rest of the menu stays.

Around the apps is Windows' system area (`apps/vanta/src/home/bar_system.rs`).

- Start, Search, Task View and Widgets open Windows' own panels
  (`flyouts.rs`), with the keys and the message Windows' taskbar answers.
  They show only while Windows' taskbar settings show them (`status.rs`).
- At the end are the network, volume, battery and input language
  (`status.rs`). The icons Windows promotes and the hidden icons' arrow are
  read from Windows' hidden taskbar by UI Automation (`tray.rs`), again when
  Windows' older events say that it changed: a program that subscribes to UI
  Automation's own events is left with an entry for every window that opens
  on the computer. Pressing
  them presses Windows' own buttons, and their flyouts are kept at the bar.
- The bell counts the notification centre's toasts in Windows' database,
  read-only (`notifications.rs`).
- Nothing polls: Windows' events, registry notifications (`watch.rs`) and
  the database's version tell the bar when to read again.

Where these parts go is the bar's layout (`apps/vanta/src/home/bar_layout.rs`):
three zones, leading, centre and trailing, filled by one of four presets.
`Windows` is Windows' own arrangement, `Centred` one group in the middle,
`Split` three islands of glass, and `Custom` the user's own, saved by the
elements' names. The bar can float, inset from the screen's edges with
rounded ends, and sit at the screen's top; the AppBar keeps the strip it
needs either way, and the flyouts it keeps hang from its foot. In the edit
mode (`bar_edit.rs`) the zones show as drop guides under the elements and
an element is dragged from one to another. The drop is saved, every bar is
built again, and the elements slide to their new places.

How the bar looks is a set of parts saved in the settings
(`crates/vanta-core/src/bar_look.rs`): what it is made of (a solid colour,
one of the five glass materials, a two-stop gradient; its strength,
darkening and tint), what lies behind each app (nothing, a square or pill
of glass or colour, an outline), the running mark (line, dot, pill, glow;
on which side; its colour), the app in front's plate, icon size, height,
gap, the apps' names, magnifying, corners, margins and hiding. The themes
(Windows, Clear, Frosted, Liquid, Satin, Smoked, Midnight, Outline, Pills)
are saved part sets that keep the user's sizes. What is on the bar is
drawn in the mode its background reads best in. One set of painters
(`apps/vanta/src/home/bar_parts.rs`) draws them for the bars and for the
preview on Aesthetics (`bar_preview.rs`), a small desktop drawn by code
with a bar on it, above the page's scroll view; it magnifies and hides
under the pointer as the bars do. A change on the page is saved and the
bars restyle in the same callback; a new height, icon size, gap,
magnifying or hiding builds them again.

Magnifying (`bar_magnify.rs`) is Muelle's dock's: the icons under the
pointer grow along a smooth falloff and their neighbours move apart, all in
composition expressions fed by one property set, so the UI thread only
writes the pointer's place. Hiding (`bar_hide.rs`) slides the bar off its
edge and leaves two pixels to bring it back: always, or only while the
window in front reaches under it, which Windows' window events say without
polling.

The bar's apps move as Windows 11's taskbar moves them
(`apps/vanta/src/home/bar_motion.rs`): a press shrinks the icon, an app
asking for attention lights a red plate that pulses, a new app rises into
its place with its mark growing from a dot, a closed one sinks out before
the others close up, and the rows and islands slide to new places. With
the look's bounce on, apps hop as on a dock. All of it runs in the
compositor. A minimised window goes into its button
(`bar_flight.rs`): a live DWM thumbnail stands in where the window was
while a copy of the screen there (`screen.rs`) shrinks toward the button,
as Windows does, or pours into it as macOS's genie
(`crates/vanta-core/src/genie.rs`). Windows' own transitions are turned
off for those windows meanwhile, and the guard holds them
(`Held::Transitions`) so they come back if VANTA dies.

A screen's bar hides while the window in front fills that screen, a video,
a game or a remote desktop (`apps/vanta/src/home/bar_full.rs`), and comes
back after, never taking the focus. It is asked when Windows' AppBar notice
says such a window opened or closed (every bar is an AppBar for it, one
that hides holding no strip) and when the apps' model changes, with no
polling.

The bars follow what Windows changes under them (`apps/vanta/src/home/bar.rs`).
When Explorer starts again (`TaskbarCreated`, let through to the bars when
VANTA runs as administrator), its new taskbar is hidden again and the bars
are made again, as are their AppBars and the tray they read. When Windows
wakes or a display changes, the taskbar is hidden again if Explorer showed
it, and the bars are made again when the screens are not those they were
made for.

VANTA's clock (`apps/vanta/src/home/clock.rs`) is one of the bar's
elements, `clock`: after the network, volume and battery in `Windows`, or
docked to a corner of the screen at the bar's end, flush with its edge.
Its seven faces are laid out from the settings
(`crates/vanta-core/src/clock.rs`) by `clock_face.rs`, and one painter
draws them in the bar's system row (`bar_system.rs`), on the page's
preview (`bar_preview.rs`) and without the bar (`clock_free.rs`); the
editor is Aesthetics → Clock (`aesthetics_clock.rs`). One timer wakes it
at the next minute's boundary; a change of the time, the zone or waking
reads the time again; a flip card's halves fold in the compositor. With
the bar off and Windows' own clock turned off in Settings, the clock
stands on each taskbar beside the notification area, which UI Automation
finds off the UI thread.

VANTA's weather (`apps/vanta/src/home/weather.rs`) is the bar's element
`weather`, off until the user turns it on: after Widgets in `Windows`, as
Windows 11 draws its own. The forecast for the chosen place is Open-Meteo's
(`crates/vanta-core/src/weather.rs` builds the query and reads the answer),
asked on a worker thread only while the weather shows, every 30 minutes,
and kept in the data folder (`weather.json`) for the next start; a place
is found by name through Open-Meteo's search, or read once from Windows'
location when the user asks. Its four styles are drawn by the clock's
painter in the bar's system row and on the page's preview; its pictures
(`weather_icons.rs`) are VANTA's own, twelve conditions by day and night.
A click opens the popover (`weather_pop.rs`): now, the next hours, seven
days and the sun's times, with the data's attribution. The editor is
Aesthetics → Weather (`aesthetics_weather.rs`).

Some looks need no engine at all: window corners, borders and title bars
are attributes Windows lets any program set on a window (`window_look.rs`).

## Capture

`vanta-capture.exe` is started by the app while the instant replay is on,
or for one recording or screenshot. They talk in lines: commands on the
recorder's standard input, events on its standard output
(`crates/vanta-capture/src/protocol.rs`). It captures a source and the PC's
sound and encodes on the graphics card. Instant replay is a ring of encoded
pieces (`ring.rs`) limited both by time and by size; the size is budgeted
from the peak bitrate, so the memory the settings page promises is not
exceeded. In memory a piece is a few seconds, so what is held stays the same;
on a drive it is a file of half a minute with its place given at once. A drive
that is full or gone leaves the replay in memory.

When it runs is decided in the app, by `apps/vanta/src/recorder.rs`: it hears
what is in front (`hub.rs`), what the settings ask, which keys were pressed and
what the recorder says, and answers with what to start, end or tell. It starts
nothing itself and has no clock, so all of it is tested without one.
`recorder_host.rs` does what it decides, on a thread that sleeps until there is
news: it starts the process, reads its lines and ends it. `home/capture_host.rs`
is the app's side: the settings as the recorder wants them, the keys, the list
of what was saved, and the toasts. While the recorder captures, VANTA's toasts
are left out of it (`WDA_EXCLUDEFROMCAPTURE`). A clip that is deleted from its
toast goes to the Recycle Bin (`recycle.rs`).

`cargo xtask soak capture` measures that the recorder stays the same size for
hours with a replay armed.

A source (`source.rs`) is a window, a screen, or a part of a screen. Its
pictures come from Windows' own capture (`win/wgc.rs`), without its coloured
border; where Windows cannot leave the border out, a screen comes from DXGI's
desktop duplication instead (`win/duplication.rs`). A picture stays on the
graphics card from there to the encoder: `win/convert.rs` scales it (Lanczos,
`resize.rs`) and changes its colours. A picture that is the same as the last one is
not encoded (`win/still.rs`), and each one gets its place on the video's exact
grid of times (`pace.rs`).

A part is chosen on the screens themselves (`apps/vanta/src/home/capture_part.rs`,
drawn by `vanta-ui`'s `RegionPicker`) and kept for each app.

The encoder (`win/encoder.rs`) is the graphics card's own, reached through
Media Foundation: NVIDIA's, AMD's and Intel's look the same from here. It is
looked for on the card the picture is on, and says itself when it wants a
picture or has a packet. Without one, Microsoft's own does the work on the
processor, at 1080p and 30 frames a second at most. What is asked of it is a
`Video` (`codec.rs`): the codec, a constant quality or a bitrate, the largest
size, the rate, the time between key frames, HDR. The presets are there too,
and what a machine makes of a request (`Video::made_by`), so the Capture page
(`apps/vanta/src/home/capture_page.rs`) shows what the recorder will do. The
page learns what the card has from `vanta-capture.exe --encoders`.

A screen in HDR hands its pictures over as light (half floats). They become
HDR10 (PQ, BT.2020, ten bits, in HEVC or AV1) when that is asked for, and
otherwise are brought down to what every screen shows (BT.2390's curve, from
the screen's peak to its white; `light.rs`). The file says which it is, with
the screen's own light (`mp4.rs`).

A screenshot (`shot.rs`, `win/shots.rs`) is a PNG, a JPEG or a WebP without
loss, and a copy of it goes to the clipboard. While the recorder captures what
was asked for, it is the video's own picture. Else `vanta-capture.exe --shot`
is started, takes one picture and ends, beside whatever runs. A screen in HDR
gives the picture as every screen shows it and, when that is asked for, a
JPEG XR beside it that has the screen's light.

A recording can be paused (`gate.rs`): the capture goes on, for the replay is
not paused with it, and what comes meanwhile is left out of the file. It goes on
at a key frame, and what follows is moved up, so the file has no gap. A moment
that is marked is a chapter of the file. A recording longer than the settings
say goes on in another file from a key frame on, with nothing lost between the
two. The seconds that are counted down before it, its dot on the screen
(`home/capture_signs.rs`) and Windows' do not disturb (`home/capture_quiet.rs`)
are the app's.

What is over a recording (`over.rs`) is drawn into the encoder's own picture
(`win/over.rs`), and only where there is something: the webcam in a corner
(`win/webcam.rs`), a ring where the mouse is pressed and the keys that are
pressed (`win/hands.rs`). The webcam is open, and its light on, only while a
recording runs; the mouse and the keys are followed only while one of a screen
does, never in a game and never for a replay, and nothing of them is written
anywhere. A video is worth more than what is over it: when any of it fails, the
recording goes on without it and the app is told (`not-over`).

A part of a finished video is cut out by a recorder of its own,
`vanta-capture.exe --trim` (`win/trim.rs`). `movie.rs` reads VANTA's MP4 and MKV
files, and what lies between two key frames is copied as it is. A part that
begins between two has only the pictures up to the next one made again, in the
same codec, so it takes a moment and nothing else loses quality. The other
encoder's parameter sets are kept in the stream (`stream.rs`). Where Windows
cannot read the codec, or nothing here makes it, the part begins at the key frame
before, and the app is told.

Sound has a thread of its own (`win/audio.rs`). What is heard of the PC is
the default output as a whole, the recorded window's program alone, or all
programs but some; the last two are Windows' own sound of one process and
those it started, one by one, and `listen.rs` works out which. (Windows gives
the sound of all but one process too, but leaves 30 ms out of it each time
another program begins to play or ends.) The microphone is the one Windows
uses. Each of these is a `Tap` (`win/taps.rs`), and a change of device, or a
new program with sound, opens others while the recording goes on: on a thread
of their own, as a microphone takes half a second.

Each tap's sound is laid on the recording's own time (`sound.rs`). Sound that
comes a little faster or slower than the clock is stretched by as little,
what Windows lost is silence in its place, and so is what does not come
within 100 ms. The video's clock is bent to the sound card's (`pace.rs`), so
the two stay together for hours. The PC and
the microphone have a gain each and are mixed; with both, the file has three
sound tracks: the mix, the PC, the microphone (AAC, 192 kbit/s each,
`win/aac.rs`).

In the file the mix is track 1 by its number, the only one switched on, and
the last in place: Windows' players take the last sound track whatever its
marks say, browsers the one that is on. An edit list says how far the sound's
first piece is from the first picture. Windows' players do not read it, so the
piece that is kept is the nearest, never more than 11 ms off.

A video is written on a thread of its own (`film.rs`), so a slow drive never
holds the capture up. While it is recorded it is an MP4 in fragments (`mp4.rs`)
or a Matroska file in clusters (`mkv.rs`) of two seconds each, and each is on
the drive before the next: after a crash or a power cut the file plays up to
there. When it ends, an MP4 gets one index for all of it in the same place and
is a file like any other, with nothing copied (`mp4/index.rs`). A file that
nobody could end is noted in VANTA's folder, and the next recorder that starts
does that for it (`mp4/mend.rs`, `mkv::mend`).

Two GB are left free on a drive, whatever is recorded: a recording ends, whole,
before that, a clip that has no room is not begun, and the replay's pieces go
on in memory (`ring.rs`). The app is told (`full`).

What was saved is listed (`shelf.rs`): the rules of how much is kept go by that
list alone, so a file that VANTA did not make is never deleted, nor is a
favourite, nor one that was changed since.

The Capture page's sound settings are in
`apps/vanta/src/home/capture_sound.rs`, the list of apps to leave out in
`capture_apps.rs` (also the apps the replay runs for), its settings of files in
`capture_files.rs`, the replay's in `capture_replay.rs`, the screenshots' and the
extras' in `capture_shots.rs`, those of a recording's begin and end in
`capture_control.rs`, of what is drawn over it in `capture_over.rs`. What is
captured is chosen in `capture_sources.rs`: by itself, a screen, a part of one,
or a window until it closes. The test recording there (`capture_test.rs`) is made
by a recorder of its own, `vanta-capture.exe --test`: ten seconds of the screen
with the settings as they are, counted by `check.rs` and deleted.

The capture panel (`capture_panel.rs`, Alt+X) and the gallery
(`capture_gallery.rs`, Alt+Z) are windows of their own, and nothing of them is left
once they close. The panel is in no video, and while it is open the program under
it still counts as in front, or its replay would pause. The recorder tells how
loud the two sounds are only while the panel asks (`meters`).

The gallery shows what is on the list of what was saved and still there
(`capture_shelf.rs`), as tiles (`capture_tile.rs`). Their pictures, and the frames of
a video under the pointer and along the timeline, are made by Windows on one thread
(`capture_frames.rs`): what is on show first, and the last few videos' frames are
kept while the gallery is open. The player (`capture_player.rs`) is Windows' own,
its picture a surface among the window's; it lets go of the file as it closes, so
that it can be deleted. The timeline (`capture_timeline.rs`) is one slider, or
three while a part is cut out. A file that is deleted goes to the Recycle Bin, and
"Undo" moves it back from there and onto the list (`recycle.rs`).

### The hook

Capture copies what Windows' compositor shows, and nothing is loaded into a
game. The one exception is experimental and compiled out: `vanta_hook.dll`
(`05` C7) copies each picture inside the game's own process, just before it
is shown. It is built with

    cargo build --release -p vanta-hook
    cargo build --release -p vanta -p vanta-capture-app --features vanta/game-hook,vanta-capture-app/game-hook

and lies beside `vanta-capture.exe`. Then the Capture page has a switch for
each game, after a dialog that says what it may cost.

- **Never in a game an anti-cheat watches over.** `vanta-inside::refuse` has
  the list of such games, and the signs of an anti-cheat in a game's folder
  and among what it has loaded. The page does not offer those games; the
  recorder looks again before it goes in. Nothing here hides from an
  anti-cheat.
- **What the two sides share** is one page of memory
  (`vanta-inside::page`), two events and two fences: the recorder makes them
  and hands the game's process its own handles. The library draws in one of
  six textures that the recorder is not reading; neither side waits for the
  other, so a picture is left out sooner than a game is held up.
- **The library** (`apps/vanta-hook`) replaces four entries of the table of
  DXGI's swap chains (Present, Present1, ResizeBuffers, ResizeBuffers1), and
  only when the table and what it points to are in `dxgi.dll` itself. Its
  work is guarded: a fault or a panic in it ends its work, not the game. It
  opens no file and no connection. When the recorder lets go, or is gone, it
  puts the entries back and unloads itself.
- **The compositor's way always runs first** and takes over again when the
  library says no, goes silent for two seconds, or the screen is in HDR
  (`vanta-capture::win::door`).
- Not with Intel's graphics: its driver hung in the tests. The tests' small
  games are drawn by the processor.

## The microphone

The Microphone page turns it on for one microphone. Windows' own audio
engine (`audiodg.exe`) then hands that microphone's sound to VANTA's effect
before any program gets it: there is no other device to choose.

- **The effect** (`crates/vanta-apo`, `vanta_apo.dll`) is an Audio Processing
  Object: a COM object the engine makes a part of one of its own
  (`object.rs`). The engine calls it from its own thread, a hundred times a
  second; it asks Windows for nothing there, waits for nothing and cannot
  fail, and what it does not understand goes on as it came.
- **The sound's way** (`crates/vanta-audio`, no Windows in it): twelve stages
  in a fixed order (`chain.rs`): trim, high-pass, hum, noise, clicks, gate,
  soft expander, equaliser, compressor, air, output, limiter. Every change
  fades in over a fiftieth of a second, and the sound is late by the same
  time whatever is on, so that turning it all off is heard at the same
  moment. No memory is taken while a block is handled
  (`tests/no_alloc.rs`), and whatever comes, the next voice is heard
  (`tests/whatever_comes.rs`, `fuzz/`).
- **The engines against noise**: one without a model (`quiet.rs`) is always
  at work. The models (`crates/vanta-denoise`) are DeepFilterNet 3, whose
  nets `tract` works, and RNNoise. The first hears the sound on a thread of
  its own beside the audio engine's (`aside.rs`, `vanta-apo::aside`), and
  where its answer comes late the one without a model has that block. The
  second is quick and takes no memory (`third_party/nnnoiseless`): it works
  where the sound comes. What a model holds back also serves the gate and
  the clicks, which would hold back some of their own. They take all the noise they find; the chain gives back as
  much of it as the user's strength leaves. Only the effect's library has
  them: for "Record and compare" the app has that library make the take
  (`apps/vanta/src/microphone/take.rs`). A model needs a chain with
  more delay: that thread makes it and the sound goes over to it
  (`keeper.rs`, `seated.rs`).
- **The page of memory** (`link.rs`) the effect shares with the app: the
  settings one way, the meters, the spectrum and a count of the blocks it
  handled the other. Only numbers are on it, never sound: any program may
  read it. That count is the only proof that the effect is at work: what the
  registry says is not. Nobody waits for the other side (`post.rs`: three
  copies, of which each side has one).
- **The app's part** (`apps/vanta/src/microphone`): the effect sets an event
  when Windows gives it a microphone's sound, and the app answers with the
  settings (`desk.rs`); without them, or once VANTA has ended, the sound goes
  through as it came. Each microphone has its own sound, in
  `microphone.json` (`sound.rs`). The page (`home/microphone_page.rs`) has
  five cards with a slider each (`simple.rs`) or every module of the chain.
  While the page is seen VANTA listens to the microphone itself, so that the
  meters move, and throws away what it hears (`hear.rs`); ten seconds are
  kept in memory only when the user records them to compare.
- **Turning it on** (`apps/vanta/src/microphone`) is one elevated task: the
  registry's values go through the ledger, Windows' audio services start
  again, and the task listens to the microphone until the count goes up. When
  it does not within five seconds, everything is put back and the page says
  why. Turning it off puts back what was there.
- **Where it stands** (`places.rs`): among the endpoint's effects, so that
  it is there for every program whatever that asks for, and the first in
  their list: Windows hands a microphone's sound through it from the end to
  the beginning, so that the sound card maker's own, which stay, come before
  VANTA's. Windows looks at the list of them only while
  there is no single one beside it, which therefore moves into the list.
  Windows loads what Microsoft has not signed only with
  `DisableProtectedAudioDG`, a setting for all sound; the page says so before
  it is written the first time.
- **When Windows takes it away** (a driver's update, its "Audio enhancements"
  turned off) the app hears of it from the registry (`watch.rs`, a thread
  asleep until then): the page offers to repair it, and the tray's icon and
  menu say that the microphone is raw.
- **When something is wrong**: the panic-restore hotkey makes the sound raw at
  once and takes the effect off, through the guard, so that a VANTA that hangs
  is not needed for it. The first start after an update listens for the
  effect, and takes it off when Windows does not load the new one. An
  administrator can keep VANTA out of the sound's way whatever it does:
  `HKLM\SOFTWARE\VANTA`, `MicrophoneOff` (DWORD) = 1; the effect looks at it
  once a second.
- **Muting** (`home/microphone_mute.rs`) is Windows' own, for every app; push
  to talk and push to mute last as long as their key is held.

## Rules the code relies on

Each has one place that enforces it and a test that guards it.

1. Every change VANTA makes to Windows goes through the ledger, which can
   undo it.
2. Nothing is loaded outside Windows' shell processes, but for the
    microphone's effect, in Windows' audio engine, while the user has it on.
3. One engine per process.
4. No mouse hook while a full-screen game is in front.
5. A written icon holds every size Windows asks for.
6. The replay never holds more than its window, in time or in size.
7. Settings and state files are never left half-written.
8. One failing listener does not take the hub down.
9. Nothing works while it is not shown or not turned on.
10. A recording is never lost to a crash, a power cut or a full drive but for
    its last two seconds.

## Layout

| Path | What it is |
| --- | --- |
| `apps/vanta/src/` | The app. `home/` holds its windows: the settings window's pages, the bar, the overlay, the island and the panels; `widgets/` what the tools panel's pieces read, `icon_art/` how icons are drawn, `bin/` the video player |
| `crates/vanta-ui/` | The UI toolkit: every control and token the UI is built from |
| `locales/` | The UI text: `en.ftl` and `ar.ftl` under the same keys, `glossary.md`, and `retired/` (translations the app no longer shows) |
| `crates/vanta-core/` | Shared logic |
| `shell-engine/` | The Windows 11 shell engine |
| `crates/vanta-shell/` | Windows' taskbar hidden and given back for the VANTA bar, the bar's AppBar, the open apps and windows it shows, its pinned apps and their order, and starting and bringing forward apps |
| `crates/vanta-health/` | What the Device health page reads and does: drives, cleanup, memory, startup, battery, temperatures, integrity, drivers, network |
| `crates/vanta-capture/`, `apps/vanta-capture/` | The recorder: the library, and the process that runs it |
| `crates/vanta-apo/`, `crates/vanta-audio/`, `crates/vanta-denoise/` | The microphone's effect, what it does to the sound, and the models that take noise away |
| `crates/vanta-fps/`, `apps/vanta-fps/` | The service: the shared frame and processor data and their readers, and the service itself |
| `apps/vanta-guard/` | The guard: gives Windows back what the app held if it dies |
| `xtask/` | `cargo xtask build`, `verify`, `package`, `notices`, `sign-update` |
| `build/` | Third-party notices template, the PawnIO setup |
