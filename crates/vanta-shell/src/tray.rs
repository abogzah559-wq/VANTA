//! The notification area of Windows' hidden taskbar, for the bar's own
//! (`04` S1.6): the apps' icons Windows promotes to the taskbar, and the
//! taskbar's own buttons there (the hidden icons' arrow, the input
//! indicator, the network, volume and battery, the clock, the show-desktop
//! sliver), each pressed as a click on it would. A port of Muelle 0.1.34's
//! `apps/dock/src/tray.rs` and its `tray/` files (MIT); the taskbar's own
//! buttons ([`Part`]) are VANTA's.
//!
//! No taskbar reveal, injection or polling: Windows remains the visibility
//! authority. UI Automation reaches the hidden taskbar through its XAML
//! bridge window, and it and the registry are read on a thread of their
//! own, never the UI's. When to read again, Windows' events of the
//! taskbar's windows say ([`inbox`]).
#![allow(unsafe_code)]

#[cfg(test)]
#[path = "tray/fixture.rs"]
mod fixture;
#[path = "tray/inbox.rs"]
mod inbox;
#[path = "tray/native.rs"]
mod native;
#[path = "tray/registry.rs"]
mod registry;

/// The registry key Windows keeps its notification icons' settings in.
#[must_use]
pub fn registry_path() -> windows::core::PCWSTR {
    registry::PATH
}

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::icons::IconImage;

/// An app's icon in the notification area, as Windows last drew it.
#[derive(Clone)]
pub struct Icon {
    pub id: u64,
    /// Its tooltip.
    pub name: String,
    pub image: Arc<IconImage>,
    png: Arc<[u8]>,
}

/// One of the taskbar's own buttons in its notification area.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// The "^" that opens the hidden icons.
    HiddenIcons,
    /// The input language.
    Language,
    Network,
    Volume,
    Battery,
    /// The clock (`04` S2), which opens the notification center.
    Clock,
    /// The sliver at the end that shows the desktop.
    Desktop,
}

/// What the notification area shows: the icons, from the start side, and
/// the taskbar's own buttons with their tooltips.
#[derive(Clone, Default)]
pub struct Snapshot(Arc<State>);

#[derive(Default)]
struct State {
    icons: Vec<Icon>,
    hidden: Vec<Icon>,
    parts: Vec<(Part, String, (i32, i32))>,
    tucked: Vec<u64>,
}

impl Snapshot {
    /// One that shows `parts` and an icon for each of `icons`, those of
    /// `tucked` behind its arrow (tests of what shows it).
    #[must_use]
    pub fn of(parts: &[Part], icons: &[u64], tucked: &[u64]) -> Self {
        let image = Arc::new(IconImage {
            width: 1,
            height: 1,
            bgra: vec![255; 4],
        });
        let icon = |id: &u64| Icon {
            id: *id,
            name: id.to_string(),
            image: Arc::clone(&image),
            png: Arc::from(Vec::new()),
        };
        Self(Arc::new(State {
            icons: icons.iter().map(icon).collect(),
            hidden: tucked.iter().map(icon).collect(),
            parts: parts.iter().map(|p| (*p, String::new(), (0, 1))).collect(),
            tucked: tucked.to_vec(),
        }))
    }

    /// The icons there are now that the taskbar keeps behind its arrow, by
    /// the numbers Windows keeps them under ([`crate::taskbar::icons_out`]
    /// puts them out).
    #[must_use]
    pub fn tucked(&self) -> &[u64] {
        &self.0.tucked
    }

    #[must_use]
    pub fn icons(&self) -> &[Icon] {
        &self.0.icons
    }

    /// The icons in the hidden icons' box, in its order: whoever shows them
    /// has them opened like the others ([`Watch::invoke`]).
    #[must_use]
    pub fn hidden(&self) -> &[Icon] {
        &self.0.hidden
    }

    /// The icon of this number, on the taskbar or in the box.
    #[must_use]
    pub fn icon(&self, id: u64) -> Option<&Icon> {
        let mut all = self.0.icons.iter().chain(&self.0.hidden);
        all.find(|i| i.id == id)
    }

