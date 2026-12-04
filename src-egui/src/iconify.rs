//! The icon library: shapes found by name in Iconify's public collections
//! (`api.iconify.design`), only from collections whose licence asks for no
//! credit inside the icon. Everything fetched is kept on disk, so a shape
//! chosen once works without the internet. Only the words searched for are
//! sent.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

const HOST: &str = "https://api.iconify.design";
/// How many shapes one search asks for (before the licences are sifted).
const LIMIT: u32 = 120;
/// How long a search's answer is good for; an older one still serves
/// without the internet.
const FRESH: Duration = Duration::from_secs(7 * 24 * 3600);

/// One shape found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// `prefix:name`, as Iconify writes it.
    pub id: String,
    /// The collection's name ("Tabler Icons").
    pub set: String,
    /// The collection's licence ("MIT").
    pub licence: String,
    /// It carries its own colours (a logo), so it isn't recoloured.
    pub palette: bool,
}

/// Why nothing came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// No answer from the library (no internet, or it is down).
    Offline,
    /// It answered with something that isn't what was asked for.
    Unreadable,
}

/// Licences that let the shape be used with no credit drawn into it.
pub fn free_licence(spdx: &str) -> bool {
    matches!(spdx, "MIT" | "Apache-2.0" | "CC0-1.0" | "ISC")
}

/// `prefix` and `name` of an id, when both are made only of the characters
/// Iconify uses (so they are safe in an address and a file name).
pub fn parts(id: &str) -> Option<(&str, &str)> {
    let (prefix, name) = id.split_once(':')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 96
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    (plain(prefix) && plain(name)).then_some((prefix, name))
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    icons: Vec<String>,
    #[serde(default)]
    collections: BTreeMap<String, Collection>,
}

#[derive(Deserialize)]
struct Collection {
    #[serde(default)]
    name: String,
    #[serde(default)]
    license: Licence,
    #[serde(default)]
    palette: bool,
}

#[derive(Deserialize, Default)]
struct Licence {
    #[serde(default)]
    spdx: String,
}

/// The shapes in a search's answer whose collection has a free licence, in
/// the library's order. `None` when the answer isn't one.
pub fn parse_search(json: &str) -> Option<Vec<Hit>> {
    let answer: Answer = serde_json::from_str(json).ok()?;
    Some(
        answer
            .icons
            .iter()
            .filter_map(|id| {
                let (prefix, _) = parts(id)?;
                let set = answer.collections.get(prefix)?;
                free_licence(&set.license.spdx).then(|| Hit {
                    id: id.clone(),
                    set: set.name.clone(),
                    licence: set.license.spdx.clone(),
                    palette: set.palette,
                })
            })
            .collect(),
    )
}

/// The words as searched: trimmed, lower case, one space between them.
pub fn tidy(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// What to search for an app called `name`: its first words, without a
/// version, "Launcher", brackets or marks ("Call of Duty®" → "call of duty").
pub fn query_for(name: &str) -> String {
    let spaced = name
        .replace(" - ", "|")
        .replace(" – ", "|")
        .replace(" — ", "|");
    let cut = spaced.split(['(', '[', '|', ':']).next().unwrap_or(name);
    let words: Vec<String> = cut
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .filter(|w| !matches!(w.as_str(), "launcher" | "app" | "exe" | "shortcut" | "x64"))
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .take(3)
        .collect();
    words.join(" ")
}

pub(crate) fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn search_url(query: &str) -> String {
    format!("{HOST}/search?query={}&limit={LIMIT}", encode(&tidy(query)))
}

pub fn svg_url(prefix: &str, name: &str) -> String {
    format!("{HOST}/{prefix}/{name}.svg")
}

fn dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("VANTA").join("iconify"))
}

fn search_file(query: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tidy(query).hash(&mut h);
    Some(
        dir()?
            .join("search")
            .join(format!("{:016x}.json", h.finish())),
    )
}

fn svg_file(prefix: &str, name: &str) -> Option<PathBuf> {
    Some(dir()?.join(prefix).join(format!("{name}.svg")))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(Duration::from_secs(12)))
        .user_agent("VANTA")
        .build()
        .new_agent()
}

pub(crate) fn fetch(url: &str) -> Result<String, Failed> {
    let mut answer = agent().get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(_) => Failed::Unreadable,
        _ => Failed::Offline,
    })?;
    answer
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| Failed::Unreadable)
}

