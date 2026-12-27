//! The Apps page (`07` P1): the apps in test shortcuts in a temporary
//! folder (never the PC's own, `07` P1), grouped by where they show,
//! searched and filtered (P1.1), a look put on all of them and taken off
//! (P1.6), one app's icon edited (P1.3) from a picture chosen, dropped or
//! pasted (P1.4). Windows of their own, off the screen.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use vanta::app_list::Folders;
use vanta::home::pages;
use vanta::home::settings::{Place, SettingsWindow};
use vanta_ui::layout::{Direction, NodeId};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{Role, Widget};
use vanta_ui::window::Window;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_HOME, VK_RIGHT};

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
}

/// The programs the test shortcuts open: Windows' own, there on every PC.
const START: [(&str, &str); 10] = [
    ("Notepad", "notepad.exe"),
    ("Character Map", "charmap.exe"),
    ("Command Prompt", "cmd.exe"),
    ("Task Manager", "Taskmgr.exe"),
    ("Magnifier", "magnify.exe"),
    ("On-Screen Keyboard", "osk.exe"),
    ("Control Panel", "control.exe"),
    ("Console", "mmc.exe"),
    ("System Information", "msinfo32.exe"),
    ("DirectX Diagnostic Tool", "dxdiag.exe"),
];

fn system(program: &str) -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    format!(r"{windows}\System32\{program}")
}

/// A shortcut at `at` opening `target`.
fn link(at: &Path, target: &str) {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM on this thread (already there: the call says so and
    // changes nothing); the objects are owned here and the strings outlive
    // each call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(at.as_os_str()), true)
            .unwrap();
    }
}

/// Test shortcuts in a temporary folder: two on the desktop with a program
/// file and a web address, one pinned to the taskbar, ten in Start, and a
/// Steam game; removed when dropped.
struct Shortcuts(PathBuf);

impl Shortcuts {
    fn new(what: &str) -> Shortcuts {
        // No look put on, whatever a test before left.
        let data = vanta_core::paths::data_dir().unwrap();
        let mut s = vanta_core::settings::load_settings(&data);
        s.app_look = vanta_core::app_look::AppLook::default();
        s.app_look_drawn = None;
        vanta_core::settings::persist_settings(&data, &s).unwrap();
        let root = std::env::temp_dir().join(format!("vanta-apps-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (desk, pins, start) = (root.join("desk"), root.join("pins"), root.join("start"));
        for d in [&desk, &pins, &start] {
            std::fs::create_dir_all(d).unwrap();
        }
        for (name, program) in START {
            link(&start.join(format!("{name}.lnk")), &system(program));
        }
        link(&desk.join("Notepad.lnk"), &system("notepad.exe"));
        link(&desk.join("Map.lnk"), &system("charmap.exe"));
        std::fs::copy(system("where.exe"), desk.join("Finder.exe")).unwrap();
        std::fs::write(
            desk.join("Weather.url"),
            "[InternetShortcut]\r\nURL=https://example.com/\r\n",
        )
        .unwrap();
        link(&pins.join("Notepad.lnk"), &system("notepad.exe"));
        let apps = root.join("steam").join("steamapps");
        std::fs::create_dir_all(apps.join("common").join("Spacewar")).unwrap();
        std::fs::write(
            apps.join("appmanifest_480.acf"),
            "\"AppState\"\n{\n\t\"name\"\t\t\"Spacewar\"\n\t\"installdir\"\t\t\"Spacewar\"\n}\n",
        )
        .unwrap();
        Shortcuts(root)
    }

    fn folders(&self) -> Folders {
        Folders {
            desktops: vec![(self.0.join("desk"), false)],
            taskbar: Some(self.0.join("pins")),
            starts: vec![(self.0.join("start"), false)],
            steam: Some(self.0.join("steam")),
            ..Folders::default()
        }
    }
}

impl Drop for Shortcuts {
    fn drop(&mut self) {
        vanta::home::apps::read_from(None);
        vanta::home::apps_looks::use_place(None);
        vanta::home::apps_looks::use_mode(None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A shortcut's icon as it names it (empty: its program's own).
fn icon_at(path: &Path) -> String {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM on this thread; the objects are owned here, the string
    // outlives the call and the out-params are live and of their sizes.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.cast::<IPersistFile>()
            .unwrap()
            .Load(&HSTRING::from(path.as_os_str()), STGM_READ)
            .unwrap();
        let mut buf = [0u16; 1024];
        let mut index = 0;
        link.GetIconLocation(&mut buf, &mut index).unwrap();
        let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..n])
    }
}

/// Where a look is put on the test shortcuts: folders beside them.
fn place(shortcuts: &Shortcuts) -> vanta::app_apply::Dirs {
    let dirs = vanta::app_apply::Dirs {
        data: shortcuts.0.join("data"),
        icons: shortcuts.0.join("icons"),
        kept: shortcuts.0.join("kept"),
        desktop: shortcuts.0.join("desk"),
    };
    for d in [&dirs.data, &dirs.icons, &dirs.kept] {
        std::fs::create_dir_all(d).unwrap();
    }
    dirs
}

/// The Apps page in a window of its own, off the screen, once its list is
/// read.
fn page(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> SettingsWindow {
    let s = SettingsWindow::new(
        ui,
        theme,
        direction,
        Some(common::offscreen()),
        Place {
            page: pages::apps(),
            collapsed: false,
        },
        vanta::home::apps::content(),
    )
    .unwrap();
    s.window().show(false);
    let view = s.view().clone();
    ui.run_until(
        move || {
            view.snapshot()
                .is_some_and(|snap| snap.elements.iter().any(|e| e.access.name == "Spacewar"))
        },
        Duration::from_secs(20),
    )
    .unwrap();
    settle(ui);
    s
}

/// Waits until the apps are read and the page is made again with them:
/// what it shows before that leaves it then.
fn listed(ui: &Rc<Ui>) {
    let read = ui
        .run_until(|| !vanta::home::apps::reading(), Duration::from_secs(20))
        .unwrap();
    assert!(read, "the apps were read");
    settle(ui);
    wait(ui, 100);
}

/// What the page shows: each element's role and name, in order.
fn shown(s: &SettingsWindow) -> Vec<(Role, String, String, bool)> {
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
                e.access.enabled,
            )
        })
        .collect()
}

/// The names of the rows under the heading `group`, to the next heading:
/// an app's row is a button (it opens the editor, P1.3), or text when its
/// icon cannot change. An app's row says where it is seen; "Show all"
/// and the window's own buttons are not apps'.
fn group(s: &SettingsWindow, group: &str) -> Vec<String> {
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
        .filter(|(role, name, caption, _)| {
            *role == Role::Text
                || (*role == Role::Button
                    && !caption.is_empty()
                    && name != vanta::i18n::tr("Show all"))
        })
        .map(|(_, name, _, _)| name.clone())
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

/// Scrolls the page until `node` is in view.
fn into_view(ui: &Rc<Ui>, s: &SettingsWindow, node: NodeId) {
    let scroll = s.frame(pages::apps()).unwrap().scroll().clone();
    for _ in 0..20 {
        let r = s
            .view()
            .snapshot()
            .and_then(|snap| snap.elements.into_iter().find(|e| e.access.node == node))
            .expect("the element is on the page")
            .rect;
        let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
        if r.y >= area.y && r.y + r.h <= area.y + area.h {
            return;
        }
        let offset = scroll.state().offset.1;
        scroll.scroll_to((0.0, (offset + r.y - area.y - 120.0).max(0.0)), false);
        settle(ui);
        wait(ui, 100);
    }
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

#[test]
fn every_app_shows_in_the_groups_it_is_seen_in() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("groups");
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert_eq!(
        group(&s, "Desktop"),
        ["Finder", "Map", "Notepad", "Weather"]
    );
    assert_eq!(group(&s, "Taskbar"), ["Notepad"]);
    assert_eq!(group(&s, "Games"), ["Spacewar"]);
    // Start: its first six by name (Character Map is named "Map", from
    // the desktop), then how many more, with "Show all".
    assert_eq!(
        group(&s, "Start menu"),
        [
            "Command Prompt",
            "Console",
            "Control Panel",
            "DirectX Diagnostic Tool",
            "Magnifier",
            "Map"
        ]
    );
    let more = shown(&s)
        .into_iter()
        .find(|(role, name, _, _)| *role == Role::Button && name == "Show all")
        .expect("Start has Show all");
    assert_eq!(more.2, "4 more apps");
    // The program file cannot change, and says why.
    let finder = shown(&s)
        .into_iter()
        .find(|(_, name, _, _)| name == "Finder")
        .unwrap();
    assert!(!finder.3);
    assert!(finder
        .2
        .starts_with("A program file shows the icon inside it."));

    let show_all = node(&s, Role::Button, "Show all");
    into_view(&ui, &s, show_all);
    click_node(&s, show_all);
    let view = s.view().clone();
    let whole = ui
        .run_until(
            move || {
                view.snapshot().is_some_and(|snap| {
                    snap.elements
                        .iter()
                        .any(|e| e.access.name == "Task Manager")
                })
            },
            Duration::from_secs(5),
        )
        .unwrap();
    assert!(whole, "Show all shows Start whole");
    assert_eq!(group(&s, "Start menu").len(), 10);
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

/// Scrolls the page until what is named `name` is near its top.
fn scroll_near(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let scroll = s.frame(pages::apps()).unwrap().scroll().clone();
    let r = s
        .view()
        .snapshot()
        .and_then(|snap| snap.elements.into_iter().find(|e| e.access.name == name))
        .unwrap_or_else(|| panic!("{name} is shown"))
        .rect;
    let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
    let offset = scroll.state().offset.1;
    scroll.scroll_to((0.0, (offset + r.y - area.y - 40.0).max(0.0)), false);
    settle(ui);
    wait(ui, 300);
}

/// The look cards' names, the chosen one marked.
fn cards(s: &SettingsWindow) -> Vec<(String, bool)> {
    let looks = vanta::home::apps_looks::tiles();
    s.view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .filter(|e| looks.iter().any(|t| t.node() == e.access.node))
        .map(|e| (e.access.name, e.access.selected == Some(true)))
        .collect()
}

/// Waits until every look card has its picture.
fn pictured(ui: &Rc<Ui>) {
    let done = || !vanta::home::apps_looks::drawing();
    assert!(ui.run_until(done, Duration::from_secs(60)).unwrap());
}

/// The right arrow, pressed and let go.
fn press_right(window: &Window) {
    press_key(window, VK_RIGHT);
}

/// `key`, pressed and let go.
fn press_key(window: &Window, key: VIRTUAL_KEY) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_KEYDOWN, WM_KEYUP, WM_SETFOCUS,
    };
    let hwnd = window.hwnd().unwrap();
    let key = WPARAM(usize::from(key.0));
    // SAFETY: messages to this thread's window, handled before the calls
    // return.
    unsafe {
        SendMessageW(hwnd, WM_SETFOCUS, None, None);
        SendMessageW(hwnd, WM_KEYDOWN, Some(key), Some(LPARAM(1)));
        SendMessageW(hwnd, WM_KEYUP, Some(key), Some(LPARAM(1 | (3 << 30))));
    }
}

