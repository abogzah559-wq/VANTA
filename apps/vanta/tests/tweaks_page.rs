//! The Tweaks page (`07` P2) with states given in place of Windows'
//! ([`vanta::home::tweaks::use_states`]): nothing here reads or changes
//! Windows (the lab VM's test in `elevated.rs` does). Windows of their
//! own, off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use vanta::home::extras::{self, Extra};
use vanta::home::pages;
use vanta::home::settings::{Place, SettingsWindow};
use vanta::home::toasts;
use vanta::home::tweaks::{self, Standing};
use vanta::i18n::tr;
use vanta_core::tweaks::{catalog, Chip};
use vanta_ui::clip;
use vanta_ui::layout::{Direction, NodeId};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Checked, Role, Widget};
use vanta_ui::window::Window;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// A state for each tweak this PC offers, in turn: applied by VANTA,
/// not applied, not applied, applied by Windows, not applied, changed
/// elsewhere, not applied.
fn given() -> HashMap<&'static str, (bool, bool)> {
    catalog::all()
        .into_iter()
        .filter(|t| t.shows())
        .enumerate()
        .map(|(i, t)| {
            let state = match i % 7 {
                0 => (true, true),
                3 => (true, false),
                5 => (false, true),
                _ => (false, false),
            };
            (t.id, state)
        })
        .collect()
}

/// Ends the given states when dropped, whatever happens.
struct Given;

impl Given {
    fn new() -> Given {
        tweaks::use_states(Some(given()));
        Given
    }
}

impl Drop for Given {
    fn drop(&mut self) {
        tweaks::use_states(None);
    }
}

/// The Tweaks page in a window of its own, off the screen, once its
/// states are read.
fn page(ui: &Rc<Ui>, theme: Theme, direction: Direction, scale: Option<f32>) -> SettingsWindow {
    let _ = scale;
    let s = SettingsWindow::new(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::tweaks(),
            collapsed: false,
        },
        tweaks::content(),
    )
    .unwrap();
    s.window().show(false);
    ui.run_until(|| tweaks::listed().is_some(), Duration::from_secs(10))
        .unwrap();
    // Built again with them.
    let view = s.view().clone();
    let first = catalog::all()
        .into_iter()
        .find(|t| t.shows())
        .map(|t| tr(t.title).to_owned())
        .unwrap();
    ui.run_until(
        move || {
            view.snapshot()
                .is_some_and(|snap| snap.elements.iter().any(|e| e.access.name == first))
        },
        Duration::from_secs(10),
    )
    .unwrap();
    settle(ui);
    s
}

/// Each element shown: its role, name, description, whether it is on.
fn shown(s: &SettingsWindow) -> Vec<(Role, String, String, Option<Checked>)> {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .map(|e| {
            (
                e.access.role,
                e.access.name,
                e.access.description,
                e.access.checked,
            )
        })
        .collect()
}

/// The switches under the heading `group`, to the next heading: each
/// tweak's title, and whether it is on.
fn group(s: &SettingsWindow, group: &str) -> Vec<(String, bool)> {
    let all = shown(s);
    let Some(at) = all
        .iter()
        .position(|(role, name, _, _)| *role == Role::Heading && name == group)
    else {
        return Vec::new();
    };
    all[at + 1..]
        .iter()
        .take_while(|(role, _, _, _)| *role != Role::Heading)
        .filter(|(role, _, _, _)| *role == Role::Switch)
        .map(|(_, name, _, on)| (name.clone(), *on == Some(Checked::On)))
        .collect()
}

fn node(s: &SettingsWindow, role: Role, name: &str) -> NodeId {
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.role == role && e.access.name == name)
        .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        .access
        .node
}

fn has(s: &SettingsWindow, role: Role, name: &str) -> bool {
    shown(s).iter().any(|(r, n, _, _)| *r == role && n == name)
}

/// Scrolls the page until `node` is in view.
///
/// A page made again meanwhile (a thread's answer came) has another of the
/// same role and name in its place: that one is followed, and given back.
fn into_view(ui: &Rc<Ui>, s: &SettingsWindow, mut node: NodeId) -> NodeId {
    let elements = || s.view().snapshot().expect("the page is shown").elements;
    let first = (elements().into_iter())
        .find(|e| e.access.node == node)
        .expect("the element is on the page")
        .access;
    for _ in 0..30 {
        let scroll = s.frame(pages::tweaks()).unwrap().scroll().clone();
        let all = elements();
        let it = (all.iter().find(|e| e.access.node == node))
            .or_else(|| {
                all.iter()
                    .find(|e| e.access.role == first.role && e.access.name == first.name)
            })
            .expect("the element is on the page");
        node = it.access.node;
        let r = it.rect;
        let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
        if r.y >= area.y && r.y + r.h <= area.y + area.h {
            return node;
        }
        let offset = scroll.state().offset.1;
        scroll.scroll_to((0.0, (offset + r.y - area.y - 120.0).max(0.0)), false);
        settle(ui);
        wait(ui, 100);
    }
    node
}