fn keep(path: &std::path::Path, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

/// The shapes for `query`. A kept answer younger than a week is used as it
/// is; an older one only when the library can't be reached. Slow: call it
/// off the UI thread.
pub fn search(query: &str) -> Result<Vec<Hit>, Failed> {
    if tidy(query).is_empty() {
        return Ok(Vec::new());
    }
    let file = search_file(query);
    let kept = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    let fresh = file
        .as_ref()
        .and_then(|f| f.metadata().ok()?.modified().ok()?.elapsed().ok())
        .is_some_and(|age| age < FRESH);
    if fresh {
        if let Some(hits) = kept.as_deref().and_then(parse_search) {
            return Ok(hits);
        }
    }
    match fetch(&search_url(query)) {
        Ok(text) => {
            let hits = parse_search(&text).ok_or(Failed::Unreadable)?;
            if let Some(f) = &file {
                keep(f, &text);
            }
            Ok(hits)
        }
        Err(why) => kept.as_deref().and_then(parse_search).ok_or(why),
    }
}

/// Words in a shape's name that say how it is drawn, not what it is.
const STYLE_WORDS: [&str; 16] = [
    "brand", "logo", "icon", "fill", "filled", "outline", "outlined", "line", "solid", "bold",
    "twotone", "rounded", "round", "sharp", "baseline", "alt",
];

/// Whether the shape comes from a collection of apps' and companies' marks.
fn is_brand(prefix: &str, name: &str) -> bool {
    matches!(
        prefix,
        "simple-icons" | "logos" | "cib" | "devicon" | "devicon-plain" | "skill-icons" | "brandico"
    ) || name.starts_with("brand-")
        || name.ends_with("-brand")
}

/// The shape among `hits` that best stands for an app searched as
/// `query`: one named exactly so, or starting with its first word; an
/// app's own mark before a drawing of the word (Blender the program, not
/// the kitchen one). With `brand_only` nothing but a mark will do — for a
/// name cut short ("call of duty" → "call" must not become a telephone).
pub fn best<'a>(hits: &'a [Hit], query: &str, brand_only: bool) -> Option<&'a Hit> {
    let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
    let first = *words.first()?;
    if first.chars().count() < 3 {
        return None;
    }
    let (joined, glued) = (words.join("-"), words.concat());
    hits.iter()
        .enumerate()
        .filter_map(|(i, hit)| {
            let (prefix, name) = parts(&hit.id)?;
            let brand = is_brand(prefix, name);
            if brand_only && !brand {
                return None;
            }
            let core: Vec<&str> = name
                .split('-')
                .filter(|t| !STYLE_WORDS.contains(t))
                .collect();
            let whole = core.join("-");
            let mut score = if whole == joined || whole == glued {
                100
            } else if core.first() == Some(&first) {
                60 - 5 * (core.len() as i32 - 1)
            } else {
                return None;
            };
            if brand {
                score += 30;
            }
            if !hit.palette {
                score += 10;
            }
            if name
                .split('-')
                .any(|t| matches!(t, "outline" | "outlined" | "line"))
            {
                score -= 2;
            }
            // Equal scores: the library's own order.
            Some((score, std::cmp::Reverse(i), hit))
        })
        .max_by_key(|(score, at, _)| (*score, *at))
        .map(|(_, _, hit)| hit)
}

/// The shape to suggest for an app called `name`, by its full name first
/// and then by fewer of its words. `Ok(None)` when nothing fits. Slow:
/// call it off the UI thread.
pub fn suggest(name: &str) -> Result<Option<Hit>, Failed> {
    let mut query = query_for(name);
    let mut cut = false;
    while !query.is_empty() {
        if let Some(hit) = best(&search(&query)?, &query, cut) {
            return Ok(Some(hit.clone()));
        }
        match query.rsplit_once(' ') {
            Some((shorter, _)) => query = shorter.to_owned(),
            None => break,
        }
        cut = true;
    }
    Ok(None)
}

/// Whether `text` is an SVG picture (and not, say, an error page).
fn is_svg(text: &str) -> bool {
    text.trim_start().starts_with("<svg") && text.len() < 1024 * 1024
}

/// The shape's SVG as kept on disk; `None` when it was never fetched.
pub fn kept_svg(id: &str) -> Option<String> {
    let (prefix, name) = parts(id)?;
    std::fs::read_to_string(svg_file(prefix, name)?)
        .ok()
        .filter(|t| is_svg(t))
}

/// Keeps a shape that came from somewhere else (an icon pack) as if it had
/// been fetched. `false` when it isn't a shape.
pub fn keep_svg(id: &str, svg: &str) -> bool {
    let Some((prefix, name)) = parts(id) else {
        return false;
    };
    if !is_svg(svg) {
        return false;
    }
    match svg_file(prefix, name) {
        Some(f) => {
            keep(&f, svg);
            f.is_file()
        }
        None => false,
    }
}

