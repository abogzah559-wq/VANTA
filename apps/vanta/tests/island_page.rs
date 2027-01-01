//! The Island page (`07` P9), in the app itself: a data folder of the
//! test's own, the settings window off the screen, the overlay and the
//! island off unless a test turns them on, and a Discord of its own.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/fake_discord.rs"]
mod fake;
#[path = "support/page_lab.rs"]
mod page_lab;
#[path = "support/samples.rs"]
mod samples;

use std::sync::Arc;

use vanta::discord::client::Status;
use vanta::discord::vault::{InMemory, Kept, Vault};
use vanta::home::{island, island_page, keys, overlay, pages};
use vanta::i18n::tr;
use vanta_core::bar_look::Glass;
use vanta_core::island::{Language, Page, Size, Trigger};
use vanta_core::overlay::Metric;
use vanta_core::settings::Settings;
use vanta_core::shortcut::{Action, Shortcut};
use vanta_ui::clip;
use vanta_ui::widgets::{Role, Widget};

use page_lab::*;

const WM_KEYDOWN: u32 = 0x0100;
const VK_DELETE: u16 = 0x2E;

/// The app with the Island page open, its settings as `change` leaves
/// them.
fn open(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
    let (pipes, web) = (fake::pipes(), Arc::new(fake::FakeWeb::default()));
    let vault = Arc::new(InMemory::default());
    island::use_discord(move |_| fake::setup(&pipes, &web, &vault));
    Lab::new(what, pages::island(), island_page::content(), |s| {
        s.island_enabled = false;
        change(s);
    })
}

#[test]
fn what_opens_it_and_how_it_looks_are_saved_and_the_stage_follows() {
    let _only = common::exclusive();
    let lab = open("look", |_| {});
    let stage = island_page::stage().unwrap();
    let island = || lab.stored().island;

    lab.press(Role::Switch, "Show in games", VK_SPACE);
    assert!(island().in_games);
    lab.press(Role::Switch, "Hide when idle", VK_SPACE);
    assert!(island().hide_idle);
    lab.press(Role::RadioButton, "Pointing", VK_RIGHT);
    assert_eq!(island().trigger, Trigger::Click);
    lab.key(VK_RIGHT);
    assert_eq!(island().trigger, Trigger::Shortcut);

    lab.press(Role::RadioButton, "Medium", VK_RIGHT);
    assert_eq!(island().size, Size::Large);
    let glass = island().glass;
    lab.press(Role::ComboBox, "Material", VK_UP);
    assert_ne!(island().glass, glass);
    lab.press(Role::RadioButton, "English", VK_RIGHT);
    assert_eq!(island().language, Language::Arabic);
    assert_eq!(stage.settings().island, island());
}

/// Which pages it has, their order and the one it opens on; the last one
/// stays.
#[test]
fn its_pages_are_chosen_ordered_and_one_opens_first() {
    let _only = common::exclusive();
    let lab = open("pages", |_| {});
    let stage = island_page::stage().unwrap();
    let island = || lab.stored().island;
    assert_eq!(island().shown(), [Page::Music, Page::Discord]);
    assert_eq!(stage.pages(), [Page::Music, Page::Discord]);

    // Two rows are a choice of "Music" and "Discord": the order is the
    // first.
    let choices = |name: &'static str| {
        let all = lab.all(Role::RadioButton).into_iter();
        all.filter(|a| a.name == name).collect::<Vec<_>>()
    };
    let discord = || choices("Discord");
    let choose = |row: usize| {
        lab.focus(choices("Music")[row].node);
        lab.key(VK_RIGHT);
    };
    assert_eq!(discord().len(), 2);
    choose(0);
    assert_eq!(island().shown(), [Page::Discord, Page::Music]);
    assert_eq!(stage.pages(), [Page::Discord, Page::Music]);
    assert_eq!(island().opens_on(), Page::Music);
    choose(1);
    assert_eq!(island().opens_on(), Page::Discord);

    lab.press(Role::Switch, "Music", VK_SPACE);
    assert_eq!(island().shown(), [Page::Discord]);
    assert!(
        !lab.get(Role::Switch, "Discord").enabled,
        "the last one stays"
    );
    assert!(discord().iter().all(|a| !a.enabled));
    lab.press(Role::Switch, "Music", VK_SPACE);
    assert_eq!(island().shown(), [Page::Discord, Page::Music]);
    assert!(lab.get(Role::Switch, "Discord").enabled);
}

