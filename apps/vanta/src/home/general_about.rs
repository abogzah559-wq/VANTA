//! General's "About" (`07` P8, `08` §5): the version, the ways to VANTA's
//! own pages, what it is built with and under which licences, in a sheet;
//! and every address VANTA goes to by itself, each with what it is for and
//! the switch that keeps VANTA from it.
//!
//! A connection's switch is the option itself, the same as on the option's
//! own page: each follows the other. Nothing else in VANTA goes to an
//! address by itself (tested here: only the files named have a client).

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

use vanta_core::island::Page;
use vanta_core::settings::Settings;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::{Toggle, WeakToggle};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::Widget;
use vanta_ui::window::Window;
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::page_sheet::PageSheet;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf};
use crate::update_check::APP_VERSION;

/// VANTA's own pages: the button's words and where it leads (0.1.0's).
const LINKS: [(&str, &str); 3] = [
    ("Website", "https://3zt.pages.dev"),
    ("Source code", "https://github.com/abogzah559-wq/VANTA"),
    ("Discord", "https://discord.gg/87m"),
];

/// Where the licences are when their file is not beside the program.
const NOTICES_PAGE: &str = "https://github.com/abogzah559-wq/VANTA/blob/main/THIRD_PARTY.md";
/// The installer puts every licence's text beside the program under this
/// name (`cargo xtask notices`).
const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";

/// Something VANTA is built with, or takes its data from.
pub struct Credit {
    pub name: &'static str,
    /// What of it is in VANTA.
    pub what: &'static str,
    pub licence: &'static str,
    pub link: &'static str,
}

const fn credit(
    name: &'static str,
    what: &'static str,
    licence: &'static str,
    link: &'static str,
) -> Credit {
    Credit {
        name,
        what,
        licence,
        link,
    }
}

/// What `THIRD_PARTY.md` tells at length (tested: each is here).
pub const CREDITS: &[Credit] = &[
    credit(
        "RIGStats",
        "Where VANTA started from",
        "MIT",
        "https://github.com/dvalfrid/rigstats",
    ),
    credit(
        "Muelle",
        "The taskbar, and how windows are drawn",
        "MIT",
        "https://github.com/crafter-station/Muelle",
    ),
    credit(
        "Lucent",
        "Parts of the widgets and the sound controls",
        "MIT",
        "https://github.com/Ayoub-Yone/Lucent",
    ),
    credit(
        "Lucide",
        "The icons in VANTA's windows",
        "ISC",
        "https://lucide.dev",
    ),
    credit(
        "Simple Icons",
        "Discord's mark on the island",
        "CC0 1.0",
        "https://simpleicons.org",
    ),
    credit(
        "Inter",
        "The font of Latin text",
        "OFL 1.1",
        "https://github.com/rsms/inter",
    ),
    credit(
        "IBM Plex Sans Arabic",
        "The font of Arabic text",
        "OFL 1.1",
        "https://github.com/IBM/plex",
    ),
    credit(
        "JetBrains Mono",
        "The font of numbers in columns",
        "OFL 1.1",
        "https://github.com/JetBrains/JetBrainsMono",
    ),
    credit(
        "DeepFilterNet",
        "The microphone's neural noise engine",
        "MIT",
        "https://github.com/Rikorose/DeepFilterNet",
    ),
    credit(
        "nnnoiseless",
        "The microphone's lightweight noise engine",
        "BSD 3-Clause",
        "https://github.com/jneem/nnnoiseless",
    ),
    credit(
        "PresentMon",
        "How a game's frames reach the screen",
        "MIT",
        "https://github.com/GameTechDev/PresentMon",
    ),
    credit(
        "PawnIO",
        "The processor's temperature and power",
        "LGPL 2.1",
        "https://pawnio.eu",
    ),
    credit(
        "Iconify",
        "The icon library",
        "MIT, Apache 2.0, CC0, ISC",
        "https://iconify.design",
    ),
    credit(
        "Open-Meteo",
        "The weather",
        "CC BY 4.0",
        "https://open-meteo.com/",
    ),
    credit(
        "GeoNames",
        "The places you search for the weather",
        "CC BY 4.0",
        "https://www.geonames.org",
    ),
];

/// What VANTA goes to by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Updates,
    Weather,
    Library,
    Discord,
}