/// Chooses the look card `name` and waits until it is on every app.
fn choose(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let card = node(s, Role::Button, name);
    into_view(ui, s, card);
    click_node(s, card);
    let want = name.to_owned();
    let done = ui
        .run_until(
            move || {
                !vanta::home::apps_looks::busy()
                    && vanta::i18n::tr(vanta::home::apps_looks::saved().look.name()) == want
            },
            Duration::from_secs(180),
        )
        .unwrap();
    assert!(done, "{name} went on");
    listed(ui);
}

#[test]
fn a_look_goes_on_every_app_and_comes_off() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("looks");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    let links: Vec<PathBuf> = ["desk", "pins", "start"]
        .iter()
        .flat_map(|d| std::fs::read_dir(shortcuts.0.join(d)).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "lnk"))
        .collect();
    assert_eq!(links.len(), 13);
    assert!(links.iter().all(|l| icon_at(l).is_empty()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    // Their pictures come from a thread, after the page.
    pictured(&ui);
    let drawn = vanta::home::apps_looks::drawn_looks();
    assert_eq!(drawn.len(), 6, "{drawn:?}");
    // Six cards, the apps' own icons chosen; Tinted's sliders wait for it.
    assert_eq!(
        cards(&s),
        [
            ("Original".to_owned(), true),
            ("Dark".to_owned(), false),
            ("Light".to_owned(), false),
            ("Clear glass".to_owned(), false),
            ("Smoked glass".to_owned(), false),
            ("Tinted".to_owned(), false),
        ]
    );
    let enabled = |name: &str| {
        shown(&s)
            .into_iter()
            .find(|(role, n, _, _)| *role == Role::Slider && n == name)
            .unwrap_or_else(|| panic!("no slider {name}"))
            .3
    };
    assert!(!["Hue", "Strength", "Brightness"].iter().any(|n| enabled(n)));

    // Dark: every shortcut shows a look's icon, from the icons' folder.
    choose(&ui, &s, "Dark");
    for l in &links {
        let icon = icon_at(l);
        assert!(
            Path::new(&icon).starts_with(&dirs.icons),
            "{} shows {icon}",
            l.display()
        );
    }
    // Every app that can; the program file and the game, with no shortcut
    // to show it on, are counted.
    let all = "On the desktop, in Start and on the taskbar · Apps with no shortcut to change: 2";
    assert_eq!(
        vanta::home::apps_looks::status().unwrap(),
        ("11 apps show the look".to_owned(), all.to_owned())
    );
    assert_eq!(cards(&s)[1], ("Dark".to_owned(), true));

    // Tinted: its sliders wake.
    choose(&ui, &s, "Tinted");
    assert!(["Hue", "Strength", "Brightness"].iter().all(|n| enabled(n)));
    // Its colour moved step by step (the slider keeps the keyboard though
    // the page is made again at each): a thread draws the card, the last
    // colour asked for in the end, and no other is kept.
    let hue = vanta::home::apps_looks::sliders()[0].node();
    into_view(&ui, &s, hue);
    s.window().focus(Some(hue), Some(true));
    let before = vanta::home::apps_looks::saved().tint.hue;
    for _ in 0..7 {
        press_right(s.window());
        wait(&ui, 15);
    }
    pictured(&ui);
    let look = vanta::home::apps_looks::saved();
    assert!(
        (look.tint.hue - before - 7.0).abs() < 0.5,
        "{:?}",
        look.tint
    );
    let tinted: Vec<String> = vanta::home::apps_looks::drawn_looks()
        .into_iter()
        .filter(|l| l.starts_with("tinted"))
        .collect();
    assert_eq!(tinted, [look.key(true).unwrap()]);
    ui.run_until(
        || !vanta::home::apps_looks::busy(),
        Duration::from_secs(180),
    )
    .unwrap();
    listed(&ui);
    assert!(links
        .iter()
        .all(|l| Path::new(&icon_at(l)).starts_with(&dirs.icons)));
    assert_eq!(
        vanta::home::apps_looks::status().unwrap(),
        ("11 apps show the look".to_owned(), all.to_owned())
    );

    // Original: each as it was, and no icon left behind.
    choose(&ui, &s, "Original");
    for l in &links {
        assert_eq!(icon_at(l), "", "{}", l.display());
    }
    vanta::app_apply::settle_now(&dirs);
    assert_eq!(std::fs::read_dir(&dirs.icons).unwrap().count(), 0);
    assert_eq!(
        vanta::home::apps_looks::status().unwrap().0,
        "Every app shows its own icon"
    );
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

/// A shortcut every user shares that could not be changed (the rights
/// declined; here another program holds it): the page says so, and the
/// look chosen again changes it. Before, every app was said to show the
/// look, and choosing it again did nothing.
#[test]
fn a_shared_shortcut_left_as_it_was_is_told_and_changed_by_choosing_again() {
    use std::os::windows::fs::OpenOptionsExt;
    use vanta::home::apps_looks::{busy, status, use_place};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("shared");
    let dirs = place(&shortcuts);
    let everyone = shortcuts.0.join("everyone");
    std::fs::create_dir_all(&everyone).unwrap();
    let theirs = everyone.join("Character Map.lnk");
    link(&theirs, &system("charmap.exe"));
    let mut folders = shortcuts.folders();
    folders.starts.push((everyone, true));
    vanta::home::apps::read_from(Some(folders.clone()));
    use_place(Some((dirs.clone(), folders)));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    // It may be read while it is held, not written nor replaced.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&theirs)
        .unwrap();
    choose(&ui, &s, "Dark");
    drop(held);
    assert_eq!(icon_at(&theirs), "");
    let (title, caption) = status().unwrap();
    assert_eq!(title, "10 apps show the look");
    assert_eq!(
        caption,
        "Apps with no shortcut to change: 2 · Apps whose shortcuts for every user did not change: 1. Choose the look again to change them."
    );

    let card = node(&s, Role::Button, "Dark");
    into_view(&ui, &s, card);
    click_node(&s, card);
    assert!(ui.run_until(busy, Duration::from_secs(5)).unwrap());
    assert!(ui.run_until(|| !busy(), Duration::from_secs(180)).unwrap());
    listed(&ui);
    assert!(
        Path::new(&icon_at(&theirs)).starts_with(&dirs.icons),
        "{}",
        icon_at(&theirs)
    );
    assert_eq!(status().unwrap().0, "11 apps show the look");
    choose(&ui, &s, "Original");
    assert_eq!(icon_at(&theirs), "");
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

/// Follow Windows: the icons are drawn anew when Windows changes its mode,
/// also when it does while a look is being put on, and stay as they are
/// once the switch is off.
#[test]
fn the_look_follows_windows_mode_until_it_is_turned_off() {
    use vanta::home::apps_looks::{busy, follow_mode, saved, use_mode, use_place};
    use vanta_core::app_look::Look;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("mode");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    use_place(Some((dirs, shortcuts.folders())));
    use_mode(Some(false));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let pin = shortcuts.0.join("pins").join("Notepad.lnk");
    let put_on = || {
        assert!(ui.run_until(|| !busy(), Duration::from_secs(180)).unwrap());
        listed(&ui);
        icon_at(&pin)
    };
    let switch = || {
        let switch = node(&s, Role::Switch, "Follow Windows");
        into_view(&ui, &s, switch);
        let before = saved().look;
        click_node(&s, switch);
        // What it does starts once the click is over.
        let turned = || saved().look != before;
        assert!(ui.run_until(turned, Duration::from_secs(5)).unwrap());
    };
    let worn = |name: &str| cards(&s).contains(&(name.to_owned(), true));

    switch();
    let light = put_on();
    assert_eq!(saved().look, Look::Auto);
    assert!(!light.is_empty() && worn("Light"), "{light}");
    // Windows turns dark: the dark look.
    use_mode(Some(true));
    follow_mode(&ui);
    assert!(busy(), "nothing put on when Windows turned dark");
    let dark = put_on();
    assert!(!dark.is_empty() && dark != light && worn("Dark"), "{dark}");
    // It turns light, and dark again before the light look is on: dark.
    use_mode(Some(false));
    follow_mode(&ui);
    assert!(busy());
    use_mode(Some(true));
    follow_mode(&ui);
    let after = put_on();
    assert!(worn("Dark"), "the change during the drawing was lost");
    assert_eq!(after, dark);
    // The switch off: the look stays, whatever Windows does.
    switch();
    assert_eq!(put_on(), dark);
    assert_eq!(saved().look, Look::Dark);
    use_mode(Some(false));
    follow_mode(&ui);
    assert!(!busy(), "a look was put on with the switch off");
    assert_eq!(put_on(), dark);
    choose(&ui, &s, "Original");
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

#[test]
fn the_search_and_the_chips_narrow_the_list() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("search");
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Light, Direction::Ltr);
    // Under the icon looks: brought into view first.
    let search = node(&s, Role::Edit, "Search apps");
    into_view(&ui, &s, search);
    click_node(&s, search);
    type_into(s.window(), "note");
    settle(&ui);
    wait(&ui, 100);
    assert_eq!(group(&s, "Desktop"), ["Notepad"]);
    assert_eq!(group(&s, "Taskbar"), ["Notepad"]);
    assert_eq!(group(&s, "Start menu"), ["Notepad"]);
    assert!(group(&s, "Games").is_empty(), "a group with none leaves");

    // Taskbar only.
    let taskbar = node(&s, Role::ToggleButton, "Taskbar");
    into_view(&ui, &s, taskbar);
    click_node(&s, taskbar);
    settle(&ui);
    assert!(group(&s, "Desktop").is_empty());
    assert_eq!(group(&s, "Taskbar"), ["Notepad"]);

    // Nothing matches: the empty state, whose action shows every app.
    into_view(&ui, &s, search);
    click_node(&s, search);
    type_into(s.window(), "zzz");
    settle(&ui);
    assert!(shown(&s)
        .iter()
        .any(|(_, name, _, _)| name == "No app matches."));
    let every = node(&s, Role::Button, "Show every app");
    into_view(&ui, &s, every);
    click_node(&s, every);
    settle(&ui);
    wait(&ui, 100);
    assert_eq!(group(&s, "Desktop").len(), 4);
    assert_eq!(group(&s, "Games"), ["Spacewar"]);
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

/// The search fills the rows again with other apps: a click opens the
/// editor of the app the row shows, not of the one it was built for (that
/// one's icon was changed).
#[test]
fn a_row_the_search_filled_opens_its_own_app() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("found");
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((place(&shortcuts), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Light, Direction::Ltr);
    let search = node(&s, Role::Edit, "Search apps");
    into_view(&ui, &s, search);
    click_node(&s, search);
    // The desktop's first row was built for Finder, whose icon cannot
    // change; its third for Notepad.
    type_into(s.window(), "note");
    settle(&ui);
    wait(&ui, 100);
    assert_eq!(group(&s, "Desktop"), ["Notepad"]);
    open_editor(&ui, &s, "Notepad");
    assert_eq!(
        vanta::home::apps_editor::app_name().as_deref(),
        Some("Notepad")
    );
    close_editor(&ui);
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The Apps page with the test shortcuts, dark and light, English and
/// Arabic, for the gate (`02` §12): its top (`apps-<look>`), under the look
/// cards (`-looks`), Dark going on the test shortcuts (`-busy`) and on
/// (`-on`), its end (`-end`) and with nothing found (`-none`).
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test apps_page apps_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn apps_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let shortcuts = Shortcuts::new("shots");
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        vanta::home::apps::read_from(Some(shortcuts.folders()));
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        pictured(&ui);
        wait(&ui, 400);
        let shot = |name: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/apps-{look}{name}.bmp"), image.bmp()).unwrap();
        };
        shot("");
        // Under the look cards: Follow Windows, Tinted's sliders, the state.
        let follow = vanta::i18n::tr("Follow Windows");
        scroll_near(&ui, &s, follow);
        shot("-looks");
        // Dark put on the test shortcuts (only those): under way, then on;
        // then the apps' own icons back.
        vanta::home::apps_looks::use_place(Some((place(&shortcuts), shortcuts.folders())));
        let dark = node(&s, Role::Button, vanta::i18n::tr("Dark"));
        into_view(&ui, &s, dark);
        click_node(&s, dark);
        ui.run_until(vanta::home::apps_looks::busy, Duration::from_secs(5))
            .unwrap();
        wait(&ui, 800);
        scroll_near(&ui, &s, follow);
        shot("-busy");
        ui.run_until(
            || !vanta::home::apps_looks::busy(),
            Duration::from_secs(180),
        )
        .unwrap();
        listed(&ui);
        scroll_near(&ui, &s, follow);
        shot("-on");
        choose(&ui, &s, vanta::i18n::tr("Original"));
        vanta::home::apps_looks::use_place(None);
        let scroll = s.frame(pages::apps()).unwrap().scroll().clone();
        scroll.scroll_to((0.0, 100_000.0), false);
        settle(&ui);
        wait(&ui, 300);
        shot("-end");
        scroll.scroll_to((0.0, 0.0), false);
        settle(&ui);
        let search = node(&s, Role::Edit, vanta::i18n::tr("Search apps"));
        into_view(&ui, &s, search);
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
    drop(shortcuts);
}

/// A dusk for the preview's wallpaper: the PC's own is not shown in the
/// gate's pictures.
fn dusk() -> vanta::icon_art::Canvas {
    let (w, h) = (320u32, 180u32);
    let mut rgba = Vec::new();
    for y in 0..h {
        let t = y as f32 / h as f32;
        for _ in 0..w {
            let mix = |a: f32, b: f32| (a + (b - a) * t).round() as u8;
            rgba.extend_from_slice(&[mix(32.0, 236.0), mix(44.0, 140.0), mix(96.0, 92.0), 255]);
        }
    }
    vanta::icon_art::Canvas::from_rgba8(w, h, &rgba).unwrap()
}

/// A picture for "Your image": a blue disc on white, as a downloaded logo.
fn logo(at: &Path) {
    let side = 200u32;
    let mut img = image::RgbaImage::new(side, side);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let d = (x as f32 - 100.0).hypot(y as f32 - 100.0);
        let t = (70.0 - d + 0.5).clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| (a + (b - a) * t).round() as u8;
        *p = image::Rgba([mix(255.0, 40.0), mix(255.0, 110.0), mix(255.0, 230.0), 255]);
    }
    img.save(at).unwrap();
}

/// The first row named `name` (an app's, which leads to its editor).
fn app_row(s: &SettingsWindow, name: &str) -> NodeId {
    node(s, Role::Button, name)
}

/// Opens the editor of the app named `name` and waits for its icon.
fn open_editor(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    let row = app_row(s, name);
    into_view(ui, s, row);
    click_node(s, row);
    ui.run_until(vanta::home::apps_editor::is_open, Duration::from_secs(10))
        .unwrap();
    ui.run_until(
        || vanta::home::apps_editor::preview_pixels().is_some(),
        Duration::from_secs(20),
    )
    .unwrap();
    settle(ui);
}

/// Scrolls the editor until `node` is at the top of its scroll.
fn sheet_into_view(ui: &Rc<Ui>, s: &SettingsWindow, node: NodeId) {
    let scroll = vanta::home::apps_editor::scroll()
        .or_else(vanta::home::apps_suggest::scroll)
        .expect("a sheet is open");
    let r = s
        .view()
        .snapshot()
        .and_then(|snap| snap.elements.into_iter().find(|e| e.access.node == node))
        .expect("the element is in the editor")
        .rect;
    let area = s.view().with_tree(|t| t.absolute(scroll.node())).unwrap();
    let offset = scroll.state().offset.1;
    scroll.scroll_to((0.0, (offset + r.y - area.y - 8.0).max(0.0)), false);
    settle(ui);
    wait(ui, 200);
}

/// Chooses the editor's tab named `name`.
fn editor_tab(ui: &Rc<Ui>, s: &SettingsWindow, name: &str) {
    click_node(s, node(s, Role::Tab, name));
    settle(ui);
    wait(ui, 200);
}

/// The sheet closes: the app takes its choice, on a thread.
fn close_editor(ui: &Rc<Ui>) {
    vanta::home::apps_editor::close();
    ui.run_until(
        || !vanta::home::apps_editor::busy() && !vanta::home::apps_editor::is_open(),
        Duration::from_secs(120),
    )
    .unwrap();
    listed(ui);
    wait(ui, 200);
}

#[test]
fn one_app_takes_a_style_of_its_own_and_gives_it_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("editor");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    assert_eq!(icon_at(&map), "");

    // Opened from its row: Original, the look every app wears.
    open_editor(&ui, &s, "Map");
    assert_eq!(
        vanta::home::apps_editor::tab(),
        Some(vanta::home::apps_editor::Tab::Original)
    );
    assert_eq!(vanta::home::apps_editor::choice(), Some(None));
    // Style: its own symbol on a plate; the sliders work.
    editor_tab(&ui, &s, "Style");
    assert!(matches!(
        vanta::home::apps_editor::choice(),
        Some(Some(vanta::app_choice::Choice::Styled(_)))
    ));
    assert_eq!(vanta::home::apps_editor::sliders().len(), 7);
    let styled = vanta::home::apps_editor::choice();
    // Closed: the shortcut points at the style's icon.
    close_editor(&ui);
    assert!(
        Path::new(&icon_at(&map)).starts_with(&dirs.icons),
        "{}",
        icon_at(&map)
    );
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 1, "{kept:?}");

    // Opened again: Style, as it was.
    open_editor(&ui, &s, "Map");
    assert_eq!(
        vanta::home::apps_editor::tab(),
        Some(vanta::home::apps_editor::Tab::Style)
    );
    assert_eq!(vanta::home::apps_editor::choice(), styled);
    // Original, the look every app wears (here its own icon): given back.
    editor_tab(&ui, &s, "Original");
    assert_eq!(vanta::home::apps_editor::choice(), Some(None));
    close_editor(&ui);
    assert_eq!(icon_at(&map), "");
    assert!(vanta::app_choice::Choices::load(&dirs.data).0.is_empty());
    vanta::app_apply::settle_now(&dirs);
    assert_eq!(std::fs::read_dir(&dirs.icons).unwrap().count(), 0);

    // Your image: a picture, its background taken away.
    let picture = shortcuts.0.join("logo.png");
    logo(&picture);
    vanta::home::apps_editor::use_picture(Some(picture));
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Your image");
    click_node(&s, node(&s, Role::Button, "Choose a picture…"));
    read_picture(&ui);
    let Some(Some(vanta::app_choice::Choice::Styled(styled))) = vanta::home::apps_editor::choice()
    else {
        panic!("a picture is worn");
    };
    assert!(matches!(
        styled.source,
        vanta::app_choice::Source::Picture(_)
    ));
    close_editor(&ui);
    assert!(Path::new(&icon_at(&map)).starts_with(&dirs.icons));
    // Original's own icon: given back again.
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Original");
    close_editor(&ui);
    assert_eq!(icon_at(&map), "");

    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_picture(None);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The symbol's Size waits while a bare symbol is made as large as the