    /// Whether the taskbar shows `part`, and its tooltip.
    #[must_use]
    pub fn part(&self, part: Part) -> Option<&str> {
        self.0
            .parts
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, name, _)| name.as_str())
    }

    /// The left and right of the hidden taskbar's `part`, on screen: the
    /// flyout it opens is centred above it ([`crate::flyouts::hold`]).
    #[must_use]
    pub fn place(&self, part: Part) -> Option<(i32, i32)> {
        self.0
            .parts
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, _, place)| *place)
    }
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.icons.is_empty()
                && other.0.icons.is_empty()
                && self.0.hidden.is_empty()
                && other.0.hidden.is_empty()
                && self.0.parts == other.0.parts)
    }
}

/// How long after the `missed`th failed attachment in a row the next one is
/// tried. Explorer is busy for a moment when its taskbar goes, and for many
/// seconds when it has just started: all it shows is missed on the bar until
/// then, so it is asked every second for half a minute. A taskbar that
/// answers nothing for longer is asked ever more seldom.
fn later(missed: u32) -> Duration {
    const SOON: u32 = 30;
    match missed {
        0 | 1 => Duration::from_millis(250),
        2 => Duration::from_millis(500),
        3..=SOON => Duration::from_secs(1),
        _ => Duration::from_secs(1 << (missed - SOON).min(5)).min(Duration::from_secs(30)),
    }
}

enum Command {
    Refresh,
    /// The same, because the taskbar told of a change.
    Changed,
    Invoke(u64, bool),
    Press(Part),
}

struct Signal {
    sender: inbox::Sender,
    pending: Arc<AtomicBool>,
}

impl Signal {
    fn refresh(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) && !self.sender.send(Command::Refresh) {
            self.pending.store(false, Ordering::Release);
        }
    }
}

/// Reads the notification area on its own thread and posts `message` to a
/// window when what it shows changed.
pub struct Watch {
    signal: Signal,
    snapshot: Arc<Mutex<Snapshot>>,
    target: Arc<AtomicIsize>,
    stopped: Arc<AtomicBool>,
}