impl Connection {
    pub const ALL: [Connection; 4] = [
        Connection::Updates,
        Connection::Weather,
        Connection::Library,
        Connection::Discord,
    ];

    /// The row's name: what comes, and whose it is.
    pub fn name(self) -> &'static str {
        match self {
            Connection::Updates => "Updates from GitHub",
            Connection::Weather => "Weather from Open-Meteo",
            Connection::Library => "Shapes from Iconify",
            Connection::Discord => "Calls and messages from Discord",
        }
    }

    /// The addresses it goes to.
    pub fn hosts(self) -> &'static [&'static str] {
        match self {
            Connection::Updates => &["api.github.com", "github.com"],
            Connection::Weather => &["api.open-meteo.com", "geocoding-api.open-meteo.com"],
            Connection::Library => &["api.iconify.design"],
            Connection::Discord => &["discord.com", "cdn.discordapp.com"],
        }
    }

    /// What it goes there for, and what it sends.
    fn about(self) -> &'static str {
        match self {
            Connection::Updates => {
                "Asks api.github.com once a day whether there is a new version, and downloads it from github.com."
            }
            Connection::Weather => {
                "Asks api.open-meteo.com while the weather shows, for your place to about a kilometre. A place you search for goes to geocoding-api.open-meteo.com."
            }
            Connection::Library => {
                "Asks api.iconify.design for the shapes you put on your apps' icons, by the names you search for."
            }
            Connection::Discord => {
                "Once you connect it in Island: signs in at discord.com and takes the faces in your call from cdn.discordapp.com."
            }
        }
    }

    /// Whether VANTA goes there.
    pub fn on(self) -> bool {
        match self {
            Connection::Updates => stored().update_checks,
            Connection::Weather => super::weather::settings().on,
            Connection::Library => crate::iconify::on(),
            Connection::Discord => stored().island.shown().contains(&Page::Discord),
        }
    }

    /// Lets VANTA go there, or not; what shows it elsewhere follows.
    fn turn(self, on: bool) {
        match self {
            Connection::Updates => super::general_updates::turn_daily(on),
            Connection::Weather => {
                super::weather::set(|w| w.on = on);
                super::aesthetics_weather::shown_again();
            }
            Connection::Library => crate::iconify::turn(on),
            Connection::Discord => super::island_page::save(|i| {
                // One page is always there.
                if !on {
                    i.set_on(Page::Music, true);
                }
                i.set_on(Page::Discord, on);
            }),
        }
    }
}

/// Opens a link or a file (tests: a stand-in).
pub type Opener = Arc<dyn Fn(&str) + Send + Sync>;

static OPENER: Mutex<Option<Opener>> = Mutex::new(None);

/// Tests: what opens a link in place of the browser (none: the browser).
pub fn use_opener(f: Option<Opener>) {
    *OPENER.lock().unwrap_or_else(PoisonError::into_inner) = f;
}

fn open(link: &str) {
    let stand_in = OPENER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    match stand_in {
        Some(f) => f(link),
        None => crate::report::open(link),
    }
}

/// The licences' texts: the file beside the program, else the page.
fn open_notices() {
    let beside = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(NOTICES))
        .filter(|f| f.is_file());
    match beside {
        Some(f) => open(&f.to_string_lossy()),
        None => open(NOTICES_PAGE),
    }
}

/// The connections' switches, while their window lasts (kept by the page).
struct Shown {
    toggles: Vec<(Connection, WeakToggle)>,
}

thread_local! {
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
    static SHEET: PageSheet = PageSheet::default();
}

fn stored() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

/// The switches show what is so now (an option was changed on its own
/// page).
pub fn follow() {
    let Some(s) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    for (c, t) in &s.toggles {
        let on = c.on();
        if let Some(Err(e)) = t
            .upgrade()
            .filter(|t| t.is_on() != on)
            .map(|t| t.set_on(on))
        {
            crate::log::error("about", &e);
        }
    }
}

/// A title and the column under it, as each of the page's groups has.
fn titled(b: &mut Builder, frame: &Frame, name: &str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr(name), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    column
}

/// Builds the section into the General page.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let column = titled(b, frame, "About");
    about(b, frame, column, page, index)?;
    connections(b, frame, column, page, index)
}