/// apps beside it: before, it moved and nothing changed.
#[test]
fn size_waits_while_the_apps_beside_it_set_it() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("size");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs, shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Style");
    let works = |name: &str| {
        shown(&s)
            .into_iter()
            .find(|(role, n, _, _)| *role == Role::Slider && n == name)
            .unwrap_or_else(|| panic!("no slider {name}"))
            .3
    };
    // No shape behind the symbol.
    let shape = vanta::home::apps_editor::selects()[0].node();
    sheet_into_view(&ui, &s, shape);
    s.window().focus(Some(shape), Some(true));
    press_key(s.window(), VK_HOME);
    settle(&ui);
    assert!(!works("Corners"), "no shape is chosen");
    assert!(works("Size"));
    let matched = vanta::home::apps_editor::toggles()[1].node();
    sheet_into_view(&ui, &s, matched);
    click_node(&s, matched);
    wait(&ui, 200);
    assert!(!works("Size"), "the apps beside it set it");
    click_node(&s, matched);
    wait(&ui, 200);
    assert!(works("Size"));
    close_editor(&ui);
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// A shortcut that could not be changed (the rights refused, another
/// program at it): the choice stays, the page says it is not on, and Done
/// tries again. Before, nothing was said and Done did nothing.
#[test]
fn a_style_that_could_not_go_on_is_told_and_tried_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("held");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Style");
    // It may be read while it is held, not written nor replaced.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&map)
        .unwrap();
    close_editor(&ui);
    drop(held);
    assert_eq!(icon_at(&map), "");
    assert_eq!(
        vanta::app_choice::Choices::load(&dirs.data).0.len(),
        1,
        "the choice is kept"
    );
    assert_eq!(
        vanta::home::apps_looks::status().unwrap().1,
        "1 app could not take the look chosen for it"
    );
    // Opened again and closed as it is: put on now.
    open_editor(&ui, &s, "Map");
    close_editor(&ui);
    assert!(
        Path::new(&icon_at(&map)).starts_with(&dirs.icons),
        "{}",
        icon_at(&map)
    );
    assert_eq!(
        vanta::home::apps_looks::status().unwrap().1,
        "On the desktop, in Start and on the taskbar"
    );
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// Iconify answered by this test, from a folder of its own: nothing leaves
/// the PC. Any search finds its first word's "mark" in a collection under
/// CC BY ("map" → `test-by:map-mark`), except "zzqx" (nothing) and
/// "qqzzoff" (no answer); a shape asked for is one of the UI's own
/// Lucide icons, chosen by its name, but an anchor's never comes.
struct StandIn;