/// A click in the middle of `node`, where the window shows it.
fn click_node(s: &SettingsWindow, node: NodeId) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    let r = s
        .view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.node == node)
        .expect("the element is shown")
        .rect;
    let k = s.window().scale();
    let x = ((r.x + r.w / 2.0) * k).round() as i32;
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    let at = ((y as u16 as isize) << 16) | (x as u16 as isize);
    let hwnd = s.window().hwnd().unwrap();
    for (msg, keys) in [(WM_MOUSEMOVE, 0), (WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(LPARAM(at))) };
    }
}

/// The key `vk` pressed on `window`, as a keyboard does.
fn key(window: &Window, vk: usize) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let hwnd = window.hwnd().unwrap();
    for (msg, l) in [(WM_KEYDOWN, 1), (WM_KEYUP, 0xC000_0001_u32 as isize)] {
        // SAFETY: a message to a live window of this thread.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(vk)), Some(LPARAM(l))) };
    }
}

/// Types `text` into what has the keys in `window`.
fn type_into(window: &Window, text: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHAR};
    let hwnd = window.hwnd().unwrap();
    for c in text.encode_utf16() {
        // SAFETY: a message to a live window of this thread.
        unsafe { SendMessageW(hwnd, WM_CHAR, Some(WPARAM(usize::from(c))), Some(LPARAM(1))) };
    }
}

/// Clicks the element `name` of `role`, brought into view first, and
/// waits for what it starts.
fn click(ui: &Rc<Ui>, s: &SettingsWindow, role: Role, name: &str) {
    let n = into_view(ui, s, node(s, role, name));
    click_node(s, n);
    ui.run_until(|| !tweaks::busy(), Duration::from_secs(10))
        .unwrap();
    wait(ui, 200);
    settle(ui);
}

fn standing(id: &str) -> Standing {
    tweaks::listed()
        .unwrap()
        .into_iter()
        .find(|(i, _)| *i == id)
        .unwrap()
        .1
}

#[test]
fn every_offered_tweak_shows_in_its_kind_with_its_state() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _given = Given::new();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, None);
    let offered: Vec<_> = catalog::all().into_iter().filter(|t| t.shows()).collect();
    let mut seen = 0;
    for chip in Chip::ALL {
        let mine: Vec<(String, bool)> = offered
            .iter()
            .filter(|t| t.chip() == chip)
            .map(|t| {
                let (on, _) = given()[t.id];
                (t.title.to_owned(), on)
            })
            .collect();
        assert_eq!(group(&s, chip.title()), mine, "{chip:?}");
        seen += mine.len();
    }
    assert_eq!(seen, offered.len());
    // Each row says its state, its risk and what it waits for: the texts
    // on its switch's line, from its start.
    let all = s.view().snapshot().unwrap().elements;
    for t in &offered {
        let switch = all
            .iter()
            .find(|e| e.access.role == Role::Switch && e.access.name == t.title)
            .unwrap();
        let middle = switch.rect.y + switch.rect.h / 2.0;
        let (on, applied) = given()[t.id];
        let state = if on {
            "Applied"
        } else if applied {
            "Changed elsewhere"
        } else {
            "Not applied"
        };
        // Its risk, what it waits for, then its state by the switch.
        let mut badges = vec![t.risk.title()];
        if let Some(w) = tweaks::restart_words(t.restart) {
            badges.push(w);
        }
        badges.push(state);
        let mut beside: Vec<_> = all
            .iter()
            .filter(|e| {
                e.access.role == Role::Text && (e.rect.y + e.rect.h / 2.0 - middle).abs() < 2.0
            })
            .collect();
        beside.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
        let after: Vec<&str> = beside.iter().map(|e| e.access.name.as_str()).collect();
        assert_eq!(after, badges, "{}", t.id);
        assert_eq!(switch.access.description, t.what, "{}", t.id);
    }
    s.window().close();
}