/// What the connections' card is called.
const CONNECTIONS: &str = "Where VANTA connects";

fn connections(
    b: &mut Builder,
    frame: &Frame,
    column: NodeId,
    page: usize,
    index: &mut Index<Spot>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let title = Label::new(
        &cx,
        b.tree(),
        tr(CONNECTIONS),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(column, title.node());
    b.still(title);
    let mut rows = Vec::new();
    let mut toggles = Vec::new();
    for c in Connection::ALL {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(c.on());
        toggle.on_change(move |on| c.turn(on));
        let node = toggle.node();
        toggles.push((c, toggle.downgrade()));
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(c.name()),
            Some(tr(c.about())),
            Trailing::Toggle(toggle),
        )?
        .wrap(b.tree());
        index.add(
            c.name(),
            arabic(c.name()),
            ("General", arabic("General")),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(node),
            },
        );
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(CONNECTIONS), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    let rest = Label::new(
        &cx,
        b.tree(),
        tr("VANTA goes nowhere else by itself. A calendar link you add, and the connection test in Device health, go where they say."),
        Style::CAPTION,
        TEXT_SECONDARY,
    );
    b.tree().append(column, rest.node());
    b.still(rest);
    let shown = Rc::new(Shown { toggles });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    b.keep(shown);
    Ok(())
}

fn about(
    b: &mut Builder,
    frame: &Frame,
    column: NodeId,
    page: usize,
    index: &mut Index<Spot>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let ends = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    let mut buttons = Vec::new();
    for (name, link) in LINKS {
        let button = Button::new(&cx, b.tree(), tr(name), Variant::Secondary)?.describe(link);
        button.on_invoke(move || open(link));
        b.tree().append(ends, button.node());
        buttons.push(button);
    }
    let version = SettingRow::new(
        &cx,
        b.tree(),
        None,
        &trf("VANTA {}", &[&APP_VERSION]),
        Some(tr("Free and open source, under the MIT licence.")),
        Trailing::Control(ends),
    )?
    .told();
    let licences = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Credits and licences"),
        Some(tr("What VANTA is built with, and whose work it is.")),
        Trailing::Chevron,
    )?;
    licences.on_invoke(|| SHEET.with(|s| s.open("General")));
    let from = licences.node();
    for (name, row) in [
        ("About VANTA", version.node()),
        ("Credits and licences", from),
    ] {
        index.add(
            name,
            arabic(name),
            ("General", arabic("General")),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: (row == from).then_some(from),
            },
        );
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("About"), vec![version, licences])?;
    b.tree().append(column, group.node());
    b.live(group);
    for button in buttons {
        b.live(button);
    }
    if SHEET.with(PageSheet::wanted) {
        sheet(b, from)?;
    }
    Ok(())
}

/// What something is, and the licence it is under, in one line.
fn under(what: &str, licence: &str) -> String {
    trf("{} · {}", &[&what, &licence])
}

/// The credits: what VANTA is built with, then the shapes your apps wear
/// whose makers ask to be named (`07` P1.5).
fn sheet(b: &mut Builder, from: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let all = Button::new(
        &cx,
        b.tree(),
        tr("Every licence's text"),
        Variant::Secondary,
    )?;
    all.on_invoke(open_notices);
    let worn = vanta_core::paths::data_dir()
        .map(|dir| crate::app_choice::Choices::load(&dir).credits())
        .unwrap_or_default();
    SHEET.with(|s| {
        s.build(b, tr("Credits and licences"), from, Some(all), |b, body| {
            let mut rows = Vec::new();
            for c in CREDITS {
                let row = SettingRow::new(
                    &cx,
                    b.tree(),
                    None,
                    c.name,
                    Some(&under(tr(c.what), c.licence)),
                    Trailing::Link,
                )?
                .wrap(b.tree());
                row.on_invoke(|| open(c.link));
                rows.push(row);
            }
            let group = SettingGroup::new(&cx, b.tree(), tr("Credits and licences"), rows)?;
            b.tree().append(body, group.node());
            b.live(group);
            if worn.is_empty() {
                return Ok(());
            }
            let title = Label::new(
                &cx,
                b.tree(),
                tr("Shapes your apps wear"),
                Style::BODY_STRONG,
                TEXT_PRIMARY,
            )
            .heading();
            b.tree().append(body, title.node());
            b.still(title);
            let mut rows = Vec::new();
            for c in worn {
                let row = SettingRow::new(
                    &cx,
                    b.tree(),
                    None,
                    &c.set,
                    Some(&under(&trf("By {}", &[&c.author]), &c.licence)),
                    Trailing::Link,
                )?
                .wrap(b.tree());
                let link = if c.author_url.is_empty() {
                    c.licence_url
                } else {
                    c.author_url
                };
                row.on_invoke(move || open(&link));
                rows.push(row);
            }
            let group = SettingGroup::new(&cx, b.tree(), tr("Shapes your apps wear"), rows)?;
            b.tree().append(body, group.node());
            b.live(group);
            Ok(())
        })
    })
}