/// The stand-in keeps the shapes asked for until this is off again.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The shape the stand-in gives for `name`: a Lucide icon's drawing, as
/// the library's answers hold it (what is inside its `<svg>`).
fn drawing(name: &str) -> String {
    // An icon that is a dot alone ("wifi-zero") is no shape to choose.
    let all: Vec<_> = vanta_ui::icon::Icon::ALL
        .iter()
        .filter(|i| !i.name().ends_with("zero"))
        .collect();
    let k = name.bytes().fold(7usize, |h, b| {
        h.wrapping_mul(31).wrapping_add(usize::from(b))
    });
    let svg = all[k % all.len()].svg();
    let inner = svg
        .split_once('>')
        .and_then(|(_, rest)| rest.rsplit_once("</svg>"))
        .map_or("", |(inner, _)| inner);
    format!(
        r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</g>"#,
        inner.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

impl StandIn {
    fn new(shortcuts: &Shortcuts) -> StandIn {
        HELD.store(false, std::sync::atomic::Ordering::SeqCst);
        vanta::iconify::use_dir(Some(shortcuts.0.join("iconify")));
        vanta::iconify::use_library(Some(Box::new(|url: &str| {
            use vanta::iconify::Failed;
            let host = "https://api.iconify.design/";
            let Some(asked) = url.strip_prefix(host) else {
                return Err(Failed::Offline);
            };
            if let Some(query) = asked.strip_prefix("search?query=") {
                let words = query.split('&').next().unwrap_or("").replace("%20", " ");
                let first = words.split(' ').next().unwrap_or("");
                return match first {
                    "qqzzoff" => Err(Failed::Offline),
                    "zzqx" => Ok(r#"{"icons":[],"collections":{}}"#.to_owned()),
                    _ => Ok(format!(
                        r#"{{"icons":["test-by:{first}-mark"],"collections":{{"test-by":{{"name":"Test Marks","author":{{"name":"Test Author","url":"https://example.com/marks"}},"license":{{"title":"CC BY 4.0","spdx":"CC-BY-4.0","url":"https://creativecommons.org/licenses/by/4.0/"}}}}}}}}"#
                    )),
                };
            }
            if asked.contains("anchor") {
                return Err(Failed::Offline);
            }
            while HELD.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            if let Some((prefix, names)) = asked.split_once(".json?icons=") {
                let icons: Vec<String> = names
                    .split(',')
                    .map(|n| {
                        let body = drawing(&format!("{prefix}:{n}")).replace('"', "\\\"");
                        format!(r#""{n}":{{"body":"{body}"}}"#)
                    })
                    .collect();
                return Ok(format!(
                    r#"{{"prefix":"{prefix}","width":24,"height":24,"icons":{{{}}}}}"#,
                    icons.join(",")
                ));
            }
            if let Some((prefix, name)) = asked.strip_suffix(".svg").and_then(|p| p.split_once('/'))
            {
                return Ok(format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">{}</svg>"#,
                    drawing(&format!("{prefix}:{name}"))
                ));
            }
            Err(Failed::Unreadable)
        })));
        StandIn
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        vanta::iconify::use_library(None);
        vanta::iconify::use_dir(None);
    }
}

/// The library's search and the shapes it shows came.
fn shapes_came(ui: &Rc<Ui>) {
    ui.run_until(
        || !vanta::home::apps_library::busy() && !vanta::home::apps_library::shapes().is_empty(),
        Duration::from_secs(30),
    )
    .unwrap();
    settle(ui);
    wait(ui, 300);
}

/// Brings the library's shape `id` into view and clicks it.
fn choose_shape(ui: &Rc<Ui>, s: &SettingsWindow, id: &str) {
    let at = vanta::home::apps_library::shapes()
        .iter()
        .position(|h| h == id)
        .unwrap_or_else(|| panic!("{id} is not shown"));
    let grid = vanta::home::apps_library::grid().expect("the shapes are shown");
    grid.bring_into_view(at, false);
    settle(ui);
    wait(ui, 300);
    ui.run_until(
        || !vanta::home::apps_library::busy(),
        Duration::from_secs(30),
    )
    .unwrap();
    let cell = grid
        .made()
        .into_iter()
        .find(|(i, _)| *i == at)
        .map(|(_, c)| c)
        .expect("its cell is made");
    click_node(s, cell.tile().node());
    settle(ui);
    wait(ui, 300);
}

/// The shape the app wears in the editor.
fn worn_shape() -> vanta::app_choice::Shape {
    match vanta::home::apps_editor::choice() {
        Some(Some(vanta::app_choice::Choice::Styled(styled))) => match styled.source {
            vanta::app_choice::Source::Library(shape) => shape,
            other => panic!("not a shape: {other:?}"),
        },
        other => panic!("nothing styled: {other:?}"),
    }
}

/// Types `text` into the library's search, in place of what it holds.
fn search_shapes(ui: &Rc<Ui>, s: &SettingsWindow, text: &str) {
    let field = vanta::home::apps_library::field().expect("the search shows");
    click_node(s, node(s, Role::Edit, vanta::i18n::tr("Search shapes")));
    field.set_text("").unwrap();
    type_into(s.window(), text);
    // The library is asked once typing rests.
    wait(ui, 500);
    ui.run_until(
        || !vanta::home::apps_library::busy(),
        Duration::from_secs(30),
    )
    .unwrap();
    settle(ui);
    wait(ui, 200);
}

/// The icon library turned off (About): the shapes are not asked for, and
/// the pane says so with the way to turn it on, which looks for them.
#[test]
fn the_library_turned_off_says_so_and_turns_on() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("library-off");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    vanta::iconify::turn(false);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs, shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Library");
    let off = "The icon library is turned off, so VANTA does not look for shapes.";
    let says = || vanta::home::apps_library::said().1.as_deref() == Some(off);
    assert!(ui.run_until(says, Duration::from_secs(30)).unwrap());
    settle(&ui);
    assert!(vanta::home::apps_library::shapes().is_empty());
    click_node(&s, node(&s, Role::Button, "Turn it on"));
    shapes_came(&ui);
    assert!(vanta::iconify::on());
    assert!(vanta::home::apps_library::shapes()[0].ends_with(":map"));
    close_editor(&ui);
    s.window().close();
    wait(&ui, 100);
    drop(shortcuts);
}

#[test]
fn a_shape_comes_from_the_library() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("library");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");

    // Library: the app's name searched in the names carried in the app,
    // at once, then what only the library found after them.
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Library");
    shapes_came(&ui);
    let shapes = vanta::home::apps_library::shapes();
    assert!(shapes.len() > 20, "{shapes:?}");
    assert!(shapes[0].ends_with(":map"), "{shapes:?}");
    assert_eq!(shapes.last().map(String::as_str), Some("test-by:map-mark"));
    let (count, message) = vanta::home::apps_library::said();
    assert_eq!(count, format!("{} shapes", shapes.len()));
    assert_eq!(message, None);
    // The count is told as it changes; the shapes in view are drawn, each
    // named by its words.
    node(&s, Role::Status, &count);
    let grid = vanta::home::apps_library::grid().unwrap();
    let made = grid.made();
    assert!(made.len() >= 10, "{}", made.len());
    assert!(made.iter().take(10).all(|(_, c)| c.drawn()));
    node(&s, Role::Button, "map");
    // Nothing is worn until a shape is chosen; its style is not offered.
    assert_eq!(vanta::home::apps_editor::choice(), Some(None));
    let style = node(&s, Role::RadioButton, "Plate and colours");
    let enabled = |n: NodeId| {
        s.view()
            .snapshot()
            .unwrap()
            .elements
            .into_iter()
            .find(|e| e.access.node == n)
            .unwrap()
            .access
            .enabled
    };
    assert!(!enabled(style));

    // A shape under CC BY: worn, its credit with it.
    let before = vanta::home::apps_editor::preview_pixels().unwrap();
    choose_shape(&ui, &s, "test-by:map-mark");
    let shape = worn_shape();
    assert_eq!(shape.id, "test-by:map-mark");
    let credit = shape.credit.as_deref().cloned().expect("its credit");
    assert_eq!(credit.author, "Test Author");
    assert_eq!(credit.licence, "CC BY 4.0");
    assert_ne!(vanta::home::apps_editor::preview_pixels().unwrap(), before);
    // Its style: the controls Style has.
    click_node(&s, node(&s, Role::RadioButton, "Plate and colours"));
    settle(&ui);
    wait(&ui, 300);
    assert_eq!(vanta::home::apps_editor::sliders().len(), 7);
    // Closed: the shortcut wears it; About will list its credit.
    close_editor(&ui);
    assert!(
        Path::new(&icon_at(&map)).starts_with(&dirs.icons),
        "{}",
        icon_at(&map)
    );
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.credits(), vec![credit]);

    // Opened again: Library, the shape chosen.
    open_editor(&ui, &s, "Map");
    assert_eq!(
        vanta::home::apps_editor::tab(),
        Some(vanta::home::apps_editor::Tab::Library)
    );
    assert_eq!(worn_shape().id, "test-by:map-mark");
    shapes_came(&ui);
    // Words that find nothing, and the library out of reach: said so.
    search_shapes(&ui, &s, "zzqx");
    assert!(vanta::home::apps_library::shapes().is_empty());
    assert_eq!(
        vanta::home::apps_library::said().1.as_deref(),
        Some("No shapes with that name. Try another word.")
    );
    node(
        &s,
        Role::Text,
        "No shapes with that name. Try another word.",
    );
    // Its action searches the app's name again.
    click_node(&s, node(&s, Role::Button, "Search its name"));
    ui.run_until(
        || !vanta::home::apps_library::busy(),
        Duration::from_secs(30),
    )
    .unwrap();
    settle(&ui);
    assert_eq!(vanta::home::apps_library::field().unwrap().text(), "Map");
    assert!(vanta::home::apps_library::shapes()[0].ends_with(":map"));
    search_shapes(&ui, &s, "qqzzoff");
    assert_eq!(
        vanta::home::apps_library::said().1.as_deref(),
        Some("The icon library can't be reached right now. The shapes you already chose keep working.")
    );
    node(&s, Role::Button, "Try again");
    // Shapes found here that the library does not give: none is offered,
    // and it says why.
    search_shapes(&ui, &s, "anchor");
    assert!(vanta::home::apps_library::shapes().is_empty());
    assert_eq!(
        vanta::home::apps_library::said().1.as_deref(),
        Some("The icon library can't be reached right now. The shapes you already chose keep working.")
    );
    // Typed words: searched as typed, the library's after the names'.
    search_shapes(&ui, &s, "music");
    let shapes = vanta::home::apps_library::shapes();
    assert!(shapes.len() > 1, "{shapes:?}");
    assert_eq!(
        shapes.last().map(String::as_str),
        Some("test-by:music-mark")
    );

    // Original's own icon: given back, and no credit is left to list.
    editor_tab(&ui, &s, "Original");
    close_editor(&ui);
    assert_eq!(icon_at(&map), "");
    assert!(vanta::app_choice::Choices::load(&dirs.data)
        .credits()
        .is_empty());

    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// "Done" pressed before the shape chosen has come: the app takes it once
/// it is here. Before, the choice was lost.
#[test]
fn a_shape_still_on_its_way_is_worn_after_done() {
    use std::sync::atomic::Ordering;
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("library-late");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Library");
    shapes_came(&ui);

    // Other shapes, whose drawings do not come yet: one is chosen.
    HELD.store(true, Ordering::SeqCst);
    let field = vanta::home::apps_library::field().expect("the search shows");
    click_node(&s, node(&s, Role::Edit, "Search shapes"));
    field.set_text("").unwrap();
    type_into(s.window(), "music");
    let first = || vanta::home::apps_library::shapes().first().cloned();
    let found = || first().is_some_and(|id| id.contains("music"));
    assert!(ui.run_until(found, Duration::from_secs(30)).unwrap());
    settle(&ui);
    wait(&ui, 300);
    let id = first().unwrap();
    let grid = vanta::home::apps_library::grid().expect("the shapes are shown");
    let (_, cell) = grid.made().into_iter().find(|(i, _)| *i == 0).unwrap();
    click_node(&s, cell.tile().node());
    wait(&ui, 100);
    assert_eq!(
        vanta::home::apps_editor::choice(),
        Some(None),
        "not here yet"
    );

    vanta::home::apps_editor::close();
    wait(&ui, 300);
    assert!(vanta::home::apps_editor::busy(), "it is waited for");
    HELD.store(false, Ordering::SeqCst);
    ui.run_until(
        || !vanta::home::apps_editor::busy() && !vanta::home::apps_editor::is_open(),
        Duration::from_secs(120),
    )
    .unwrap();
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 1, "{kept:?}");
    let Some(vanta::app_choice::Choice::Styled(styled)) = kept.0.values().next() else {
        panic!("a shape is worn: {kept:?}");
    };
    match &styled.source {
        vanta::app_choice::Source::Library(shape) => assert_eq!(shape.id, id),
        other => panic!("not a shape: {other:?}"),
    }
    assert!(
        Path::new(&icon_at(&map)).starts_with(&dirs.icons),
        "{}",
        icon_at(&map)
    );
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The settings window closed with an app's editor in it: the app takes
/// what was chosen, and the next window comes without the editor. Before,
/// the choice was lost and the editor stood in the next window.
#[test]
fn an_editor_closed_with_its_window_is_done() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("editor-left");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Style");
    s.window().hide();
    ui.run_until(
        || !vanta::home::apps_editor::busy() && !vanta::home::apps_editor::is_open(),
        Duration::from_secs(120),
    )
    .unwrap();
    assert!(!vanta::home::apps_editor::is_open());
    assert!(
        Path::new(&icon_at(&map)).starts_with(&dirs.icons),
        "{}",
        icon_at(&map)
    );
    s.window().close();
    wait(&ui, 100);
    let next = page(&ui, Theme::Dark, Direction::Ltr);
    wait(&ui, 300);
    assert!(!vanta::home::apps_editor::is_open());
    next.window().close();
    wait(&ui, 100);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The picture given was read, on a thread, and is shown.
fn read_picture(ui: &Rc<Ui>) {
    ui.run_until(
        || !vanta::home::apps_editor::busy(),
        Duration::from_secs(30),
    )
    .unwrap();
    settle(ui);
    wait(ui, 300);
}

/// The picture the app wears in the editor: its name where it is kept.
fn worn_picture() -> String {
    match vanta::home::apps_editor::choice() {
        Some(Some(vanta::app_choice::Choice::Styled(styled))) => match styled.source {
            vanta::app_choice::Source::Picture(name) => name,
            other => panic!("not a picture: {other:?}"),
        },
        other => panic!("nothing styled: {other:?}"),
    }
}

/// `files` dropped on `window`, as File Explorer drops them.
fn drop_files(window: &Window, files: &[&Path]) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
    use windows::Win32::UI::Shell::DROPFILES;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let mut wide: Vec<u16> = Vec::new();
    for f in files {
        wide.extend(f.as_os_str().to_string_lossy().encode_utf16());
        wide.push(0);
    }
    wide.push(0);
    let head = std::mem::size_of::<DROPFILES>();
    // SAFETY: the memory is allocated for the header and the names, filled
    // while locked, and handed to the window, which lets it go.
    unsafe {
        let global = GlobalAlloc(GHND, head + wide.len() * 2).unwrap();
        let p = GlobalLock(global).cast::<u8>();
        p.cast::<DROPFILES>().write(DROPFILES {
            pFiles: head as u32,
            fWide: true.into(),
            ..Default::default()
        });
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), p.add(head), wide.len() * 2);
        let _ = GlobalUnlock(global);
        let hwnd = window.hwnd().unwrap();
        SendMessageW(
            hwnd,
            0x0233,
            Some(WPARAM(global.0 as usize)),
            Some(LPARAM(0)),
        );
    }
}