#[test]
fn the_search_and_the_chips_narrow_the_list() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _given = Given::new();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, None);
    // Games only.
    click(&ui, &s, Role::ToggleButton, "Games");
    assert!(!group(&s, "Games").is_empty());
    assert!(group(&s, "Privacy").is_empty());
    // And applied only.
    click(&ui, &s, Role::ToggleButton, "Applied");
    let games = group(&s, "Games");
    assert!(
        !games.is_empty() && games.iter().all(|(_, on)| *on),
        "{games:?}"
    );
    click(&ui, &s, Role::ToggleButton, "Applied");
    click(&ui, &s, Role::ToggleButton, "Games");
    // A word of a title.
    let dvr = catalog::find("game_dvr_off").unwrap();
    let search = node(&s, Role::Edit, "Search tweaks");
    let search = into_view(&ui, &s, search);
    click_node(&s, search);
    type_into(s.window(), dvr.title);
    settle(&ui);
    wait(&ui, 200);
    let switches: Vec<String> = shown(&s)
        .into_iter()
        .filter(|(r, _, _, _)| *r == Role::Switch)
        .map(|(_, n, _, _)| n)
        .collect();
    assert_eq!(switches, [dvr.title]);
    // Nothing: the empty state, whose action shows every tweak again.
    type_into(s.window(), " zzz");
    settle(&ui);
    wait(&ui, 200);
    assert!(has(&s, Role::Text, "No tweak matches."));
    click(&ui, &s, Role::Button, "Show every tweak");
    assert!(!has(&s, Role::Text, "No tweak matches."));
    assert!(!group(&s, "Privacy").is_empty());
    s.window().close();
}

/// A data folder of the test's own (`VANTA_DATA_DIR`), and the extras only
/// saying what they would do: nothing listens to the mouse, and no taskbar
/// changes.
struct Extras {
    dir: std::path::PathBuf,
    before: Option<std::ffi::OsString>,
}

impl Extras {
    fn new() -> Extras {
        let dir = std::env::temp_dir().join(format!("vanta-extras-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        extras::use_fake(true);
        extras::follow();
        Extras { dir, before }
    }

    fn saved(&self) -> vanta_core::settings::Settings {
        vanta_core::settings::load_settings(&self.dir)
    }
}

impl Drop for Extras {
    fn drop(&mut self) {
        extras::use_fake(false);
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The handy extras stand after Interface's tweaks; each switch is saved
/// and followed at once, and the chips and "Undo all" know they are not
/// Windows' settings.
#[test]
fn the_handy_extras_are_saved_and_followed_at_once() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _given = Given::new();
    let lab = Extras::new();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, None);
    let headings: Vec<String> = shown(&s)
        .into_iter()
        .filter(|(r, _, _, _)| *r == Role::Heading)
        .map(|(_, n, _, _)| n)
        .collect();
    let at = headings.iter().position(|h| h == "Interface").unwrap();
    assert_eq!(headings[at + 1], extras::GROUP, "{headings:?}");
    // As VANTA comes: only the wheel's volume, as 0.1.0.
    let want: Vec<(String, bool)> = Extra::ALL
        .into_iter()
        .map(|e| (e.title().to_owned(), e == Extra::VolumeWheel))
        .collect();
    assert_eq!(group(&s, extras::GROUP), want);
    assert!(extras::doing().mouse.volume_wheel);

    for e in Extra::ALL {
        click(&ui, &s, Role::Switch, e.title());
        assert_eq!(e.on(&lab.saved()), e != Extra::VolumeWheel, "{e:?}");
    }
    let doing = extras::doing();
    assert!(!doing.mouse.volume_wheel && doing.mouse.middle_close && doing.hide_filled);
    assert!(doing.mouse.alt_drag && doing.mouse.wheel_opacity);

    // The windows that stick: chosen from the keyboard.
    let stick = node(&s, Role::ComboBox, extras::STICK);
    let stick = into_view(&ui, &s, stick);
    s.window().focus(Some(stick), Some(true));
    settle(&ui);
    key(s.window(), 0x28);
    wait(&ui, 200);
    settle(&ui);
    assert_eq!(vanta::window_snap::current().mode, extras::MODES[1].0);

    // Applied and Games: none of them; Applied alone: those on.
    click(&ui, &s, Role::ToggleButton, "Applied");
    let on: Vec<String> = group(&s, extras::GROUP)
        .into_iter()
        .map(|(n, _)| n)
        .collect();
    let all: Vec<String> = Extra::ALL[1..].iter().map(|e| e.title().into()).collect();
    assert_eq!(on, all);
    click(&ui, &s, Role::ToggleButton, "Games");
    assert!(group(&s, extras::GROUP).is_empty());
    s.window().close();
}

#[test]
fn a_switch_applies_its_tweak_and_undo_all_takes_every_one_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _given = Given::new();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, None);
    let off = catalog::all()
        .into_iter()
        .filter(|t| t.shows())
        .find(|t| given()[t.id] == (false, false))
        .unwrap();
    click(&ui, &s, Role::Switch, off.title);
    assert_eq!(standing(off.id), Standing::Applied);
    ui.run_until(|| has(&s, Role::Switch, off.title), Duration::from_secs(5))
        .unwrap();
    assert!(group(&s, off.chip().title()).contains(&(off.title.to_owned(), true)));
    // Undo all, confirmed: nothing VANTA applied is left.
    click(&ui, &s, Role::Button, "Undo all");
    ui.run_until(tweaks::asking, Duration::from_secs(5))
        .unwrap();
    settle(&ui);
    assert!(has(&s, Role::Dialog, "Undo every tweak?") || has(&s, Role::Button, "Cancel"));
    let undo: Vec<NodeId> = s
        .view()
        .snapshot()
        .unwrap()
        .elements
        .into_iter()
        .filter(|e| e.access.role == Role::Button && e.access.name == "Undo all")
        .map(|e| e.access.node)
        .collect();
    // The dialog's is the last.
    click_node(&s, *undo.last().unwrap());
    ui.run_until(
        || !tweaks::busy() && !tweaks::asking(),
        Duration::from_secs(10),
    )
    .unwrap();
    wait(&ui, 200);
    for (id, state) in tweaks::listed().unwrap() {
        let (on, applied) = given()[id];
        if applied {
            assert_eq!(state, Standing::NotApplied, "{id}");
        } else if on {
            assert_eq!(state, Standing::Applied, "{id}");
        }
    }
    s.window().close();
}