/// The page was made: the credits open when they are asked for.
pub fn wire(window: &Window) {
    SHEET.with(|s| s.wire(window));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn sources(at: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// Only these files have a client: what they ask is what About lists,
    /// and the calendar's link, which the user gives.
    #[test]
    fn nothing_else_goes_anywhere() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut all = Vec::new();
        for dir in [
            "src",
            "../vanta-capture/src",
            "../vanta-fps/src",
            "../vanta-guard/src",
            "../vanta-hook/src",
            "../vanta-setup/src",
            "../../crates",
        ] {
            let dir = root.join(dir);
            if dir.is_dir() {
                sources(&dir, &mut all);
            }
        }
        assert!(all.len() > 200, "{}", all.len());
        let mut asks: Vec<String> = all
            .iter()
            .filter(|p| {
                let text = std::fs::read_to_string(p).unwrap();
                // (In two parts: this file names them.)
                [
                    concat!("ureq", "::"),
                    concat!("Win", "Http"),
                    concat!("Internet", "Open"),
                ]
                .iter()
                .any(|w| text.contains(w))
            })
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        asks.sort();
        asks.dedup();
        assert_eq!(
            asks,
            [
                "calendar.rs",
                "iconify.rs",
                "update_check.rs",
                "weather.rs",
                "web.rs"
            ]
        );
    }

    #[test]
    fn about_lists_the_hosts_that_are_asked() {
        let host = |url: &str| {
            url.strip_prefix("https://")
                .and_then(|r| r.split('/').next())
                .unwrap()
                .to_owned()
        };
        let asked = |c: Connection| {
            c.hosts()
                .iter()
                .map(|h| (*h).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            asked(Connection::Updates),
            crate::update_check::ASKED.map(&host)
        );
        let place = vanta_core::weather::Place {
            name: "x".into(),
            region: String::new(),
            latitude: 1.0,
            longitude: 1.0,
            mine: false,
        };
        assert_eq!(
            asked(Connection::Weather),
            [
                host(&vanta_core::weather::forecast_url(&place)),
                host(&vanta_core::weather::search_url("x", "en"))
            ]
        );
        assert_eq!(
            asked(Connection::Library),
            [host(&crate::iconify::search_url("x"))]
        );
        assert_eq!(
            asked(Connection::Discord),
            crate::discord::web::ASKED.map(&host)
        );
    }

    /// In an Arabic line the licence stands after the name before it, not
    /// between it and the words that lead to it.
    #[test]
    fn a_licence_follows_a_latin_name_in_an_arabic_line() {
        crate::i18n::set_language("en");
        assert_eq!(under("VANTA", "MIT"), "VANTA · MIT");
        crate::i18n::set_language("ar");
        assert_eq!(under("VANTA", "MIT"), "VANTA\u{200F} · MIT");
    }

    /// Every part of `THIRD_PARTY.md` is credited, with its licence.
    #[test]
    fn every_third_party_is_credited() {
        let md = include_str!("../../../../THIRD_PARTY.md");
        for title in md.lines().filter_map(|l| l.strip_prefix("## ")) {
            for name in title.split(" and ").flat_map(|t| t.split(", ")) {
                assert!(CREDITS.iter().any(|c| c.name == name), "{name}");
            }
        }
        for c in CREDITS {
            assert!(c.link.starts_with("https://"), "{}", c.name);
            assert!(md.contains(c.name), "{}", c.name);
        }
    }
}