/// Ctrl+V pressed in `window` (Ctrl held in this thread's key state only).
fn paste(window: &Window) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardState, SetKeyboardState, VK_CONTROL,
    };
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_KEYDOWN, WM_KEYUP};
    let hwnd = window.hwnd().unwrap();
    let mut before = [0u8; 256];
    // SAFETY: the key state is this thread's own, put back after; the
    // messages go to a live window of this thread.
    unsafe {
        GetKeyboardState(&mut before).unwrap();
        let mut held = before;
        held[usize::from(VK_CONTROL.0)] = 0x80;
        SetKeyboardState(&held).unwrap();
        SendMessageW(
            hwnd,
            WM_KEYDOWN,
            Some(WPARAM(usize::from(b'V'))),
            Some(LPARAM(1)),
        );
        SendMessageW(
            hwnd,
            WM_KEYUP,
            Some(WPARAM(usize::from(b'V'))),
            Some(LPARAM(1 | (1 << 30) | (1 << 31))),
        );
        SetKeyboardState(&before).unwrap();
    }
}

#[test]
fn a_picture_comes_dropped_pasted_or_from_a_program() {
    use vanta::app_picture::Given;
    use vanta::home::apps_editor::{self as editor, Tab};
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("given");
    let dirs = place(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    let kept = |name: &str| dirs.data.join("app-images").join(name).is_file();

    // An SVG dropped on the window while Original shows, after a folder:
    // Your image wears it, kept.
    open_editor(&ui, &s, "Map");
    let svg = shortcuts.0.join("drop.svg");
    std::fs::write(
        &svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9" fill="#e0457b"/></svg>"##,
    )
    .unwrap();
    drop_files(s.window(), &[&shortcuts.0, &svg]);
    read_picture(&ui);
    assert_eq!(editor::tab(), Some(Tab::Picture));
    let dropped = worn_picture();
    assert!(kept(&dropped), "{dropped}");
    assert_eq!(editor::picture_note(), None);

    // Pasted with no picture on the clipboard: the row says so, and the
    // picture stays.
    editor::use_clipboard(Some(None));
    paste(s.window());
    settle(&ui);
    wait(&ui, 200);
    assert_eq!(
        editor::picture_note().as_deref(),
        Some("No picture to paste")
    );
    assert_eq!(worn_picture(), dropped);
    // Another tab and back: the note is gone.
    editor_tab(&ui, &s, "Style");
    editor_tab(&ui, &s, "Your image");
    assert_eq!(editor::picture_note(), None);

    // Pasted: a PNG on the clipboard.
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(48, 48, image::Rgba([30, 160, 90, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    editor::use_clipboard(Some(Some(Given::Bytes(png))));
    // With the Paste button this time.
    click_node(&s, node(&s, Role::Button, "Paste"));
    read_picture(&ui);
    let pasted = worn_picture();
    assert!(pasted != dropped && kept(&pasted), "{pasted}");
    assert_eq!(editor::picture_note(), None);

    // Chosen: a program, its icon.
    editor::use_picture(Some(PathBuf::from(system("charmap.exe"))));
    click_node(&s, node(&s, Role::Button, "Choose another picture…"));
    read_picture(&ui);
    let program = worn_picture();
    assert!(program != pasted && kept(&program), "{program}");

    // Chosen: a file with no picture in it; the row says so.
    let text = shortcuts.0.join("notes.txt");
    std::fs::write(&text, "no picture here").unwrap();
    editor::use_picture(Some(text));
    click_node(&s, node(&s, Role::Button, "Choose another picture…"));
    read_picture(&ui);
    assert_eq!(
        editor::picture_note().as_deref(),
        Some("No picture in that file")
    );
    assert_eq!(worn_picture(), program);

    // Back to Original: nothing changes on the shortcut.
    editor_tab(&ui, &s, "Original");
    close_editor(&ui);
    assert_eq!(icon_at(&map), "");
    // A drop with the sheet closed is let be.
    drop_files(s.window(), &[&svg]);
    wait(&ui, 300);
    assert!(!editor::busy() && !editor::is_open());

    s.window().close();
    wait(&ui, 100);
    editor::use_picture(None);
    editor::use_clipboard(None);
    editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The editor of one app's icon, dark and light, English and Arabic, for
/// the gate (`02` §12): Original (`editor-<look>`), Style (`-style`, and
/// scrolled: `-symbol`, `-colours`), Library's shapes and the style of the
/// one chosen (`-library`, `-chosen`, `-shape`), words that find nothing
/// (`-nothing`), Your image as it opens (`-given`),
/// with nothing pasted (`-unread`), its background taken away (`-image`),
/// a dab erased by hand (`-erase`). The library is the stand-in.
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test apps_page editor_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn editor_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let shortcuts = Shortcuts::new("editor-shots");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    let picture = shortcuts.0.join("logo.png");
    logo(&picture);
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    vanta::home::apps_editor::use_picture(Some(picture));
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        vanta::home::apps::read_from(Some(shortcuts.folders()));
        vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        wait(&ui, 400);
        let shot = |name: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/editor-{look}{name}.bmp"), image.bmp()).unwrap();
        };
        let tr = vanta::i18n::tr;
        open_editor(&ui, &s, "Map");
        wait(&ui, 300);
        shot("");
        editor_tab(&ui, &s, tr("Style"));
        shot("-style");
        sheet_into_view(&ui, &s, node(&s, Role::Slider, tr("Inner shadow")));
        shot("-symbol");
        sheet_into_view(&ui, &s, node(&s, Role::RadioGroup, tr("Quick colours")));
        shot("-colours");
        editor_tab(&ui, &s, tr("Library"));
        shapes_came(&ui);
        shot("-library");
        choose_shape(&ui, &s, "test-by:map-mark");
        shot("-chosen");
        click_node(&s, node(&s, Role::RadioButton, tr("Plate and colours")));
        settle(&ui);
        wait(&ui, 300);
        shot("-shape");
        click_node(&s, node(&s, Role::RadioButton, tr("Shapes")));
        settle(&ui);
        search_shapes(&ui, &s, "zzqx");
        shot("-nothing");
        editor_tab(&ui, &s, tr("Your image"));
        shot("-given");
        // A paste with no picture on the clipboard: the row says so.
        vanta::home::apps_editor::use_clipboard(Some(None));
        paste(s.window());
        settle(&ui);
        wait(&ui, 300);
        shot("-unread");
        vanta::home::apps_editor::use_clipboard(None);
        click_node(&s, node(&s, Role::Button, tr("Choose a picture…")));
        read_picture(&ui);
        let remove = node(&s, Role::Switch, tr("Remove the background"));
        click_node(&s, remove);
        settle(&ui);
        wait(&ui, 400);
        shot("-image");
        // Two dabs on the picture, then its eraser in view.
        let eraser = node(&s, Role::Group, tr("Erase by hand"));
        sheet_into_view(&ui, &s, eraser);
        click_node(&s, eraser);
        settle(&ui);
        wait(&ui, 300);
        shot("-erase");
        editor_tab(&ui, &s, tr("Original"));
        close_editor(&ui);
        s.window().close();
        wait(&ui, 100);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    vanta::home::apps_editor::use_picture(None);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// Asks for a shape for every app, from the page's row (`07` P1.8), and
/// waits for what was found.
fn suggest_all(ui: &Rc<Ui>, s: &SettingsWindow) -> Vec<(String, String, &'static str, bool)> {
    listed(ui);
    let button = node(s, Role::Button, vanta::i18n::tr("Suggest for all apps"));
    into_view(ui, s, button);
    click_node(s, button);
    ui.run_until(
        || vanta::home::apps_suggest::listed().is_some(),
        Duration::from_secs(120),
    )
    .unwrap();
    settle(ui);
    wait(ui, 400);
    vanta::home::apps_suggest::listed().unwrap()
}

#[test]
fn shapes_are_suggested_for_every_app_and_undone_together() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("suggest");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let map = shortcuts.0.join("desk").join("Map.lnk");
    let notepad = shortcuts.0.join("desk").join("Notepad.lnk");
    // Notepad wears a style of its own first.
    open_editor(&ui, &s, "Notepad");
    editor_tab(&ui, &s, "Style");
    let own = vanta::home::apps_editor::choice().unwrap().unwrap();
    close_editor(&ui);
    let styled = icon_at(&notepad);
    assert!(Path::new(&styled).starts_with(&dirs.icons), "{styled}");
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 1);

    // A shape for each app the names in the app know, the surest first;
    // the sure ones ticked, but not an app with a look of its own.
    let rows = suggest_all(&ui, &s);
    let names: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "Console",
            "Map",
            "Notepad",
            "Task Manager",
            "Command Prompt",
            "Control Panel",
            "DirectX Diagnostic Tool",
            "Magnifier",
            "On-Screen Keyboard",
            "System Information",
            "Spacewar"
        ]
    );
    let how = |name: &str| rows.iter().find(|r| r.0 == name).unwrap().2;
    assert_eq!(how("Map"), "A close match");
    assert_eq!(how("Task Manager"), "Matches part of its name");
    assert_eq!(how("Magnifier"), "Its publisher's mark");
    assert_eq!(how("Spacewar"), "A shape for its kind");
    let on: Vec<&str> = rows.iter().filter(|r| r.3).map(|r| r.0.as_str()).collect();
    assert_eq!(on, ["Console", "Map"]);
    assert!(rows
        .iter()
        .find(|r| r.0 == "Map")
        .unwrap()
        .1
        .ends_with(":map"));
    // Each row says how sure it is; the one with a look of its own says so.
    node(&s, Role::CheckBox, "Map");
    let words = shown(&s);
    assert!(
        words.iter().any(|w| w.0 == Role::CheckBox
            && w.1 == "Notepad"
            && w.2 == "A close match · It has a look of its own"),
        "{words:?}"
    );
    assert!(words.iter().any(|w| w.1 == "Map" && w.2 == "A close match"));
    node(&s, Role::Heading, "Sure matches");
    node(&s, Role::Heading, "Less sure");
    node(&s, Role::Button, "Use 2 ticked shapes");

    // Ticked and unticked by the user.
    for name in ["Console", "Notepad", "Spacewar"] {
        let tick = node(&s, Role::CheckBox, name);
        sheet_into_view(&ui, &s, tick);
        click_node(&s, tick);
    }
    settle(&ui);
    let on: Vec<String> = vanta::home::apps_suggest::listed()
        .unwrap()
        .into_iter()
        .filter(|r| r.3)
        .map(|r| r.0)
        .collect();
    assert_eq!(on, ["Map", "Notepad", "Spacewar"]);
    let take = node(&s, Role::Button, "Use 3 ticked shapes");

    // Used: the three wear their shapes, in one batch.
    click_node(&s, take);
    ui.run_until(
        || !vanta::home::apps_suggest::open_now() && !vanta::home::apps_editor::busy(),
        Duration::from_secs(120),
    )
    .unwrap();
    settle(&ui);
    wait(&ui, 300);
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 3, "{kept:?}");
    for choice in kept.0.values() {
        assert!(matches!(
            choice,
            vanta::app_choice::Choice::Styled(s)
                if matches!(s.source, vanta::app_choice::Source::Library(_))
        ));
    }
    for at in [&map, &notepad] {
        let icon = icon_at(at);
        assert!(Path::new(&icon).starts_with(&dirs.icons), "{icon}");
    }
    assert_ne!(icon_at(&notepad), styled);
    ui.run_until(
        || {
            shown(&s)
                .iter()
                .any(|w| w.1 == "Undo" && w.2 == "3 apps were given a suggested shape.")
        },
        Duration::from_secs(20),
    )
    .unwrap();

    // Asked again: an app is not offered the shape it wears.
    let again = suggest_all(&ui, &s);
    assert!(
        again
            .iter()
            .all(|r| !["Map", "Notepad", "Spacewar"].contains(&r.0.as_str())),
        "{again:?}"
    );
    click_node(&s, node(&s, Role::Button, "Cancel"));
    ui.run_until(
        || !vanta::home::apps_suggest::open_now(),
        Duration::from_secs(20),
    )
    .unwrap();
    settle(&ui);
    // Map is given a style of its own after the batch.
    open_editor(&ui, &s, "Map");
    editor_tab(&ui, &s, "Style");
    let later = vanta::home::apps_editor::choice().unwrap().unwrap();
    close_editor(&ui);
    let restyled = icon_at(&map);

    // One Undo takes the batch back: Spacewar its look for every app again,
    // Notepad its own style; Map keeps what it was given since.
    let undo = node(&s, Role::Button, "Undo");
    into_view(&ui, &s, undo);
    click_node(&s, undo);
    settle(&ui);
    ui.run_until(
        || !vanta::home::apps_editor::busy(),
        Duration::from_secs(120),
    )
    .unwrap();
    settle(&ui);
    wait(&ui, 300);
    assert_eq!(icon_at(&map), restyled);
    assert_eq!(icon_at(&notepad), styled);
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 2, "{kept:?}");
    assert!(kept.0.values().any(|c| *c == own));
    assert!(kept.0.values().any(|c| *c == later));
    ui.run_until(
        || shown(&s).iter().all(|w| w.1 != "Undo"),
        Duration::from_secs(20),
    )
    .unwrap();

    // Closed without using any: nothing changes.
    suggest_all(&ui, &s);
    click_node(&s, node(&s, Role::Button, "Cancel"));
    ui.run_until(
        || !vanta::home::apps_suggest::open_now(),
        Duration::from_secs(20),
    )
    .unwrap();
    assert_eq!(vanta::app_choice::Choices::load(&dirs.data).0.len(), 2);
    assert_eq!(icon_at(&map), restyled);

    s.window().close();
    wait(&ui, 100);
    vanta::home::apps::read_from(None);
    vanta::home::apps_editor::use_wallpaper(None);
    drop(shortcuts);
}