#[test]
fn recommended_lists_the_safe_set_not_yet_applied_to_tick() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let _given = Given::new();
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr, None);
    let left: Vec<_> = catalog::recommended()
        .into_iter()
        .filter(|t| !given()[t.id].0)
        .collect();
    assert!(left.len() >= 2, "{}", left.len());
    click(&ui, &s, Role::Button, "Recommended tweaks");
    ui.run_until(tweaks::asking, Duration::from_secs(5))
        .unwrap();
    settle(&ui);
    let ticks: Vec<(String, Option<Checked>)> = shown(&s)
        .into_iter()
        .filter(|(r, _, _, _)| *r == Role::CheckBox)
        .map(|(_, n, _, c)| (n, c))
        .collect();
    let want: Vec<(String, Option<Checked>)> = left
        .iter()
        .map(|t| (t.title.to_owned(), Some(Checked::On)))
        .collect();
    assert_eq!(ticks, want);
    // One unticked; the rest applied.
    let spared = &left[0];
    click_node(&s, node(&s, Role::CheckBox, spared.title));
    settle(&ui);
    let apply = format!("Apply {} tweaks", left.len() - 1);
    let apply = if left.len() == 2 {
        "Apply 1 tweak".to_owned()
    } else {
        apply
    };
    click_node(&s, node(&s, Role::Button, &apply));
    ui.run_until(
        || !tweaks::busy() && !tweaks::asking(),
        Duration::from_secs(10),
    )
    .unwrap();
    wait(&ui, 200);
    for t in &left {
        let want = if t.id == spared.id {
            Standing::NotApplied
        } else {
            Standing::Applied
        };
        assert_eq!(standing(t.id), want, "{}", t.id);
    }
    s.window().close();
}

