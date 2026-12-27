//! The icon library: shapes found by name in Iconify's public collections
//! (`api.iconify.design`), only from collections whose licence asks for no
//! credit inside the icon: MIT, Apache 2.0, CC0 and ISC, and Creative
//! Commons Attribution, whose credit (the collection, its author, the
//! licence) goes with the shape chosen and is listed in About (`07` P1.5).
//! Everything fetched is kept on disk, so a shape chosen once works without
//! the internet. Only the words searched for are sent.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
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
    /// The credit its licence asks for (Creative Commons Attribution);
    /// none when it asks for none.
    pub credit: Option<Credit>,
}

/// What a shape's licence asks to be said wherever it is used: whose
/// collection it is and under what licence (Creative Commons Attribution
/// 3.0 and 4.0, `3(a)(1)`: the creator, the licence and a link to it).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, Deserialize)]
#[serde(default)]
pub struct Credit {
    /// The collection's name ("Font Awesome Brands").
    pub set: String,
    /// Who made it, as the library names them.
    pub author: String,
    /// Their page; empty when the library gives none.
    pub author_url: String,
    /// The licence's name ("CC BY 4.0").
    pub licence: String,
    /// The licence's text.
    pub licence_url: String,
}

impl Credit {
    /// This credit as the library gives one: its pages web addresses
    /// only, its words short, for one that came from a file (an icon
    /// pack).
    #[must_use]
    pub fn cleaned(self) -> Self {
        let short =
            |s: String| -> String { s.chars().filter(|c| !c.is_control()).take(200).collect() };
        Self {
            set: short(self.set),
            author: short(self.author),
            author_url: web_address(&self.author_url),
            licence: short(self.licence),
            licence_url: web_address(&self.licence_url),
        }
    }
}

/// Why nothing came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// No answer from the library (no internet, or it is down).
    Offline,
    /// It answered with something that isn't what was asked for.
    Unreadable,
}

/// Licences that let the shape be used with no credit at all.
pub fn free_licence(spdx: &str) -> bool {
    matches!(spdx, "MIT" | "Apache-2.0" | "CC0-1.0" | "ISC")
}

/// Licences that let the shape be used, changed, with a credit beside the
/// app (in About), none in the icon: Creative Commons Attribution. Its
/// share-alike and non-commercial kinds are not these.
pub fn credit_licence(spdx: &str) -> bool {
    matches!(spdx, "CC-BY-3.0" | "CC-BY-4.0")
}

/// A page's address the library gave, when it is one: `https` or `http`,
/// nothing that runs.
fn web_address(url: &str) -> String {
    let url = url.trim();
    let web = (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 512
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if web {
        url.to_owned()
    } else {
        String::new()
    }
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
    #[serde(default)]
    author: Author,
}

#[derive(Deserialize, Default)]
struct Licence {
    #[serde(default)]
    spdx: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize, Default)]
struct Author {
    #[serde(default)]
    name: String,
    #[serde(default)]
    url: String,
}

/// One line of text the library gave, as shown: no breaks, not too long.
fn line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}