/// The pictures of Suggest for all for the gate (`02` §12): the sheet as
/// it lists its shapes, its end, and the page's row with Undo after a
/// batch, in English and Arabic, dark and light. Test shortcuts only, the
/// library's stand-in.
#[test]
#[ignore = "writes pictures to VANTA_SHOTS"]
fn suggest_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let shortcuts = Shortcuts::new("suggest-shots");
    let dirs = place(&shortcuts);
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let library = StandIn::new(&shortcuts);
        vanta::home::apps::read_from(Some(shortcuts.folders()));
        vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        wait(&ui, 400);
        let shot = |name: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/suggest-{look}{name}.bmp"), image.bmp()).unwrap();
        };
        let tr = vanta::i18n::tr;
        let row = node(&s, Role::Button, tr("Suggest for all apps"));
        into_view(&ui, &s, row);
        shot("-row");
        suggest_all(&ui, &s);
        shot("");
        let last = node(&s, Role::CheckBox, "Spacewar");
        sheet_into_view(&ui, &s, last);
        shot("-end");
        let on = vanta::home::apps_suggest::listed()
            .unwrap()
            .iter()
            .filter(|r| r.3)
            .count();
        let take = vanta::i18n::trn("Use {} ticked shapes", on as u64, &[&on]);
        click_node(&s, node(&s, Role::Button, &take));
        ui.run_until(
            || !vanta::home::apps_suggest::open_now() && !vanta::home::apps_editor::busy(),
            Duration::from_secs(120),
        )
        .unwrap();
        listed(&ui);
        wait(&ui, 500);
        let undo = node(&s, Role::Button, tr("Undo"));
        into_view(&ui, &s, undo);
        wait(&ui, 300);
        shot("-used");
        click_node(&s, undo);
        settle(&ui);
        ui.run_until(
            || !vanta::home::apps_editor::busy(),
            Duration::from_secs(120),
        )
        .unwrap();
        settle(&ui);
        // The library out of reach, nothing kept.
        vanta::iconify::use_dir(Some(shortcuts.0.join("none")));
        vanta::iconify::use_library(Some(Box::new(|_| Err(vanta::iconify::Failed::Offline))));
        suggest_all(&ui, &s);
        shot("-offline");
        // The sheet's own Close, after the window's.
        let close = s
            .view()
            .snapshot()
            .unwrap()
            .elements
            .into_iter()
            .rfind(|e| e.access.role == Role::Button && e.access.name == tr("Close"))
            .unwrap()
            .access
            .node;
        click_node(&s, close);
        ui.run_until(
            || !vanta::home::apps_suggest::open_now(),
            Duration::from_secs(20),
        )
        .unwrap();
        s.window().close();
        wait(&ui, 100);
        drop(library);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    vanta::home::apps::read_from(None);
    drop(shortcuts);
}