/// A key changed on Shortcuts is the one the pages say from then on (they
/// said the one before until VANTA started again).
#[test]
fn a_changed_key_is_said_where_it_was() {
    let _only = common::exclusive();
    let lab = Lab::new("keys", pages::overview(), vanta::home::content(), |_| {});
    for (page, switch, action, key) in [
        (pages::island(), "Island", Action::Island, "Ctrl+Alt+F7"),
        (
            pages::overlay(),
            "Performance overlay",
            Action::Overlay,
            "Ctrl+Alt+F8",
        ),
        (
            pages::aesthetics(),
            "Widgets panel",
            Action::Widgets,
            "Ctrl+Alt+F9",
        ),
    ] {
        lab.s.choose(page).unwrap();
        lab.rest();
        let says = || lab.get(Role::Switch, switch).description;
        assert!(!says().contains(key), "{}", says());
        keys::set(action, Shortcut::parse(key));
        assert!(says().contains(key), "{}", says());
        keys::set(action, None);
        assert!(!says().contains(key), "{}", says());
    }
}

/// The island needs no overlay: its switch turns it on and off by itself.
#[test]
fn it_is_turned_on_without_the_overlay() {
    let _only = common::exclusive();
    let lab = open("off", |s| {
        // Read without the frame-rate service.
        s.overlay.metrics = vec![Metric::Cpu];
    });
    assert!(!overlay::on() && !island::on());
    assert!(lab.get(Role::Switch, "Island").enabled && !lab.is_on("Island"));
    lab.press(Role::Switch, "Island", VK_SPACE);
    assert!(lab.stored().island_enabled && island::on() && !overlay::on());
    assert!(lab.is_on("Island"));
    lab.press(Role::Switch, "Island", VK_SPACE);
    assert!(!lab.stored().island_enabled && !island::on() && !overlay::on());
}

#[test]
fn the_panels_settings_button_opens_this_page() {
    let _only = common::exclusive();
    let lab = Lab::new("button", pages::overview(), vanta::home::content(), |_| {});
    assert_eq!(lab.s.place().page, pages::overview());
    island::settings().unwrap();
    lab.rest();
    assert_eq!(lab.s.place().page, pages::island());
    assert!(lab.find(Role::Switch, "Show in games").is_some());
}

/// The user's own application: its Client ID is digits, kept as soon as
/// the field is left; then Connect asks Discord, and Disconnect forgets
/// the sign-in. The secret goes to the vault and not to the settings.
#[test]
fn an_application_of_the_users_own_connects_discord() {
    const ID: &str = "300000000000000001";
    let _only = common::exclusive();
    let pipes = fake::pipes();
    let _discord = fake::Discord::start(&pipes, 0, fake::World::default());
    let web = Arc::new(fake::FakeWeb::default());
    let vault = Arc::new(InMemory::default());
    web.tokens(1);
    {
        let (web, vault) = (Arc::clone(&web), Arc::clone(&vault));
        island::use_discord(move |_| fake::setup(&pipes, &web, &vault));
    }
    let lab = Lab::new("discord", pages::island(), island_page::content(), |s| {
        s.island_enabled = true;
    });
    let status = || island::shared().discord.borrow().status;
    let write = |field: &str, text: &str| {
        lab.focus(lab.get(Role::Edit, field).node);
        lab.key(VK_HOME);
        for _ in 0..16 {
            lab.send(WM_KEYDOWN, usize::from(VK_DELETE), 1);
        }
        lab.type_in(text);
        lab.key(VK_RETURN);
    };
    let wrong = || {
        let says = lab.get(Role::Edit, "Client ID").description;
        says.contains("A Client ID is digits only.")
    };
    assert!(!lab.get(Role::Button, "Connect").enabled);

    write("Client ID", "not digits");
    assert!(wrong());
    assert_eq!(lab.stored().island.discord.client_id, "");
    write("Client ID", ID);
    assert!(!wrong());
    assert_eq!(lab.stored().island.discord.client_id, ID);
    assert!(lab.get(Role::Button, "Connect").enabled);

    write("Client Secret", "a-secret-of-the-test");
    assert_eq!(
        vault.read(Kept::Secret).as_deref(),
        Some("a-secret-of-the-test")
    );
    let dir = vanta_core::paths::data_dir().unwrap();
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        let text = std::fs::read(file.path()).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        assert!(!text.contains("a-secret-of-the-test"), "{:?}", file.path());
    }

    lab.press(Role::Button, "Connect", VK_RETURN);
    assert!(
        lab.until(8, move || status() == Status::Connected),
        "{:?}",
        status()
    );
    lab.rest();
    assert!(vault.read(Kept::Tokens).is_some());
    lab.press(Role::Button, "Disconnect", VK_RETURN);
    assert!(lab.until(8, move || status() == Status::SignedOut));
    assert!(vault.read(Kept::Tokens).is_none());
}