/// `02` §12: no text clipped at 85, 100 and 150 % in English or Arabic,
/// the dialog open too.
#[test]
fn no_text_is_clipped_at_any_scale_in_either_language() {
    let _only = common::exclusive();
    let _given = Given::new();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut clipped = Vec::new();
    for arabic in [false, true] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        for scale in [0.85f32, 1.0, 1.5] {
            let s = SettingsWindow::at_scale(
                &ui,
                Theme::Dark,
                direction,
                Some(common::offscreen()),
                Place {
                    page: pages::tweaks(),
                    collapsed: false,
                },
                tweaks::content(),
                scale,
            )
            .unwrap();
            s.window().show(false);
            ui.run_until(|| tweaks::listed().is_some(), Duration::from_secs(10))
                .unwrap();
            wait(&ui, 400);
            settle(&ui);
            let mut look = |what: &str| {
                let scroll = s.frame(pages::tweaks()).unwrap().scroll().clone();
                let mut y = 0.0;
                loop {
                    scroll.scroll_to((0.0, y), false);
                    settle(&ui);
                    clip::watch(true);
                    ui.surfaces().redraw_all().unwrap();
                    let drawn = clip::take();
                    clip::watch(false);
                    for d in drawn.iter().filter(|d| d.clipped(scale)) {
                        clipped.push(format!(
                            "{} {:.0} % {what}: {:?}{}",
                            if arabic { "ar" } else { "en" },
                            scale * 100.0,
                            d.text,
                            if d.cut { " cut" } else { "" }
                        ));
                    }
                    let state = scroll.state();
                    if state.offset.1 + 1.0 >= state.extent.h - state.viewport.h || y > 40_000.0 {
                        break;
                    }
                    y += state.viewport.h * 0.8;
                }
            };
            look("page");
            // And the recommended dialog over it.
            let n = node(&s, Role::Button, tr("Recommended tweaks"));
            click_node(&s, n);
            ui.run_until(tweaks::asking, Duration::from_secs(5))
                .unwrap();
            wait(&ui, 400);
            settle(&ui);
            clip::watch(true);
            ui.surfaces().redraw_all().unwrap();
            let drawn = clip::take();
            clip::watch(false);
            for d in drawn.iter().filter(|d| d.clipped(scale)) {
                clipped.push(format!(
                    "{} {:.0} % dialog: {:?}{}",
                    if arabic { "ar" } else { "en" },
                    scale * 100.0,
                    d.text,
                    if d.cut { " cut" } else { "" }
                ));
            }
            click_node(&s, node(&s, Role::Button, tr("Cancel")));
            ui.run_until(|| !tweaks::asking(), Duration::from_secs(5))
                .unwrap();
            s.window().close();
            wait(&ui, 100);
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    clipped.sort();
    clipped.dedup();
    assert!(
        clipped.is_empty(),
        "{} clipped:\n{}",
        clipped.len(),
        clipped.join("\n")
    );
}

/// The gate's pictures (`02` §12): the page at its top, further down, the
/// handy extras, narrowed to nothing, and the recommended dialog, in each
/// look.
#[test]
#[ignore = "pictures for the design gate: VANTA_SHOTS names a folder"]
fn tweaks_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let _given = Given::new();
    let _extras = Extras::new();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        tweaks::use_states(Some(given()));
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction, None);
        wait(&ui, 400);
        let shot = |name: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/tweaks-{look}{name}.bmp"), image.bmp()).unwrap();
        };
        shot("");
        let scroll = s.frame(pages::tweaks()).unwrap().scroll().clone();
        scroll.scroll_to((0.0, 900.0), false);
        settle(&ui);
        wait(&ui, 300);
        shot("-down");
        into_view(&ui, &s, node(&s, Role::ComboBox, tr(extras::STICK)));
        // Its whole group: the rows above it too.
        scroll.scroll_to((0.0, scroll.state().offset.1 - 400.0), false);
        settle(&ui);
        wait(&ui, 300);
        shot("-extras");
        // The sticking windows' list, open.
        click_node(&s, node(&s, Role::ComboBox, tr(extras::STICK)));
        settle(&ui);
        wait(&ui, 400);
        // It is a window of its own.
        for popup in common::owned(s.window().hwnd().unwrap()) {
            let image = common::capture(popup, false).unwrap();
            std::fs::write(format!("{dir}/stick-{look}.bmp"), image.bmp()).unwrap();
        }
        key(s.window(), 0x1B);
        settle(&ui);
        // The keep-on-top shortcut's toast, for a short name and a long.
        for (i, (on, name)) in [
            (true, "notes.txt - Notepad"),
            (
                false,
                "A very long name of a document, as some programs write it",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            toasts::show(&ui, extras::kept(on, name)).unwrap();
            wait(&ui, 600);
            let host = toasts::host_window().unwrap().hwnd().unwrap();
            for popup in common::owned(host) {
                let image = common::capture(popup, false).unwrap();
                std::fs::write(format!("{dir}/toast-{look}-{i}.bmp"), image.bmp()).unwrap();
            }
            toasts::let_go();
        }
        scroll.scroll_to((0.0, 0.0), false);
        settle(&ui);
        click(&ui, &s, Role::Button, tr("Recommended tweaks"));
        ui.run_until(tweaks::asking, Duration::from_secs(5))
            .unwrap();
        settle(&ui);
        wait(&ui, 400);
        shot("-recommended");
        click_node(&s, node(&s, Role::Button, tr("Cancel")));
        settle(&ui);
        wait(&ui, 300);
        let search = node(&s, Role::Edit, tr("Search tweaks"));
        click_node(&s, search);
        type_into(s.window(), "zzz");
        settle(&ui);
        wait(&ui, 300);
        shot("-none");
        s.window().close();
        wait(&ui, 100);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}