#[test]
fn suggestions_say_when_the_library_is_out_of_reach() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("suggest-off");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    // No shape kept here, and the library answers nothing.
    vanta::iconify::use_library(Some(Box::new(|_| Err(vanta::iconify::Failed::Offline))));
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    assert!(suggest_all(&ui, &s).is_empty());
    node(
        &s,
        Role::Text,
        "The icon library can't be reached right now. Try again when you are online.",
    );
    // Its one action asks again.
    click_node(&s, node(&s, Role::Button, "Try again"));
    ui.run_until(
        || vanta::home::apps_suggest::listed().is_some(),
        Duration::from_secs(120),
    )
    .unwrap();
    settle(&ui);
    assert!(vanta::home::apps_suggest::open_now());
    node(&s, Role::Button, "Try again");
    assert!(vanta::app_choice::Choices::load(&dirs.data).0.is_empty());
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps::read_from(None);
    drop(shortcuts);
}

/// Drags the slide `node` from its start to its end with the pointer, as
/// a person does (from the right in Arabic).
fn slide_to_end(ui: &Rc<Ui>, s: &SettingsWindow, node: NodeId, rtl: bool) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        SendMessageW, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    };
    into_view(ui, s, node);
    let r = s
        .view()
        .snapshot()
        .expect("the page is shown")
        .elements
        .into_iter()
        .find(|e| e.access.node == node)
        .expect("the slide is shown")
        .rect;
    let k = s.window().scale();
    let y = ((r.y + r.h / 2.0) * k).round() as i32;
    let at = |x: f32| -> LPARAM {
        let x = (x * k).round() as i32;
        LPARAM(((y as u16 as isize) << 16) | (x as u16 as isize))
    };
    let hwnd = s.window().hwnd().unwrap();
    let send = |msg, keys: usize, x: f32| {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(keys)), Some(at(x))) };
    };
    // The thumb is a circle at the track's start.
    let (start, end) = if rtl {
        (r.x + r.w - r.h / 2.0, r.x + r.h / 2.0)
    } else {
        (r.x + r.h / 2.0, r.x + r.w - r.h / 2.0)
    };
    send(WM_MOUSEMOVE, 0, start);
    send(WM_LBUTTONDOWN, 1, start);
    for step in 1..=12 {
        send(WM_MOUSEMOVE, 1, start + (end - start) * step as f32 / 12.0);
        wait(ui, 16);
    }
    send(WM_LBUTTONUP, 0, end);
    settle(ui);
}