/// The shapes in a search's answer whose collection's licence is one of
/// those above, in the library's order; one that asks for a credit only
/// when the answer says whose it is. `None` when the answer isn't one.
pub fn parse_search(json: &str) -> Option<Vec<Hit>> {
    let answer: Answer = serde_json::from_str(json).ok()?;
    Some(
        answer
            .icons
            .iter()
            .filter_map(|id| {
                let (prefix, _) = parts(id)?;
                let set = answer.collections.get(prefix)?;
                let spdx = set.license.spdx.as_str();
                let credit = if free_licence(spdx) {
                    None
                } else if credit_licence(spdx) {
                    let credit = Credit {
                        set: line(&set.name),
                        author: line(&set.author.name),
                        author_url: web_address(&set.author.url),
                        licence: line(&set.license.title),
                        licence_url: web_address(&set.license.url),
                    };
                    // A credit that cannot be given is no leave to use it.
                    if credit.set.is_empty()
                        || credit.author.is_empty()
                        || credit.licence.is_empty()
                        || credit.licence_url.is_empty()
                    {
                        return None;
                    }
                    Some(credit)
                } else {
                    return None;
                };
                Some(Hit {
                    id: id.clone(),
                    set: set.name.clone(),
                    licence: set.license.spdx.clone(),
                    palette: set.palette,
                    credit,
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

/// Words in an app's name that are not what it is called.
const NOISE: [&str; 9] = [
    "launcher", "app", "exe", "shortcut", "x64", "x86", "64bit", "32bit", "setup",
];

/// Whether a word is a number, written in digits or the Roman way ("2",
/// "iii"): which game of a series, not its name.
fn is_numeral(word: &str) -> bool {
    word.chars().all(|c| c.is_ascii_digit())
        || matches!(
            word,
            "ii" | "iii" | "iv" | "vi" | "vii" | "viii" | "ix" | "xi" | "xii"
        )
}

/// The words to search for an app called `name`, widest first; each is
/// tried until one finds shapes:
/// 1. the full name as it is written;
/// 2. the name without marks, brackets, numerals and words like
///    "Launcher" ("Call of Duty®: Modern Warfare III" → "call of duty
///    modern warfare");
/// 3. its first two words;
/// 4. its first word (when it is long enough to mean something).
///
/// Never empty unless the name has no letters or digits at all.
pub fn steps(name: &str) -> Vec<String> {
    let full = tidy(name);
    let words = name_words(name);
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    if full.chars().any(char::is_alphanumeric) {
        add(full.clone());
    }
    add(words.join(" "));
    add(words.iter().take(2).cloned().collect::<Vec<_>>().join(" "));
    if let Some(first) = words.first().filter(|w| w.chars().count() >= 3) {
        add(first.clone());
    }
    out
}

/// The words an app is called by, in small letters: its name without
/// marks, what is in brackets, numerals and words like "Launcher".
pub fn name_words(name: &str) -> Vec<String> {
    let full = tidy(name);
    let spaced = full
        .replace(" - ", " | ")
        .replace(" – ", " | ")
        .replace(" — ", " | ");
    // What is in brackets is said about the app, not its name.
    let mut depth = 0u32;
    let outside: String = spaced
        .chars()
        .filter(|c| match c {
            '(' | '[' => {
                depth += 1;
                false
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect();
    outside
        .split(|c: char| c.is_whitespace() || matches!(c, '|' | ':' | '-' | '_' | '.' | ','))
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|w| !w.is_empty() && !NOISE.contains(&w.as_str()) && !is_numeral(w))
        .collect()
}

/// The shapes found on this PC and those the library answered with, as one
/// list: this PC's first (they are shown first, and must not jump), then
/// what only the library found.
pub fn merged(local: &[Hit], remote: &[Hit]) -> Vec<Hit> {
    let mut out = local.to_vec();
    for hit in remote {
        if !out.iter().any(|h| h.id == hit.id) {
            out.push(hit.clone());
        }
    }
    out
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

/// Where what is fetched is kept in place of this PC's folder, while set.
static DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// From now on what is fetched is kept in `dir` (none: in VANTA's own
/// folder again). Tests: a folder of their own.
pub fn use_dir(dir: Option<PathBuf>) {
    if let Ok(mut d) = DIR.lock() {
        *d = dir;
    }
}

pub(crate) fn dir() -> Option<PathBuf> {
    if let Some(d) = DIR.lock().ok().and_then(|d| d.clone()) {
        return Some(d);
    }
    vanta_core::paths::local_dir().map(|d| d.join("iconify"))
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
        // An error status is read here, for what it says about waiting.
        .http_status_as_error(false)
        .build()
        .new_agent()
}

/// What an error status from the library means: it is busy or down for
/// now (asked too much, or a fault of its own) — the same to the user as
/// not reaching it — or it has no such thing.
pub(crate) fn refused(status: u16) -> Failed {
    if status == 429 || status == 408 || status >= 500 {
        Failed::Offline
    } else {
        Failed::Unreadable
    }
}

/// Until when (seconds since 1970) the library is left alone: it turned us
/// away for asking too much and said for how long. `0`: it has not.
static RESTING_UNTIL: AtomicU64 = AtomicU64::new(0);

/// How long the library is left alone when it turns us away without saying.
const REST: u64 = 120;
/// The longest it is left alone, whatever it says.
const LONGEST_REST: u64 = 6 * 3600;

/// How many seconds to leave the library alone after this answer: none
/// unless it turned us away for asking too much; then what it said
/// (`Retry-After`, in seconds), within reason.
pub(crate) fn rest_after(status: u16, retry_after: Option<&str>) -> u64 {
    if status != 429 {
        return 0;
    }
    retry_after
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(REST)
        .clamp(10, LONGEST_REST)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The library asked to be left alone and the time is not up: nothing is
/// sent to it (asking again only makes it longer).
pub fn resting() -> bool {
    now() < RESTING_UNTIL.load(Ordering::Relaxed)
}

/// What answers in place of the library: the text at an address.
pub type StandIn = Box<dyn Fn(&str) -> Result<String, Failed> + Send + Sync>;

/// The stand-in, while one is set.
static STAND_IN: std::sync::Mutex<Option<StandIn>> = std::sync::Mutex::new(None);

/// From now on what the library is asked is answered by `stand_in` (none:
/// by the library again). Tests: nothing leaves the PC.
pub fn use_library(stand_in: Option<StandIn>) {
    if let Ok(mut s) = STAND_IN.lock() {
        *s = stand_in;
    }
}

/// Whether the library may be asked (About's switch): off, nothing goes to
/// it, and what is kept on this PC still works.
pub fn on() -> bool {
    vanta_core::paths::data_dir()
        .is_none_or(|dir| vanta_core::settings::load_settings(&dir).icon_library)
}

/// Lets the library be asked, or not.
pub fn turn(on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    if s.icon_library != on {
        s.icon_library = on;
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            crate::log::error("the icon library", &e);
        }
    }
}

/// The text at `url`.
pub(crate) fn fetch(url: &str) -> Result<String, Failed> {
    if !on() {
        return Err(Failed::Offline);
    }
    if let Ok(s) = STAND_IN.lock() {
        if let Some(answer) = s.as_ref() {
            return answer(url);
        }
    }
    if resting() {
        return Err(Failed::Offline);
    }
    let mut answer = agent().get(url).call().map_err(|_| Failed::Offline)?;
    let status = answer.status().as_u16();
    if !(200..300).contains(&status) {
        let said = answer
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok());
        let rest = rest_after(status, said);
        if rest > 0 {
            RESTING_UNTIL.store(now() + rest, Ordering::Relaxed);
        }
        return Err(refused(status));
    }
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
    let _ = vanta_core::settings::write_whole(path, text);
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
pub(crate) const STYLE_WORDS: [&str; 16] = [
    "brand", "logo", "icon", "fill", "filled", "outline", "outlined", "line", "solid", "bold",
    "twotone", "rounded", "round", "sharp", "baseline", "alt",
];

/// Whether the shape comes from a collection of apps' and companies' marks.
pub(crate) fn is_brand(prefix: &str, name: &str) -> bool {
    matches!(
        prefix,
        "simple-icons" | "logos" | "cib" | "devicon" | "devicon-plain" | "skill-icons" | "brandico"
    ) || name.starts_with("brand-")
        || name.ends_with("-brand")
}

/// How many shapes one request asks for at most (the library's addresses
/// have a length limit).
pub const BATCH: usize = 40;

/// The address that answers with several shapes of one collection at once.
pub fn batch_url(prefix: &str, names: &[&str]) -> String {
    format!("{HOST}/{prefix}.json?icons={}", names.join(","))
}

#[derive(Deserialize)]
struct Shapes {
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default)]
    icons: BTreeMap<String, Shape>,
    #[serde(default)]
    aliases: BTreeMap<String, Alias>,
}

#[derive(Deserialize)]
struct Shape {
    body: String,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
    #[serde(default)]
    left: f32,
    #[serde(default)]
    top: f32,
}

#[derive(Deserialize)]
struct Alias {
    parent: String,
    #[serde(default, rename = "hFlip")]
    h_flip: bool,
    #[serde(default, rename = "vFlip")]
    v_flip: bool,
    #[serde(default)]
    rotate: u8,
}

/// The shapes in a batch answer, each as a whole SVG picture, by name. A
/// shape that is another one turned or mirrored is left out (it is fetched
/// by itself instead). `None` when the answer isn't one.
pub fn parse_shapes(json: &str) -> Option<Vec<(String, String)>> {
    let shapes: Shapes = serde_json::from_str(json).ok()?;
    // A size no picture has: an answer made to waste memory is not drawn.
    let sane = |v: f32| v.is_finite() && v > 0.0 && v <= 4096.0;
    let draw = |s: &Shape| {
        let w = s.width.or(shapes.width).unwrap_or(16.0);
        let h = s.height.or(shapes.height).unwrap_or(16.0);
        (sane(w) && sane(h) && s.left.is_finite() && s.top.is_finite()).then(|| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{} {} {w} {h}">{}</svg>"#,
                s.left, s.top, s.body
            )
        })
    };
    let mut out: Vec<(String, String)> = shapes
        .icons
        .iter()
        .filter_map(|(name, s)| Some((name.clone(), draw(s)?)))
        .collect();
    for (name, alias) in &shapes.aliases {
        if alias.h_flip || alias.v_flip || alias.rotate != 0 {
            continue;
        }
        if let Some(svg) = shapes.icons.get(&alias.parent).and_then(draw) {
            out.push((name.clone(), svg));
        }
    }
    Some(out)
}

/// Several shapes of one collection in one request, each kept on disk as
/// it comes. Returns those that came, by id; the others are simply missing
/// (ask for them one by one with [`svg`]). Slow: call it off the UI thread.
pub fn svgs(prefix: &str, names: &[&str]) -> Result<Vec<(String, String)>, Failed> {
    let mut out = Vec::new();
    let plain: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| parts(&format!("{prefix}:{n}")).is_some())
        .collect();
    for chunk in plain.chunks(BATCH) {
        let text = fetch(&batch_url(prefix, chunk))?;
        for (name, svg) in parse_shapes(&text).ok_or(Failed::Unreadable)? {
            if !chunk.contains(&name.as_str()) || !is_svg(&svg) {
                continue;
            }
            if let Some(f) = svg_file(prefix, &name) {
                keep(&f, &svg);
            }
            out.push((format!("{prefix}:{name}"), svg));
        }
    }
    Ok(out)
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
        assert!(hits.iter().all(|h| h.credit.is_none()));
    }

    #[test]
    fn a_shape_whose_licence_asks_for_credit_carries_it() {
        let json = r#"{"icons":["fa6-brands:discord","game-icons:sword","sa:x","nobody:y","fake:z"],
            "collections":{
              "fa6-brands":{"name":"Font Awesome Brands","author":{"name":"Dave Gandy","url":"https://github.com/FortAwesome/Font-Awesome"},
                "license":{"title":"CC BY 4.0","spdx":"CC-BY-4.0","url":"https://creativecommons.org/licenses/by/4.0/"}},
              "game-icons":{"name":"Game Icons","author":{"name":"GameIcons","url":"javascript:alert(1)"},
                "license":{"title":"CC BY 3.0","spdx":"CC-BY-3.0","url":"https://creativecommons.org/licenses/by/3.0/"}},
              "sa":{"name":"Shared","author":{"name":"A"},"license":{"title":"CC BY-SA 4.0","spdx":"CC-BY-SA-4.0","url":"https://creativecommons.org/licenses/by-sa/4.0/"}},
              "nobody":{"name":"No author","license":{"title":"CC BY 4.0","spdx":"CC-BY-4.0","url":"https://creativecommons.org/licenses/by/4.0/"}},
              "fake":{"name":"Bad link","author":{"name":"B"},"license":{"title":"CC BY 4.0","spdx":"CC-BY-4.0","url":"file:///c:/x"}}
            }}"#;
        let hits = parse_search(json).unwrap();
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        // Share-alike is not one of the licences; a credit without its
        // author or its licence's link cannot be given.
        assert_eq!(ids, ["fa6-brands:discord", "game-icons:sword"]);
        assert_eq!(
            hits[0].credit,
            Some(Credit {
                set: "Font Awesome Brands".to_owned(),
                author: "Dave Gandy".to_owned(),
                author_url: "https://github.com/FortAwesome/Font-Awesome".to_owned(),
                licence: "CC BY 4.0".to_owned(),
                licence_url: "https://creativecommons.org/licenses/by/4.0/".to_owned(),
            })
        );
        // An address that is not a web page's is left out, the credit kept.
        let second = hits[1].credit.as_ref().unwrap();
        assert_eq!(second.author, "GameIcons");
        assert_eq!(second.author_url, "");
        assert!(free_licence("MIT") && !credit_licence("MIT"));
        assert!(credit_licence("CC-BY-4.0") && !free_licence("CC-BY-4.0"));
        assert!(!credit_licence("CC-BY-NC-4.0") && !credit_licence("CC-BY-SA-3.0"));
    }

    #[test]
    fn a_stand_in_answers_in_place_of_the_library() {
        use_library(Some(Box::new(|url: &str| {
            if url.contains("query=stand-in-only") {
                Ok(ANSWER.to_owned())
            } else {
                Err(Failed::Offline)
            }
        })));
        let got = fetch(&search_url("stand-in-only"));
        let other = fetch("https://example.invalid/");
        use_library(None);
        assert_eq!(got.as_deref(), Ok(ANSWER));
        assert_eq!(other, Err(Failed::Offline));
    }

    #[test]
    fn a_batch_answer_becomes_whole_pictures() {
        let json = r#"{"prefix":"mdi","lastModified":1,"aliases":{"house":{"parent":"home"},"home-flip":{"parent":"home","hFlip":true},"lost":{"parent":"nope"}},
            "width":24,"height":24,
            "icons":{"home":{"body":"<path d=\"M1 1\"/>"},"wide":{"body":"<g/>","width":48,"left":-4,"top":2}},
            "not_found":["nope-xyz"]}"#;
        let mut got = parse_shapes(json).unwrap();
        got.sort();
        let names: Vec<&str> = got.iter().map(|(n, _)| n.as_str()).collect();
        // The mirrored one and the one whose parent did not come are left out.
        assert_eq!(names, ["home", "house", "wide"]);
        assert_eq!(
            got[0].1,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="M1 1"/></svg>"#
        );
        assert_eq!(got[0].1, got[1].1, "an alias is its parent's picture");
        assert!(got[2]
            .1
            .contains(r#"width="48" height="24" viewBox="-4 2 48 24""#));
        for (_, svg) in &got {
            assert!(is_svg(svg));
            assert!(crate::glyph_icon::draw_svg(svg, Some([255, 255, 255]), 32).is_some());
        }
        // No size given anywhere: the library's 16.
        let bare = parse_shapes(r#"{"icons":{"a":{"body":"<g/>"}}}"#).unwrap();
        assert!(bare[0].1.contains(r#"viewBox="0 0 16 16""#));
        assert_eq!(parse_shapes("<html>Bad gateway</html>"), None);
        assert_eq!(parse_shapes(r#"{"icons":{}}"#), Some(Vec::new()));
        // A size made to waste memory is not drawn.
        let huge = r#"{"width":1e9,"height":24,"icons":{"a":{"body":"<g/>"}}}"#;
        assert_eq!(parse_shapes(huge), Some(Vec::new()));
    }

    #[test]
    fn an_apps_name_is_searched_whole_first_then_in_steps() {
        assert_eq!(steps("Discord"), ["discord"]);
        assert_eq!(
            steps("Call of Duty®: Modern Warfare III"),
            [
                "call of duty®: modern warfare iii",
                "call of duty modern warfare",
                "call of",
                "call",
            ]
        );
        assert_eq!(
            steps("Epic Games Launcher"),
            ["epic games launcher", "epic games", "epic"]
        );
        assert_eq!(steps("Google Chrome"), ["google chrome", "google"]);
        assert_eq!(
            steps("OBS Studio (64bit)"),
            ["obs studio (64bit)", "obs studio", "obs"]
        );
        assert_eq!(steps("Blender 5.1"), ["blender 5.1", "blender"]);
        assert_eq!(
            steps("Sekiro™ Shadows Die Twice"),
            [
                "sekiro™ shadows die twice",
                "sekiro shadows die twice",
                "sekiro shadows",
                "sekiro"
            ]
        );
        // A first word too short to mean anything is not searched alone.
        assert_eq!(steps("S H - Chrome"), ["s h - chrome", "s h chrome", "s h"]);
        assert_eq!(
            steps("Grand Theft Auto V"),
            ["grand theft auto v", "grand theft", "grand"]
        );
        assert_eq!(
            steps("ELDEN RING NIGHTREIGN"),
            ["elden ring nightreign", "elden ring", "elden"]
        );
        // Nothing to search.
        assert!(steps("").is_empty());
        assert!(steps("  ™ ").is_empty());
        // A name that is only a number is still searched as written.
        assert_eq!(steps("2048"), ["2048"]);
        // Arabic and other scripts are kept.
        assert_eq!(steps("شفاف"), ["شفاف"]);
    }

    #[test]
    fn what_this_pc_found_stays_first_when_the_library_answers() {
        let hit = |id: &str| Hit {
            id: id.to_owned(),
            set: String::new(),
            licence: "MIT".to_owned(),
            palette: false,
            credit: None,
        };
        let local = [hit("a:one"), hit("a:two")];
        let remote = [hit("b:three"), hit("a:two"), hit("b:four")];
        let ids: Vec<String> = merged(&local, &remote).into_iter().map(|h| h.id).collect();
        assert_eq!(ids, ["a:one", "a:two", "b:three", "b:four"]);
        assert!(merged(&[], &[]).is_empty());
        assert_eq!(merged(&local, &[]).len(), 2);
        assert_eq!(merged(&[], &remote).len(), 3);
    }

    proptest::proptest! {
        /// Whatever an app is called, its steps are never empty words, never
        /// repeat, and only get shorter after the cleaned name.
        #[test]
        fn any_name_gives_sound_steps(name in "\\PC{0,60}") {
            let s = steps(&name);
            proptest::prop_assert!(s.len() <= 4);
            for (i, step) in s.iter().enumerate() {
                proptest::prop_assert!(!step.trim().is_empty());
                proptest::prop_assert!(!s[..i].contains(step));
            }
            for pair in s.windows(2).skip(1) {
                proptest::prop_assert!(pair[1].len() <= pair[0].len());
            }
        }
    }

    #[test]
    fn a_busy_library_is_told_from_a_wrong_question() {
        for busy in [429, 408, 500, 502, 503, 504] {
            assert_eq!(refused(busy), Failed::Offline, "{busy}");
        }
        for wrong in [400, 403, 404, 410] {
            assert_eq!(refused(wrong), Failed::Unreadable, "{wrong}");
        }
    }

    #[test]
    fn the_library_is_left_alone_for_as_long_as_it_says() {
        // Turned away for asking too much: what it says, in seconds.
        assert_eq!(rest_after(429, Some("3155")), 3155);
        assert_eq!(rest_after(429, Some(" 45 ")), 45);
        // Nothing said, or a date we do not read: a short rest.
        assert_eq!(rest_after(429, None), REST);
        assert_eq!(rest_after(429, Some("Wed, 21 Oct 2026 07:28:00 GMT")), REST);
        // Within reason whatever it says.
        assert_eq!(rest_after(429, Some("0")), 10);
        assert_eq!(rest_after(429, Some("99999999999")), LONGEST_REST);
        // Any other answer: no rest (a missing shape is not a reason to
        // stop asking for others).
        for status in [200, 404, 500, 503] {
            assert_eq!(rest_after(status, Some("3155")), 0, "{status}");
        }
    }

    #[test]
    fn a_batch_is_asked_for_in_one_address() {
        assert_eq!(
            batch_url("mdi", &["home", "account"]),
            "https://api.iconify.design/mdi.json?icons=home,account"
        );
        // The longest batch of the longest names still fits an address.
        let name = "a".repeat(96);
        let names = vec![name.as_str(); BATCH];
        assert!(batch_url("material-symbols-light", &names).len() < 4200);
    }

    proptest::proptest! {
        /// Whatever the library sends back, reading it never panics, and
        /// what comes out is always a picture's text.
        #[test]
        fn reading_a_batch_never_panics(text in "\\PC{0,300}") {
            if let Some(shapes) = parse_shapes(&text) {
                for (_, svg) in shapes {
                    proptest::prop_assert!(svg.starts_with("<svg"));
                }
            }
        }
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

    #[test]
    fn only_a_picture_counts_as_a_shape() {
        assert!(is_svg("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"));
        assert!(!is_svg("404"));
        assert!(!is_svg("<html></html>"));
    }
}