/// Every page of the panel on the stage, in both languages and for both of
/// the island's: its texts whole (`02` §12).
#[test]
fn every_page_is_whole_on_the_stage() {
    let _only = common::exclusive();
    for (language, own) in [("en", Language::English), ("ar", Language::Arabic)] {
        let run = move || {
            let lab = open(&format!("stage-{language}"), |s| {
                s.language = language.into();
                s.island.language = own;
            });
            let stage = island_page::stage().unwrap();
            let mut s = lab.stored();
            let mut bad = Vec::new();
            for size in [Size::Small, Size::Medium, Size::Large] {
                s.island.size = size;
                stage.show(&s).unwrap();
                for page in Page::ALL {
                    stage.turn_to(page).unwrap();
                    assert_eq!(stage.page(), Some(page));
                    settle(&lab.ui);
                    clip::watch(true);
                    lab.ui.surfaces().redraw_all().unwrap();
                    let drawn = clip::take();
                    clip::watch(false);
                    assert!(!drawn.is_empty());
                    bad.extend(
                        drawn
                            .iter()
                            .filter(|d| d.clipped(lab.s.window().scale()))
                            .map(|d| format!("{language} {size:?} {page:?}: {:?}", d.text)),
                    );
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
        };
        // The next UI of a thread waits for the last one's queue.
        std::thread::spawn(run).join().unwrap();
    }
}

/// The page in both languages and themes, in `VANTA_SHOTS`'s folder:
/// `cargo test -p vanta --test island_page island_page_shots --
/// --ignored` (`VANTA_SHOTS_FEW`: two looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn island_page_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&look, |s| {
        s.language = language.into();
        s.appearance = theme.into();
        samples::theme(&vanta_core::paths::data_dir().unwrap(), "ember");
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    let scroll = lab.scroll();
    let view = lab
        .s
        .view()
        .with_tree(|t| t.absolute(scroll.node()))
        .unwrap();
    // The page scrolled so that what is named `name` is near its top.
    let to = |role: Role, name: &str| {
        let r = lab.rect(lab.get(role, name).node);
        let offset = scroll.state().offset.1;
        scroll.scroll_to((0.0, (offset + r.y - view.y - 64.0).max(0.0)), false);
        settle(&lab.ui);
    };
    write("top");
    to(Role::RadioButton, tr("Pointing"));
    write("behaviour");
    to(Role::Button, tr("Connect"));
    write("discord");
    scroll.scroll_to((0.0, 0.0), false);
    let stage = island_page::stage().unwrap();
    let mut s = lab.stored();
    stage.turn_to(Page::Discord).unwrap();
    write("stage-discord");
    // Its looks.
    let looks = [
        (Size::Small, Glass::Frosted, Language::English, None),
        (Size::Large, Glass::Solid, Language::Arabic, Some("ember")),
        (Size::Large, Glass::Clear, Language::English, None),
        (Size::Medium, Glass::Liquid, Language::Arabic, None),
        (Size::Medium, Glass::Satin, Language::English, None),
        (Size::Medium, Glass::Smoked, Language::Arabic, None),
    ];
    for (i, (size, glass, own, theme)) in looks.into_iter().enumerate() {
        s.island.size = size;
        s.island.glass = glass;
        s.island.language = own;
        s.themes.current = theme.map(str::to_owned);
        stage.show(&s).unwrap();
        stage.turn_to(Page::ALL[i % 2]).unwrap();
        write(&format!("look-{i}"));
    }
}