/// Waits until no pack is read or written and the apps are not being
/// changed.
fn packs_done(ui: &Rc<Ui>) {
    ui.run_until(
        || {
            !vanta::home::apps_packs::working()
                && !vanta::home::apps_editor::busy()
                && !vanta::home::apps_looks::busy()
        },
        Duration::from_secs(180),
    )
    .unwrap();
    listed(ui);
    wait(ui, 200);
}

/// P1.9: every app's look in one file, by name: saved, everything
/// restored to the originals with the slide, taken back; a pack of 0.1.0
/// and one naming apps not here are said so.
#[test]
fn a_pack_keeps_the_looks_and_restore_all_gives_the_originals_back() {
    let _only = common::exclusive();
    vanta::i18n::set_language("en");
    let shortcuts = Shortcuts::new("packs");
    let dirs = place(&shortcuts);
    let _library = StandIn::new(&shortcuts);
    vanta::home::apps::read_from(Some(shortcuts.folders()));
    vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
    vanta::home::apps_editor::use_wallpaper(Some(dusk()));
    let ui = Ui::new().unwrap();
    let s = page(&ui, Theme::Dark, Direction::Ltr);
    let desk = shortcuts.0.join("desk");
    let (map, notepad) = (desk.join("Map.lnk"), desk.join("Notepad.lnk"));
    // From the apps' own icons (the settings are the test runs').
    choose(&ui, &s, "Original");
    // Notepad a style of its own, every other app Dark.
    open_editor(&ui, &s, "Notepad");
    editor_tab(&ui, &s, "Style");
    let own = vanta::home::apps_editor::choice().unwrap().unwrap();
    close_editor(&ui);
    choose(&ui, &s, "Dark");
    let (dark_map, styled) = (icon_at(&map), icon_at(&notepad));
    assert!(Path::new(&dark_map).starts_with(&dirs.icons), "{dark_map}");
    assert_ne!(dark_map, "");

    // Saved: the look, Notepad's choice, no path of this PC.
    let file = shortcuts.0.join("Mine");
    vanta::home::apps_packs::export_to(file.clone());
    packs_done(&ui);
    let file = file.with_extension("vantaicons");
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("Saved: 1 app in the pack.")
    );
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains(&*shortcuts.0.to_string_lossy()), "{text}");
    assert!(
        text.contains("\"Notepad\"") && text.contains("\"dark\""),
        "{text}"
    );
    // The row says it, its buttons too.
    assert!(shown(&s)
        .iter()
        .any(|w| w.0 == Role::Button && w.1 == "Import…" && w.2 == "Saved: 1 app in the pack."));

    // Restore all originals: every app's own icon, Original, no choice.
    let slide = node(&s, Role::Slider, "Restore all originals");
    slide_to_end(&ui, &s, slide, false);
    packs_done(&ui);
    assert!(vanta::app_choice::Choices::load(&dirs.data).0.is_empty());
    assert_eq!(
        vanta::home::apps_looks::saved().look,
        vanta_core::app_look::Look::Original
    );
    assert_eq!(icon_at(&map), "");
    assert_eq!(icon_at(&notepad), "");
    assert_eq!(cards(&s).iter().find(|c| c.1).unwrap().0, "Original");
    // The slide is ready again; what the pack did is no longer said.
    let again = shown(&s);
    assert!(again
        .iter()
        .any(|w| w.0 == Role::Slider && w.1 == "Restore all originals"));
    assert_eq!(vanta::home::apps_packs::said(), None);
    // A pack of no app's own look holds the look for every app.
    vanta::home::apps_packs::export_to(shortcuts.0.join("bare"));
    packs_done(&ui);
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("Saved: the look for every app.")
    );

    // Taken back: the look and Notepad's style, as before.
    vanta::home::apps_packs::import_from(file.clone());
    packs_done(&ui);
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("Taken: 1 app dressed.")
    );
    assert_eq!(
        vanta::home::apps_looks::saved().look,
        vanta_core::app_look::Look::Dark
    );
    let kept = vanta::app_choice::Choices::load(&dirs.data);
    assert_eq!(kept.0.len(), 1);
    assert_eq!(kept.0.values().next(), Some(&own));
    assert_eq!(icon_at(&map), dark_map);
    assert_eq!(icon_at(&notepad), styled);
    // Taken again: nothing changes, nothing is put on.
    vanta::home::apps_packs::import_from(file.clone());
    packs_done(&ui);
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("Taken: nothing changed.")
    );
    assert_eq!(icon_at(&notepad), styled);

    // 0.1.0's pack, and one of apps that are not here.
    let old = shortcuts.0.join("old.vantaicons");
    std::fs::write(&old, r#"{"vanta_icon_pack":1,"auto":true,"apps":[]}"#).unwrap();
    vanta::home::apps_packs::import_from(old);
    packs_done(&ui);
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("That pack is from an older VANTA and can't be read.")
    );
    let other = shortcuts.0.join("other.vantaicons");
    std::fs::write(
        &other,
        r#"{"vanta_icon_pack":2,"look":{"look":"dark"},"apps":[{"name":"Nowhere","choice":"own"}]}"#,
    )
    .unwrap();
    vanta::home::apps_packs::import_from(other);
    packs_done(&ui);
    assert_eq!(
        vanta::home::apps_packs::said().as_deref(),
        Some("Taken: nothing changed. Not on this PC: 1.")
    );
    assert_eq!(vanta::app_choice::Choices::load(&dirs.data).0.len(), 1);
    assert_eq!(icon_at(&notepad), styled);
    choose(&ui, &s, "Original");
    s.window().close();
    wait(&ui, 100);
    vanta::home::apps::read_from(None);
    drop(shortcuts);
}

/// The gate's pictures (`02` §12) of the packs' and Restore all
/// originals' rows in both languages and both themes: as they come, after
/// a pack is saved, after 0.1.0's pack is refused, after everything is
/// restored. Test shortcuts only.
#[test]
#[ignore = "writes pictures to VANTA_SHOTS"]
fn pack_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let shortcuts = Shortcuts::new("pack-shots");
    let dirs = place(&shortcuts);
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let old = shortcuts.0.join("old.vantaicons");
    std::fs::write(&old, r#"{"vanta_icon_pack":1,"auto":true,"apps":[]}"#).unwrap();
    for (arabic, theme, look) in [
        (false, Theme::Dark, "en-dark"),
        (false, Theme::Light, "en-light"),
        (true, Theme::Dark, "ar-dark"),
        (true, Theme::Light, "ar-light"),
    ] {
        vanta::i18n::set_language(if arabic { "ar" } else { "en" });
        let library = StandIn::new(&shortcuts);
        vanta::home::apps::read_from(Some(shortcuts.folders()));
        vanta::home::apps_looks::use_place(Some((dirs.clone(), shortcuts.folders())));
        vanta::home::apps_editor::use_wallpaper(Some(dusk()));
        let direction = if arabic {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let s = page(&ui, theme, direction);
        wait(&ui, 400);
        let shot = |name: &str| {
            let image = common::capture(s.window().hwnd().unwrap(), false).unwrap();
            std::fs::write(format!("{dir}/packs-{look}{name}.bmp"), image.bmp()).unwrap();
        };
        let tr = vanta::i18n::tr;
        // Notepad a style of its own: the pack holds it.
        open_editor(&ui, &s, "Notepad");
        editor_tab(&ui, &s, tr("Style"));
        close_editor(&ui);
        packs_done(&ui);
        let slide = || node(&s, Role::Slider, tr("Restore all originals"));
        into_view(&ui, &s, slide());
        shot("");
        vanta::home::apps_packs::export_to(shortcuts.0.join(format!("pack-{look}")));
        packs_done(&ui);
        into_view(&ui, &s, slide());
        shot("-saved");
        vanta::home::apps_packs::import_from(old.clone());
        packs_done(&ui);
        into_view(&ui, &s, slide());
        shot("-older");
        slide_to_end(&ui, &s, slide(), arabic);
        packs_done(&ui);
        into_view(&ui, &s, slide());
        shot("-restored");
        s.window().close();
        wait(&ui, 100);
        drop(library);
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    vanta::home::apps::read_from(None);
    drop(shortcuts);
}
