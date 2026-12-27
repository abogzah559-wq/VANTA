//! Which shape of the icon library to offer for an app, and how sure the
//! match is. Nothing is asked of the library for this: the names carried in
//! the app (`icon_index`) answer, so every app on the PC can be gone
//! through at once.
//!
//! What is tried, surest first:
//! 1. the app's own mark, by its name (whole, then without its last word);
//! 2. the mark of the product the program says it is part of;
//! 3. the mark of who made it (from the program's properties);
//! 4. a drawing for the kind of app it is (a game, a browser).
//!
//! A name that only partly fits offers nothing ("Call of Duty" is not a
//! telephone).

use crate::icon_index::Index;
use crate::iconify::{self, Hit};
use std::collections::HashMap;

/// How the shape was arrived at, surest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    /// The app's own mark, under its whole name.
    Name,
    /// Its mark under its name without a word that says which edition it
    /// is ("Discord Canary"), or a drawing of exactly what it is called.
    Close,
    /// A mark under its name without its last word, which may be another
    /// thing altogether ("Rocket League" is not Rocket).
    Part,
    /// The mark of who made it.
    Maker,
    /// A drawing for its kind.
    Kind,
}

impl How {
    /// Sure enough to be switched on without the user looking.
    pub fn sure(self) -> bool {
        matches!(self, How::Name | How::Close)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    Game,
    Browser,
    #[default]
    Other,
}

/// What is known of an app.
#[derive(Debug, Clone, Default)]
pub struct About {
    /// As its shortcut is called.
    pub name: String,
    /// `ProductName` and `CompanyName` of its program, when it has them.
    pub product: Option<String>,
    pub maker: Option<String>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub hit: Hit,
    pub how: How,
}

/// The drawings offered for a kind of app.
const GAME: &str = "tabler:device-gamepad-2";
const BROWSER: &str = "tabler:world";

/// Last words that say which edition of an app it is, not which app.
const EDITIONS: [&str; 30] = [
    "canary",
    "beta",
    "alpha",
    "dev",
    "nightly",
    "insiders",
    "insider",
    "preview",
    "ptb",
    "stable",
    "client",
    "desktop",
    "player",
    "hub",
    "installer",
    "updater",
    "pro",
    "lite",
    "free",
    "portable",
    "classic",
    "community",
    "enterprise",
    "professional",
    "personal",
    "edition",
    "studio",
    "browser",
    "messenger",
    "for",
];

/// Words after a maker's name that are not its name ("Valve Corporation").
const FORMS: [&str; 20] = [
    "inc",
    "llc",
    "ltd",
    "limited",
    "corporation",
    "corp",
    "co",
    "gmbh",
    "sa",
    "ab",
    "bv",
    "srl",
    "sro",
    "oy",
    "pty",
    "plc",
    "ag",
    "kg",
    "company",
    "the",
];

/// Words a maker's name often ends with that its mark is not listed under
/// ("Brave Software" → "brave").
const TRADES: [&str; 17] = [
    "software",
    "entertainment",
    "studios",
    "studio",
    "interactive",
    "games",
    "technologies",
    "technology",
    "systems",
    "labs",
    "team",
    "group",
    "foundation",
    "project",
    "authors",
    "developers",
    "contributors",
];

/// Folders games are installed in, as they appear in a program's path.
const GAME_FOLDERS: [&str; 9] = [
    "\\steamapps\\common\\",
    "\\riot games\\",
    "\\gog galaxy\\games\\",
    "\\gog games\\",
    "\\xboxgames\\",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\origin games\\",
    "\\epic games\\",
];

/// Addresses that start a game through its store.
const GAME_LINKS: [&str; 5] = [
    "steam://rungameid/",
    "com.epicgames.launcher://apps/",
    "uplay://launch/",
    "origin://launchgame/",
    "battlenet://",
];

const BROWSERS: [&str; 13] = [
    "chrome",
    "msedge",
    "firefox",
    "brave",
    "opera",
    "vivaldi",
    "chromium",
    "librewolf",
    "waterfox",
    "zen",
    "arc",
    "thorium",
    "floorp",
];

/// The kind of app a shortcut starts, from its program's path (in any
/// letters) or, for a link, its text.
pub fn kind_of(program: Option<&str>, link: Option<&str>) -> Kind {
    if let Some(text) = link {
        let text = text.to_lowercase();
        if GAME_LINKS.iter().any(|l| text.contains(l)) {
            return Kind::Game;
        }
    }
    let Some(program) = program else {
        return Kind::Other;
    };
    let program = program.to_lowercase().replace('/', "\\");
    let file = program.rsplit('\\').next().unwrap_or("");
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    if BROWSERS.contains(&stem) {
        return Kind::Browser;
    }
    // A store's own launcher lives in its games' folder and is no game.
    let launcher = stem.contains("launcher") || program.contains("\\launcher\\");
    if !launcher && GAME_FOLDERS.iter().any(|f| program.contains(f)) {
        return Kind::Game;
    }
    Kind::Other
}

/// The list's shapes by what they are called, how they are drawn aside
/// ("discord" is "brand-discord-filled" too): made once, so that going
/// through every app on the PC reads the list once, not once per app.
pub struct Names<'a> {
    index: &'a Index,
    /// What a shape is called, written as one word → where it is in the
    /// list (collection, name).
    called: HashMap<String, Vec<(usize, usize)>>,
}