impl Watch {
    #[must_use]
    pub fn new(hwnd: isize, message: u32) -> Option<Self> {
        let (sender, receiver) = inbox::new()
            .map_err(|e| crate::log(&format!("tray: nothing to wait on: {e}")))
            .ok()?;
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let target = Arc::new(AtomicIsize::new(hwnd));
        let stopped = Arc::new(AtomicBool::new(false));
        let output = snapshot.clone();
        let window = target.clone();
        let stop = stopped.clone();
        let signal = Signal {
            sender,
            pending: Arc::new(AtomicBool::new(false)),
        };
        let pending = signal.pending.clone();
        std::thread::Builder::new()
            .name("vanta-tray".into())
            .spawn(move || {
                // SAFETY: The worker owns the MTA and all UIA interfaces,
                // destroyed before CoUninitialize; no UI thread waits for a
                // provider.
                if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() } {
                    crate::log(&format!("tray: its thread has no COM: {e}"));
                    return;
                }
                // The buttons' places in physical pixels, as the bar's
                // window and the flyouts are measured: on a thread unaware
                // of the scale, UI Automation gives them scaled down.
                // SAFETY: Changes this thread's own awareness only.
                unsafe {
                    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                }
                let client = native::Client::new()
                    .map_err(|e| crate::log(&format!("tray: no UI Automation: {e}")));
                if let Ok(mut client) = client {
                    let mut last_scan = Instant::now() - Duration::from_secs(1);
                    let mut retry = None;
                    let mut missed = 0u32;
                    while !stop.load(Ordering::Acquire) {
                        let mut command = match retry {
                            Some(delay) => match receiver.wait(Some(delay)) {
                                Ok(command) => command,
                                Err(RecvTimeoutError::Timeout) => Command::Refresh,
                                Err(RecvTimeoutError::Disconnected) => break,
                            },
                            None => match receiver.wait(None) {
                                Ok(command) => command,
                                Err(_) => break,
                            },
                        };
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        // Coalesce provider bursts without delaying user actions.
                        if matches!(command, Command::Refresh | Command::Changed) {
                            let wait =
                                Duration::from_millis(250).saturating_sub(last_scan.elapsed());
                            let until = Instant::now() + wait;
                            while Instant::now() < until {
                                match receiver
                                    .wait(Some(until.saturating_duration_since(Instant::now())))
                                {
                                    Ok(Command::Refresh) => {}
                                    Ok(Command::Changed) => command = Command::Changed,
                                    Ok(next) => {
                                        command = next;
                                        break;
                                    }
                                    Err(_) => break,
                                }
                            }
                            pending.store(false, Ordering::Release);
                        }
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        let old = output.lock().map(|s| s.clone()).unwrap_or_default();
                        let system = client.system_buttons().unwrap_or_default();
                        let records = registry::records();
                        let owners = registry::owners(&records);
                        let buttons = if records.is_empty() {
                            Vec::new()
                        } else {
                            client.buttons().unwrap_or_default()
                        };
                        // Retry only a failed attachment (startup, Explorer
                        // restart). An attached, idle tray blocks on events
                        // without polling.
                        missed = if client.connected() {
                            0
                        } else {
                            missed.saturating_add(1)
                        };
                        retry = (missed > 0).then(|| later(missed));
                        let icon_rects: Vec<RECT> = buttons.iter().map(|b| b.rect).collect();
                        let language = crate::status::input_language().is_some();
                        let kinds = classify(
                            &system
                                .iter()
                                .map(|b| (b.class.as_str(), b.rect))
                                .collect::<Vec<_>>(),
                            &icon_rects,
                            language,
                        );
                        if let Command::Press(part) = command {
                            if let Some((button, _)) = system
                                .iter()
                                .zip(&kinds)
                                .find(|(_, kind)| **kind == Some(part))
                            {
                                if let Err(e) = native::Client::press(button) {
                                    crate::log(&format!("tray: a button was not pressed: {e}"));
                                }
                            }
                        }
                        let mut parts: Vec<(Part, String, (i32, i32))> = system
                            .iter()
                            .zip(&kinds)
                            .filter_map(|(button, kind)| {
                                kind.map(|k| {
                                    (
                                        k,
                                        button.name.clone(),
                                        (button.rect.left, button.rect.right),
                                    )
                                })
                            })
                            .collect();
                        parts.sort_by_key(|(part, _, _)| *part as u8);
                        let left = end_on_left(
                            &system
                                .iter()
                                .map(|b| (b.class.as_str(), b.rect))
                                .collect::<Vec<_>>(),
                        );
                        let locations = placed(
                            records
                                .iter()
                                .filter_map(|r| {
                                    registry::location(r, &owners).map(|rect| (r.id, rect))
                                })
                                .collect(),
                            &icon_rects,
                            left,
                            native::taskbar(),
                        );
                        let tucked = behind_the_arrow(&locations, &icon_rects);
                        // The box has them, and any other nothing is known
                        // of but what it says.
                        let arrow = kinds.contains(&Some(Part::HiddenIcons));
                        let boxed = if arrow || !tucked.is_empty() {
                            client.boxed().unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let hidden = hidden_icons(&records, &tucked, &boxed, &old);
                        if let Command::Invoke(id, context) = command {
                            let found = hidden.iter().find(|(icon, _)| icon.id == id);
                            let button = found.map(|(_, n)| n.and_then(|n| boxed.get(n)));
                            let arrow = || {
                                let mut all = system.iter().zip(&kinds);
                                all.find(|(_, kind)| **kind == Some(Part::HiddenIcons))
                            };
                            let done = match button {
                                Some(Some(button)) => native::Client::invoke(button, context),
                                // In a box that cannot be read: it opens.
                                Some(None) => arrow()
                                    .map_or(Ok(()), |(arrow, _)| native::Client::press(arrow)),
                                None => Ok(()),
                            };
                            if let Err(e) = done {
                                crate::log(&format!("tray: an icon was not opened: {e}"));
                            }
                        }
                        let hidden: Vec<Icon> = hidden.into_iter().map(|(i, _)| i).collect();
                        let mut icons = Vec::new();
                        for record in records {
                            let Some((_, rect)) = locations.iter().find(|(id, _)| *id == record.id)
                            else {
                                continue;
                            };
                            let mut matches =
                                buttons.iter().filter(|b| native::contains(b.rect, *rect));
                            let Some(button) = matches.next() else {
                                continue;
                            };
                            if matches.next().is_some() {
                                continue;
                            }
                            // Never paint two cached records for one live
                            // button or guess which app to activate when
                            // identities disagree.
                            if locations
                                .iter()
                                .filter(|(_, r)| native::contains(button.rect, *r))
                                .count()
                                != 1
                            {
                                continue;
                            }
                            if let Command::Invoke(id, context) = command {
                                if id == record.id {
                                    if let Err(e) = native::Client::invoke(button, context) {
                                        crate::log(&format!("tray: an icon was not opened: {e}"));
                                    }
                                }
                            }
                            let Some((image, png)) = picture(record.id, &old) else {
                                continue;
                            };
                            icons.push((
                                button.rect.left,
                                Icon {
                                    id: record.id,
                                    name: button.name.clone(),
                                    image,
                                    png,
                                },
                            ));
                        }
                        // From the start side: right to left when the
                        // taskbar's end (its show-desktop sliver) is on
                        // the left.
                        icons.sort_by_key(|(left, _)| *left);
                        if left {
                            icons.reverse();
                        }
                        let icons: Vec<_> = icons.into_iter().map(|(_, i)| i).collect();
                        let changed = !same(&icons, old.icons())
                            || !same(&hidden, old.hidden())
                            || parts != old.0.parts
                            || tucked != old.0.tucked;
                        if !changed && matches!(command, Command::Changed) {
                            receiver.look_again();
                        }
                        if changed {
                            if let Ok(mut state) = output.lock() {
                                *state = Snapshot(Arc::new(State {
                                    icons,
                                    hidden,
                                    parts,
                                    tucked,
                                }));
                            }
                            let hwnd = window.load(Ordering::Acquire);
                            if hwnd != 0 {
                                // SAFETY: Target is cleared before Watch drops.
                                // Posting only; never wait on the UI thread
                                // from a provider.
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(HWND(hwnd as _)),
                                        message,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                        }
                        last_scan = Instant::now();
                    }
                }
                // SAFETY: Balances the CoInitializeEx above, on this thread.
                unsafe {
                    CoUninitialize();
                }
            })
            .ok()?;
        let watch = Self {
            signal,
            snapshot,
            target,
            stopped,
        };
        watch.refresh();
        Some(watch)
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Reads the notification area again (its tooltips change with what
    /// they name: the volume, the network).
    pub fn refresh(&self) {
        self.signal.refresh();
    }

    /// An app's icon clicked: its default action, or its menu (`context`).
    pub fn invoke(&self, id: u64, context: bool) {
        self.signal.sender.send(Command::Invoke(id, context));
    }

    /// One of the taskbar's own buttons clicked.
    pub fn press(&self, part: Part) {
        self.signal.sender.send(Command::Press(part));
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.target.store(0, Ordering::Release);
        self.stopped.store(true, Ordering::Release);
        self.signal.sender.send(Command::Refresh);
        // No join on UI: bounded UIA transactions and COM teardown stay on
        // the worker.
    }
}

/// Whether two lists show the same.
fn same(a: &[Icon], b: &[Icon]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.id == b.id && a.name == b.name && Arc::ptr_eq(&a.image, &b.image))
}

/// The picture Windows keeps of icon `id`, with its bytes: the one shown
/// (`old`) while they are the same.
fn picture(id: u64, old: &Snapshot) -> Option<(Arc<IconImage>, Arc<[u8]>)> {
    let png = registry::snapshot(id)?;
    if let Some(shown) = old.icon(id).filter(|i| i.png.as_ref() == png) {
        return Some((shown.image.clone(), shown.png.clone()));
    }
    Some((Arc::new(decode(&png)?), Arc::from(png)))
}

/// The icons of the hidden icons' box (`boxed`), each with its place there:
/// those known to be `tucked` away first of all. One without a picture has
/// that of a program.
fn hidden_icons(
    records: &[registry::Record],
    tucked: &[u64],
    boxed: &[native::Button],
    old: &Snapshot,
) -> Vec<(Icon, Option<usize>)> {
    if tucked.is_empty() && boxed.is_empty() {
        return Vec::new();
    }
    let order = registry::order();
    let mut known: Vec<(u64, &str)> = records
        .iter()
        .filter(|r| tucked.contains(&r.id))
        .map(|r| (r.id, r.tip.as_str()))
        .collect();
    known.sort_by_key(|(id, _)| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
    let names: Vec<&str> = boxed.iter().map(|b| b.name.as_str()).collect();
    in_the_box(&known, &names)
        .into_iter()
        .filter_map(|(id, button)| {
            // Windows' numbers are never as small as a place in the box.
            let id = id.or(button.map(|n| n as u64))?;
            let tip = || known.iter().find(|(k, _)| *k == id).map(|(_, tip)| *tip);
            let (image, png) = picture(id, old).or_else(|| {
                let shown = old.icon(id).filter(|i| i.png.is_empty());
                let image = shown
                    .map(|i| i.image.clone())
                    .or_else(|| crate::icons::generic_app_icon(32).map(Arc::new))?;
                Some((image, Arc::from(Vec::new())))
            })?;
            let icon = Icon {
                id,
                name: button.map(|n| names[n]).or_else(tip)?.to_owned(),
                image,
                png,
            };
            Some((icon, button))
        })
        .collect()
}

/// Which icon each of the box's buttons is (their `names`, in its order), of
/// those `known` to be behind the arrow (number and first tooltip, in the
/// box's order too): the same tooltips tell, and the order where as many of
/// both are left. Both are the same ones but for a moment, or where one is of
/// a program nothing is known of: a button stays unknown then. An icon has
/// none only where the box cannot be read.
fn in_the_box(known: &[(u64, &str)], names: &[&str]) -> Vec<(Option<u64>, Option<usize>)> {
    if names.is_empty() {
        return known.iter().map(|(id, _)| (Some(*id), None)).collect();
    }
    let mut ids: Vec<Option<u64>> = vec![None; names.len()];
    let mut left: Vec<(u64, &str)> = known.to_vec();
    for (id, name) in ids.iter_mut().zip(names) {
        let same = left
            .iter()
            .position(|(_, tip)| tip == name && !tip.is_empty());
        *id = same.map(|n| left.remove(n).0);
    }
    if left.len() == ids.iter().filter(|id| id.is_none()).count() {
        let mut left = left.drain(..);
        for id in ids.iter_mut().filter(|id| id.is_none()) {
            *id = left.next().map(|(k, _)| k);
        }
    }
    let boxed = ids.into_iter().enumerate();
    boxed.map(|(n, id)| (id, Some(n))).collect()
}

/// An icon's cached picture, premultiplied BGRA, no larger than 256 pixels.
fn decode(bytes: &[u8]) -> Option<IconImage> {
    crate::imagery::decode(bytes, 256, 256 * 256)
}

const DESKTOP: &str = "SystemTray.ShowDesktopButton";
const CLOCK: &str = "SystemTray.OmniButton";
const NORMAL: &str = "SystemTray.NormalButton";

/// Whether the taskbar's end is on the left (a right-to-left Windows): what
/// comes last there (the network, volume and battery, the clock, the
/// sliver) is left of what comes before it (the arrow, the input
/// indicator). The sliver and the clock can both be turned off in Windows'
/// settings, and a button that is off may still be told of, with no size
/// and anywhere: so all of those that show are asked, and none alone.
fn end_on_left(buttons: &[(&str, RECT)]) -> bool {
    let middle = |last: bool| {
        let (sum, count) = buttons
            .iter()
            .filter(|(class, r)| (*class != NORMAL) == last && r.right > r.left)
            .fold((0, 0), |(sum, count), (_, r)| {
                (sum + i64::from(r.left + r.right), count + 1)
            });
        (count > 0).then(|| sum as f64 / f64::from(count))
    };
    match (middle(false), middle(true)) {
        (Some(before), Some(last)) => last < before,
        // Nothing before them: the sliver or the clock against the rest.
        (None, Some(_)) => {
            let shows = |kind: &str| {
                buttons
                    .iter()
                    .find(|(class, r)| *class == kind && r.right > r.left)
            };
            shows(DESKTOP)
                .or_else(|| shows(CLOCK))
                .is_some_and(|(_, end)| buttons.iter().any(|(_, r)| r.left > end.left))
        }
        _ => false,
    }
}

/// Where Windows says the icons are, as the taskbar's buttons are placed
/// (`icons`). On a right-to-left Windows (`left`) `Shell_NotifyIconGetRect`
/// answers as if the taskbar ran from left to right (Windows 11 26H2): each
/// place is mirrored in the taskbar then, unless one of them is a button's
/// as it is.
fn placed(
    mut places: Vec<(u64, RECT)>,
    icons: &[RECT],
    left: bool,
    taskbar: Option<RECT>,
) -> Vec<(u64, RECT)> {
    let as_it_is = places
        .iter()
        .any(|(_, r)| icons.iter().any(|b| native::contains(*b, *r)));
    if let (true, false, Some(taskbar)) = (left, as_it_is, taskbar) {
        let both = taskbar.left + taskbar.right;
        for (_, r) in &mut places {
            (r.left, r.right) = (both - r.right, both - r.left);
        }
    }
    places
}

/// The icons whose place (`places`) is none of the taskbar's icon buttons
/// (`icons`): Windows gives those behind its arrow the arrow's.
fn behind_the_arrow(places: &[(u64, RECT)], icons: &[RECT]) -> Vec<u64> {
    let mut tucked: Vec<u64> = places
        .iter()
        .filter(|(_, r)| !icons.iter().any(|b| native::contains(*b, *r)))
        .map(|(id, _)| *id)
        .collect();
    tucked.sort_unstable();
    tucked.dedup();
    tucked
}

/// Which of the taskbar's own buttons each of `buttons` (class and place)
/// is. Windows names them by kind only: the sliver and the clock by their
/// classes; the network, volume and battery are the "accent" and "omni"
/// buttons, in that order from the start side; the hidden icons' arrow and
/// the input indicator are both "normal" buttons, the arrow before the
/// apps' icons (`icons`) and the indicator after them. With neither icons
/// nor a second one to tell them apart, a lone one is the indicator when
/// there is a choice of input language (`language`), the arrow otherwise.
fn classify(buttons: &[(&str, RECT)], icons: &[RECT], language: bool) -> Vec<Option<Part>> {
    let left = end_on_left(buttons);
    // How far from the start side, whichever side that is.
    let along = |r: &RECT| if left { -r.left } else { r.left };
    let mut kinds = vec![None; buttons.len()];
    let mut order: Vec<usize> = (0..buttons.len()).collect();
    order.sort_by_key(|&i| along(&buttons[i].1));
    let mut omni = [Part::Network, Part::Volume, Part::Battery].into_iter();
    let mut normal = Vec::new();
    for &i in &order {
        let class = buttons[i].0;
        kinds[i] = match class {
            DESKTOP => Some(Part::Desktop),
            CLOCK => Some(Part::Clock),
            NORMAL => {
                normal.push(i);
                None
            }
            c if c.starts_with("SystemTray.AccentButton")
                || c.starts_with("SystemTray.OmniButton") =>
            {
                omni.next()
            }
            _ => None,
        };
    }
    let first_icon = icons.iter().map(&along).min();
    match (normal.as_slice(), first_icon) {
        ([], _) => {}
        (_, Some(first)) => {
            for &i in &normal {
                let before = along(&buttons[i].1) < first;
                if before && !kinds.contains(&Some(Part::HiddenIcons)) {
                    kinds[i] = Some(Part::HiddenIcons);
                } else if !before {
                    // The last one after the icons, nearest the network.
                    kinds.iter_mut().for_each(|k| {
                        if *k == Some(Part::Language) {
                            *k = None;
                        }
                    });
                    kinds[i] = Some(Part::Language);
                }
            }
        }
        ([only], None) => {
            kinds[*only] = Some(if language {
                Part::Language
            } else {
                Part::HiddenIcons
            });
        }
        ([first, .., last], None) => {
            kinds[*first] = Some(Part::HiddenIcons);
            kinds[*last] = Some(Part::Language);
        }
    }
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missed_reading_is_soon_tried_again_and_then_seldom() {
        let waits: Vec<Duration> = (1..=40).map(later).collect();
        assert_eq!(waits[0], Duration::from_millis(250));
        assert!(waits[..3].iter().sum::<Duration>() < Duration::from_secs(2));
        assert_eq!(waits[39], Duration::from_secs(30));
        assert_eq!(later(u32::MAX), Duration::from_secs(30));
        // Explorer that has just started answers after a few seconds, or
        // after twenty: what it shows is on the bar a second later.
        let mut passed = Duration::ZERO;
        for wait in waits {
            if passed > Duration::from_secs(25) {
                break;
            }
            assert!(wait <= Duration::from_secs(1), "{wait:?} at {passed:?}");
            passed += wait;
        }
        assert!(passed > Duration::from_secs(25));
    }

    fn rect(left: i32, width: i32) -> RECT {
        RECT {
            left,
            top: 1078,
            right: left + width,
            bottom: 1138,
        }
    }

    /// What a Windows 11 26H2 in Arabic says of two icons it shows, its
    /// taskbar 1920 wide: the taskbar's end is on the left, the places
    /// Windows gives are on the right.
    #[test]
    fn icons_are_found_on_a_right_to_left_windows() {
        let taskbar = RECT {
            left: 0,
            top: 1078,
            right: 1920,
            bottom: 1138,
        };
        let buttons = [rect(260, 40), rect(220, 40)];
        let said = vec![(1, rect(1620, 40)), (2, rect(1660, 40))];
        let found = placed(said.clone(), &buttons, true, Some(taskbar));
        assert_eq!(found, [(1, buttons[0]), (2, buttons[1])]);
        // A Windows that says where they are is taken at its word, and so is
        // one that runs from left to right.
        let right = vec![(1, buttons[0]), (2, buttons[1])];
        assert_eq!(placed(right.clone(), &buttons, true, Some(taskbar)), right);
        assert_eq!(placed(said.clone(), &buttons, false, Some(taskbar)), said);
    }

    #[test]
    fn empty_snapshots_do_not_force_redraws() {
        assert!(Snapshot::default() == Snapshot::default());
    }

    #[test]
    fn rejects_invalid_icon_image() {
        // SAFETY: No arguments; balanced by the thread's end.
        let _com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(decode(b"not a PNG icon").is_none());
    }

    /// This laptop's taskbar (Arabic, right to left), as UI Automation read
    /// it with the VANTA bar on: no promoted icon.
    #[test]
    fn the_taskbar_s_own_buttons_are_told_apart_right_to_left() {
        let buttons = [
            (NORMAL, rect(271, 40)),
            (NORMAL, rect(216, 55)),
            ("SystemTray.AccentButton", rect(181, 30)),
            ("SystemTray.OmniButtonCenter", rect(146, 30)),
            ("SystemTray.AccentButton", rect(106, 35)),
            (CLOCK, rect(20, 76)),
            (DESKTOP, rect(0, 15)),
        ];
        assert!(end_on_left(&buttons));
        assert_eq!(
            classify(&buttons, &[], true),
            [
                Some(Part::HiddenIcons),
                Some(Part::Language),
                Some(Part::Network),
                Some(Part::Volume),
                Some(Part::Battery),
                Some(Part::Clock),
                Some(Part::Desktop),
            ]
        );
    }

    /// Right to left with the show-desktop sliver and the clock turned off
    /// in Windows' settings: the arrow and the indicator were taken for each
    /// other. The same when they are told of still, with no size.
    #[test]
    fn the_arrow_and_the_indicator_are_told_apart_without_the_sliver_and_the_clock() {
        let shown = [
            (NORMAL, rect(235, 40)),
            (NORMAL, rect(180, 55)),
            ("SystemTray.AccentButton", rect(145, 30)),
            ("SystemTray.OmniButtonRight", rect(110, 30)),
        ];
        let mut told = shown.to_vec();
        told.extend([(CLOCK, rect(2560, 0)), (DESKTOP, rect(2560, 0))]);
        for buttons in [&shown[..], &told[..]] {
            assert!(end_on_left(buttons));
            assert_eq!(
                classify(buttons, &[], true)[..2],
                [Some(Part::HiddenIcons), Some(Part::Language)]
            );
        }
        // The same from left to right.
        let mirrored = |r: RECT| rect(2560 - r.right, r.right - r.left);
        let ltr: Vec<_> = shown.iter().map(|&(c, r)| (c, mirrored(r))).collect();
        assert!(!end_on_left(&ltr));
        assert_eq!(
            classify(&ltr, &[], true)[..2],
            [Some(Part::HiddenIcons), Some(Part::Language)]
        );
    }

    /// The lab VM's taskbar (Arabic, 100 %): OneDrive promoted between the
    /// arrow and the indicator; no battery.
    #[test]
    fn the_arrow_comes_before_the_icons_and_the_indicator_after() {
        let buttons = [
            (NORMAL, rect(208, 32)),
            (NORMAL, rect(132, 44)),
            ("SystemTray.AccentButton", rect(104, 24)),
            ("SystemTray.OmniButtonRight", rect(76, 24)),
            (CLOCK, rect(16, 52)),
            (DESKTOP, rect(0, 12)),
        ];
        assert_eq!(
            classify(&buttons, &[rect(176, 32)], false),
            [
                Some(Part::HiddenIcons),
                Some(Part::Language),
                Some(Part::Network),
                Some(Part::Volume),
                Some(Part::Clock),
                Some(Part::Desktop),
            ]
        );
    }

    #[test]
    fn left_to_right_the_start_side_is_on_the_left() {
        let buttons = [
            (DESKTOP, rect(1905, 15)),
            (CLOCK, rect(1820, 76)),
            ("SystemTray.AccentButton", rect(1700, 30)),
            ("SystemTray.OmniButtonRight", rect(1735, 30)),
            (NORMAL, rect(1600, 40)),
        ];
        assert!(!end_on_left(&buttons));
        assert_eq!(
            classify(&buttons, &[], false),
            [
                Some(Part::Desktop),
                Some(Part::Clock),
                Some(Part::Network),
                Some(Part::Volume),
                Some(Part::HiddenIcons),
            ]
        );
        assert_eq!(classify(&buttons, &[], true)[4], Some(Part::Language));
    }

    /// Windows says the arrow's place for each icon behind it.
    #[test]
    fn an_icon_in_no_icon_s_button_is_behind_the_arrow() {
        let (arrow, out) = (rect(300, 40), rect(340, 40));
        let places = [(9, arrow), (4, out), (7, arrow), (9, arrow)];
        assert_eq!(behind_the_arrow(&places, &[out]), [7, 9]);
        assert!(behind_the_arrow(&places[1..2], &[out]).is_empty());
    }

    /// Each button of the hidden icons' box is an icon Windows keeps a record
    /// of, in the same order; where the two lists differ, none is taken for
    /// another.
    #[test]
    fn the_box_s_buttons_are_the_icons_behind_the_arrow() {
        let known = [(70, "Driver"), (71, ""), (72, "Player")];
        let of = |names: &[&str]| in_the_box(&known, names);
        // A tooltip changes: the order tells.
        assert_eq!(
            of(&["Driver", "Cloud - up to date", "Player: a song"]),
            [
                (Some(70), Some(0)),
                (Some(71), Some(1)),
                (Some(72), Some(2))
            ]
        );
        // One that is not in Windows' list of the order yet.
        let late = [(71, "Cloud"), (72, "Player"), (70, "Driver")];
        assert_eq!(
            in_the_box(&late, &["Driver", "Cloud: busy", "Player"]),
            [
                (Some(70), Some(0)),
                (Some(71), Some(1)),
                (Some(72), Some(2))
            ]
        );
        // One of a program nothing is known of among them.
        assert_eq!(
            of(&["Driver", "Cloud", "Who?", "Player"]),
            [
                (Some(70), Some(0)),
                (None, Some(1)),
                (None, Some(2)),
                (Some(72), Some(3)),
            ]
        );
        // One not in the box yet, or not any more.
        assert_eq!(
            of(&["Player", "Cloud"]),
            [(Some(72), Some(0)), (None, Some(1))]
        );
        assert_eq!(in_the_box(&[], &["Who?"]), [(None, Some(0))]);
        // A box that cannot be read.
        assert_eq!(in_the_box(&[(70, "Driver")], &[]), [(Some(70), None)]);
    }

    #[test]
    fn a_lone_arrow_after_no_icon_is_not_taken_for_the_indicator() {
        let buttons = [(NORMAL, rect(300, 40)), (DESKTOP, rect(0, 12))];
        assert_eq!(classify(&buttons, &[], false)[0], Some(Part::HiddenIcons));
        // Icons, and the only normal button before them: the arrow.
        assert_eq!(
            classify(&buttons, &[rect(250, 32)], true)[0],
            Some(Part::HiddenIcons)
        );
    }

    /// Reads this desktop's taskbar. Prints only which of its own buttons
    /// it has, where, and how many icons are promoted, never whose.
    #[test]
    #[ignore = "reads the taskbar of the signed-in desktop"]
    fn the_taskbar_s_own_buttons_read_here() {
        let watch = Watch::new(0, 0).expect("the worker starts");
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            let snapshot = watch.snapshot();
            if snapshot.part(Part::Clock).is_some() {
                for part in [
                    Part::HiddenIcons,
                    Part::Language,
                    Part::Network,
                    Part::Volume,
                    Part::Battery,
                    Part::Clock,
                    Part::Desktop,
                ] {
                    println!("{part:?}: {:?}", snapshot.place(part));
                }
                println!("promoted icons: {}", snapshot.icons().len());
                let (hidden, tucked) = (snapshot.hidden(), snapshot.tucked());
                let known = hidden.iter().filter(|i| tucked.contains(&i.id));
                println!("hidden: {}, known: {}", hidden.len(), known.count());
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("no button of the taskbar was read");
    }
}