/// The shape's SVG, from disk or the library. Slow: call it off the UI
/// thread.
pub fn svg(id: &str) -> Result<String, Failed> {
    if let Some(text) = kept_svg(id) {
        return Ok(text);
    }
    let (prefix, name) = parts(id).ok_or(Failed::Unreadable)?;
    let text = fetch(&svg_url(prefix, name))?;
    if !is_svg(&text) {
        return Err(Failed::Unreadable);
    }
    if let Some(f) = svg_file(prefix, name) {
        keep(&f, &text);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"icons":["tabler:home","logos:discord-icon","fa:home","odd:thing","Bad:Name"],
        "total":5,"limit":120,"start":0,
        "collections":{
          "tabler":{"name":"Tabler Icons","license":{"title":"MIT","spdx":"MIT"},"palette":false},
          "logos":{"name":"SVG Logos","license":{"title":"CC0","spdx":"CC0-1.0"},"palette":true},
          "fa":{"name":"Font Awesome 4","license":{"title":"Open Font License","spdx":"OFL-1.1"}},
          "odd":{"name":"No licence given"}
        },"request":{"query":"home"}}"#;

    #[test]
    fn only_shapes_with_a_free_licence_are_shown() {
        let hits = parse_search(ANSWER).unwrap();
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["tabler:home", "logos:discord-icon"]);
        assert_eq!(hits[0].set, "Tabler Icons");
        assert_eq!(hits[0].licence, "MIT");
        assert!(!hits[0].palette && hits[1].palette);
    }

    #[test]
    fn nothing_found_is_an_empty_list_and_rubbish_is_not_an_answer() {
        let none = r#"{"icons":[],"total":0,"limit":32,"start":0,"collections":{}}"#;
        assert_eq!(parse_search(none), Some(Vec::new()));
        assert_eq!(parse_search("<html>Bad gateway</html>"), None);
    }

    #[test]
    fn the_licences_are_the_four_that_ask_for_no_credit() {
        for ok in ["MIT", "Apache-2.0", "CC0-1.0", "ISC"] {
            assert!(free_licence(ok), "{ok}");
        }
        for no in ["CC-BY-4.0", "OFL-1.1", "GPL-3.0", "CC-BY-SA-4.0", ""] {
            assert!(!free_licence(no), "{no}");
        }
    }

    #[test]
    fn an_id_is_safe_before_it_becomes_an_address_or_a_file() {
        assert_eq!(parts("mdi:home-outline"), Some(("mdi", "home-outline")));
        for bad in [
            "mdi", "mdi:", ":home", "mdi:../x", "mdi:a b", "MDI:home", "a:b/c",
        ] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_apps_name_becomes_words_worth_searching() {
        assert_eq!(query_for("Discord"), "discord");
        assert_eq!(query_for("Call of Duty®"), "call of duty");
        assert_eq!(query_for("Epic Games Launcher"), "epic games");
        assert_eq!(query_for("Google Chrome"), "google chrome");
        assert_eq!(query_for("S H - Chrome"), "s h");
        assert_eq!(query_for("OBS Studio (64bit)"), "obs studio");
        assert_eq!(query_for("7-Zip 24"), "7zip");
        assert_eq!(query_for("شفاف"), "شفاف");
    }

    #[test]
    fn the_search_address_carries_only_the_words() {
        assert_eq!(
            search_url("  Call  of Duty "),
            "https://api.iconify.design/search?query=call%20of%20duty&limit=120"
        );
        assert_eq!(
            search_url("a&b=c"),
            "https://api.iconify.design/search?query=a%26b%3Dc&limit=120"
        );
        assert_eq!(
            svg_url("mdi", "home"),
            "https://api.iconify.design/mdi/home.svg"
        );
    }

    fn hit(id: &str, palette: bool) -> Hit {
        Hit {
            id: id.to_owned(),
            set: String::new(),
            licence: "MIT".into(),
            palette,
        }
    }

    #[test]
    fn the_suggestion_is_the_apps_own_mark_when_there_is_one() {
        let hits = [
            hit("mdi:blender", false),
            hit("mdi:blender-outline", false),
            hit("logos:blender", true),
            hit("simple-icons:blender", false),
            hit("mdi:blender-software", false),
        ];
        assert_eq!(
            best(&hits, "blender", false).unwrap().id,
            "simple-icons:blender"
        );
        let hits = [
            hit("ic:baseline-discord", false),
            hit("tabler:brand-discord", false),
            hit("mdi:discord", false),
        ];
        assert_eq!(
            best(&hits, "discord", false).unwrap().id,
            "tabler:brand-discord"
        );
        // No mark: the plain drawing named so.
        let hits = [hit("mdi:note-plus", false), hit("mdi:note", false)];
        assert_eq!(best(&hits, "note", false).unwrap().id, "mdi:note");
        let hits = [hit("simple-icons:obsstudio", false)];
        assert_eq!(
            best(&hits, "obs studio", false).unwrap().id,
            "simple-icons:obsstudio"
        );
    }

    #[test]
    fn nothing_is_suggested_rather_than_something_unrelated() {
        let phones = [hit("mdi:call", false), hit("ic:baseline-call", false)];
        assert!(
            best(&phones, "call", true).is_none(),
            "a name cut short needs a mark"
        );
        assert!(best(&phones, "duty", false).is_none());
        assert!(
            best(&phones, "s h", false).is_none(),
            "too short to mean anything"
        );
        assert!(best(&[], "discord", false).is_none());
    }

    #[test]
    fn only_a_picture_counts_as_a_shape() {
        assert!(is_svg("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"));
        assert!(!is_svg("404"));
        assert!(!is_svg("<html></html>"));
    }
}