impl<'a> Names<'a> {
    pub fn new(index: &'a Index) -> Names<'a> {
        let mut called: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (si, set) in index.sets.iter().enumerate() {
            for (ni, name) in set.names.iter().enumerate() {
                let core: String = name
                    .split('-')
                    .filter(|t| !iconify::STYLE_WORDS.contains(t))
                    .collect();
                if !core.is_empty() {
                    called.entry(core).or_default().push((si, ni));
                }
            }
        }
        Names { index, called }
    }

    /// The shape called exactly `words`, an app's mark before a drawing
    /// (then the collections' order, the plainest name first); with
    /// `marks_only` nothing but a mark will do.
    fn exact(&self, words: &str, marks_only: bool) -> Option<Hit> {
        let glued: String = words.split(' ').collect();
        // Two letters name nothing.
        if glued.chars().count() < 3 {
            return None;
        }
        let (brand, si, ni) = self
            .called
            .get(&glued)?
            .iter()
            .map(|&(si, ni)| {
                let set = &self.index.sets[si];
                (iconify::is_brand(&set.prefix, &set.names[ni]), si, ni)
            })
            .min_by_key(|&(brand, si, ni)| (!brand, si, self.index.sets[si].names[ni].len()))?;
        if marks_only && !brand {
            return None;
        }
        let set = &self.index.sets[si];
        Some(Hit {
            id: format!("{}:{}", set.prefix, set.names[ni]),
            set: set.name.clone(),
            licence: set.licence.clone(),
            palette: set.palette,
            credit: None,
        })
    }
}

/// A maker's name as its mark would be listed, widest first: without its
/// legal form, then without the trade it ends with.
fn maker_names(maker: &str) -> Vec<String> {
    let mut words: Vec<String> = iconify::name_words(maker)
        .into_iter()
        .filter(|w| !FORMS.contains(&w.as_str()))
        .collect();
    let mut out = Vec::new();
    while !words.is_empty() {
        out.push(words.join(" "));
        if words.len() < 2 || !TRADES.contains(&words[words.len() - 1].as_str()) {
            break;
        }
        words.pop();
    }
    out
}

/// The shape to offer for an app, or none when nothing fits well enough.
pub fn pick(names: &Names<'_>, about: &About) -> Option<Pick> {
    let found = |hit: Hit, how: How| Some(Pick { hit, how });
    let words = iconify::name_words(&about.name);
    let (whole, written) = (words.join(" "), iconify::tidy(&about.name));
    for step in iconify::steps(&about.name) {
        if step == whole || step == written {
            if let Some(hit) = names.exact(&step, true) {
                return found(hit, How::Name);
            }
            if let Some(hit) = names.exact(&step, false) {
                return found(hit, How::Close);
            }
            continue;
        }
        // A shorter name stands for the app only when it leaves out no
        // more than its last word ("Discord Canary", not "Call of Duty").
        let kept = step.split(' ').count();
        if words.len().saturating_sub(kept) <= 1 {
            if let Some(hit) = names.exact(&step, true) {
                let edition = words
                    .get(kept)
                    .is_some_and(|w| EDITIONS.contains(&w.as_str()));
                return found(hit, if edition { How::Close } else { How::Part });
            }
        }
    }
    if let Some(product) = &about.product {
        let product = iconify::name_words(product).join(" ");
        if product != whole {
            if let Some(hit) = names.exact(&product, true) {
                return found(hit, How::Close);
            }
        }
    }
    if let Some(maker) = &about.maker {
        for name in maker_names(maker) {
            if let Some(hit) = names.exact(&name, true) {
                return found(hit, How::Maker);
            }
        }
    }
    let drawing = match about.kind {
        Kind::Game => GAME,
        Kind::Browser => BROWSER,
        Kind::Other => return None,
    };
    names
        .index
        .hit(drawing)
        .and_then(|hit| found(hit, How::Kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon_index::Set;
    use proptest::prelude::*;

    fn set(prefix: &str, palette: bool, names: &[&str]) -> Set {
        Set {
            prefix: prefix.to_owned(),
            name: prefix.to_owned(),
            licence: "MIT".to_owned(),
            palette,
            names: names.iter().map(|n| (*n).to_owned()).collect(),
        }
    }

    fn index() -> Index {
        Index {
            sets: vec![
                set(
                    "simple-icons",
                    false,
                    &[
                        "blender",
                        "brave",
                        "discord",
                        "epicgames",
                        "obsstudio",
                        "origin",
                        "riotgames",
                        "steam",
                        "valve",
                    ],
                ),
                set(
                    "logos",
                    true,
                    &["discord-icon", "visual-studio", "visual-studio-code"],
                ),
                set(
                    "tabler",
                    false,
                    &[
                        "blender",
                        "brand-discord",
                        "calculator",
                        "device-gamepad-2",
                        "phone-call",
                        "world",
                    ],
                ),
                set("mdi", false, &["calculator", "call", "note", "notes"]),
            ],
        }
    }

    fn about(name: &str) -> About {
        About {
            name: name.to_owned(),
            ..About::default()
        }
    }

    fn got(a: &About) -> Option<(String, How)> {
        pick(&Names::new(&index()), a).map(|p| (p.hit.id, p.how))
    }

    fn is(id: &str, how: How) -> Option<(String, How)> {
        Some((id.to_owned(), how))
    }

    #[test]
    fn an_apps_own_mark_under_its_whole_name_is_the_surest() {
        assert_eq!(
            got(&about("Discord")),
            is("simple-icons:discord", How::Name)
        );
        // The program, not the kitchen one.
        assert_eq!(
            got(&about("Blender 5.1")),
            is("simple-icons:blender", How::Name)
        );
        // Words the library writes as one, or with dashes.
        assert_eq!(
            got(&about("Epic Games Launcher")),
            is("simple-icons:epicgames", How::Name)
        );
        assert_eq!(
            got(&about("OBS Studio (64bit)")),
            is("simple-icons:obsstudio", How::Name)
        );
        assert_eq!(
            got(&about("Visual Studio Code")),
            is("logos:visual-studio-code", How::Name)
        );
    }

    #[test]
    fn a_shorter_name_or_a_drawing_of_the_name_is_close() {
        // Without its last word.
        assert_eq!(
            got(&about("Discord Canary")),
            is("simple-icons:discord", How::Close)
        );
        assert_eq!(
            got(&about("Visual Studio Installer")),
            is("logos:visual-studio", How::Close)
        );
        // Without a last word that may make it another thing: offered, but
        // not switched on unasked.
        assert_eq!(
            got(&about("Origin Kingdom")),
            is("simple-icons:origin", How::Part)
        );
        assert!(!How::Part.sure());
        // No mark, but a drawing called exactly what the app is called.
        assert_eq!(
            got(&about("Calculator")),
            is("tabler:calculator", How::Close)
        );
    }

    #[test]
    fn a_name_that_only_partly_fits_offers_nothing() {
        // Not a telephone, and not the store called Origin.
        assert_eq!(got(&about("Call of Duty®: Modern Warfare III")), None);
        assert_eq!(got(&about("Call of Duty")), None);
        assert_eq!(got(&about("Origin of the Lost Kingdom")), None);
        // A drawing never stands for a name cut short.
        assert_eq!(got(&about("Note Station Client")), None);
        // Too short to name anything, or nothing known at all.
        assert_eq!(got(&about("S H - Chrome")), None);
        assert_eq!(got(&about("شفاف")), None);
        assert_eq!(got(&about("")), None);
        assert_eq!(got(&about("Dying Light: The Beast")), None);
    }

    #[test]
    fn then_the_product_the_maker_and_the_kind() {
        let mut a = about("Play Now");
        a.product = Some("Steam".to_owned());
        assert_eq!(got(&a), is("simple-icons:steam", How::Close));

        let mut a = about("Half-Life 2");
        a.maker = Some("Valve Corporation".to_owned());
        a.kind = Kind::Game;
        assert_eq!(got(&a), is("simple-icons:valve", How::Maker));

        // "Riot Games, Inc." is listed as one word; "Brave Software, Inc."
        // under its first.
        let mut a = about("VALORANT");
        a.maker = Some("Riot Games, Inc.".to_owned());
        assert_eq!(got(&a), is("simple-icons:riotgames", How::Maker));
        a.maker = Some("Brave Software, Inc.".to_owned());
        assert_eq!(got(&a), is("simple-icons:brave", How::Maker));

        // Nobody's mark: a drawing for what it is.
        let mut a = about("Assetto Corsa");
        a.maker = Some("Kunos Simulazioni".to_owned());
        a.kind = Kind::Game;
        assert_eq!(got(&a), is("tabler:device-gamepad-2", How::Kind));
        a.kind = Kind::Browser;
        assert_eq!(got(&a), is("tabler:world", How::Kind));
        a.kind = Kind::Other;
        assert_eq!(got(&a), None);

        // Only the first two are switched on unasked.
        assert!(How::Name.sure() && How::Close.sure());
        assert!(!How::Maker.sure() && !How::Kind.sure());
    }

    #[test]
    fn a_makers_name_is_tried_without_its_form_and_trade() {
        assert_eq!(maker_names("Valve Corporation"), ["valve"]);
        assert_eq!(maker_names("Riot Games, Inc."), ["riot games", "riot"]);
        assert_eq!(
            maker_names("Brave Software, Inc."),
            ["brave software", "brave"]
        );
        // A trade alone is a name ("Games"), and nothing is nothing.
        assert_eq!(maker_names("Studios Ltd."), ["studios"]);
        assert!(maker_names("Inc.").is_empty());
        assert!(maker_names("").is_empty());
    }

    #[test]
    fn the_kind_is_read_from_where_the_shortcut_leads() {
        let p = |s: &'static str| kind_of(Some(s), None);
        assert_eq!(
            p(r"D:\SteamLibrary\steamapps\common\Game\Game.exe"),
            Kind::Game
        );
        assert_eq!(p(r"C:\Riot Games\VALORANT\live\VALORANT.exe"), Kind::Game);
        assert_eq!(p(r"C:\XboxGames\Forza\Content\forza.exe"), Kind::Game);
        assert_eq!(
            p(r"C:\Program Files\Epic Games\Fortnite\Binaries\Fortnite.exe"),
            Kind::Game
        );
        // The store's own launcher is no game.
        assert_eq!(
            p(
                r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"
            ),
            Kind::Other
        );
        assert_eq!(
            p(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            Kind::Browser
        );
        assert_eq!(
            p(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\BRAVE.EXE"),
            Kind::Browser
        );
        assert_eq!(p(r"C:\Windows\notepad.exe"), Kind::Other);
        assert_eq!(
            kind_of(
                None,
                Some("[InternetShortcut]\nURL=steam://rungameid/730\n")
            ),
            Kind::Game
        );
        assert_eq!(
            kind_of(None, Some("[InternetShortcut]\nURL=https://example.com\n")),
            Kind::Other
        );
        assert_eq!(kind_of(None, None), Kind::Other);
    }

    proptest! {
        /// Whatever an app is called and whoever made it, picking never
        /// panics, offers only a shape the list holds, and a drawing for a
        /// kind only when the kind is known.
        #[test]
        fn any_app_can_be_picked_for(
            name in "\\PC{0,40}",
            product in proptest::option::of("\\PC{0,24}"),
            maker in proptest::option::of("\\PC{0,24}"),
            kind in 0u8..3,
        ) {
            let index = index();
            let about = About {
                name,
                product,
                maker,
                kind: [Kind::Game, Kind::Browser, Kind::Other][kind as usize],
            };
            if let Some(p) = pick(&Names::new(&index), &about) {
                prop_assert!(index.hit(&p.hit.id).is_some());
                if p.how == How::Kind {
                    prop_assert!(about.kind != Kind::Other);
                }
            }
        }

        /// Any path and any link text give a kind without panicking.
        #[test]
        fn any_shortcut_has_a_kind(program in proptest::option::of("\\PC{0,60}"), link in proptest::option::of("\\PC{0,60}")) {
            let _ = kind_of(program.as_deref(), link.as_deref());
        }
    }

    /// With the list the app carries: apps people have get their own mark.
    #[test]
    fn well_known_apps_get_their_mark_from_the_real_list() {
        let index = crate::icon_index::bundled();
        let t = std::time::Instant::now();
        let names = Names::new(&index);
        println!("names by what they are called in {:?}", t.elapsed());
        for (name, id, how) in [
            ("Discord", "simple-icons:discord", How::Name),
            ("Discord Canary", "simple-icons:discord", How::Close),
            ("Steam", "simple-icons:steam", How::Name),
            ("Spotify", "simple-icons:spotify", How::Name),
            ("Google Chrome", "simple-icons:googlechrome", How::Name),
            ("Brave", "simple-icons:brave", How::Name),
            ("Blender 5.1", "simple-icons:blender", How::Name),
            ("Epic Games Launcher", "simple-icons:epicgames", How::Name),
            ("OBS Studio", "simple-icons:obsstudio", How::Name),
        ] {
            let p = pick(&names, &about(name)).unwrap_or_else(|| panic!("{name}"));
            assert_eq!((p.hit.id.as_str(), p.how), (id, how), "{name}");
        }
        for name in [
            "Call of Duty®",
            "Dying Light: The Beast",
            "3zT Downloader",
            "S H - Chrome",
        ] {
            assert_eq!(pick(&names, &about(name)), None, "{name}");
        }
        // The drawings for a kind are in the list.
        assert!(index.hit(GAME).is_some() && index.hit(BROWSER).is_some());
    }
}
