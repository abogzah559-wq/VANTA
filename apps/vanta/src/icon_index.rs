//! The icon library's names, carried inside the app: the names of every
//! shape in a chosen list of free collections, so that searching the
//! library shows results at once, with no request per key pressed and none
//! at all for the list itself (the library turns away for an hour whoever
//! asks it too much). The library is still asked, once typing rests, for
//! what a name alone does not find, and for the shapes themselves.
//!
//! The list is unpacked when the editor's library is opened and dropped
//! when the editor closes. It is rebuilt from the collections' published
//! packages by the test `the_bundled_list_is_rebuilt`.

use crate::iconify::{self, Hit};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Read;

/// The list, packed (`names.txt` in a zip: the text `Index::to_text` gives).
const PACKED: &[u8] = include_bytes!("../../../assets/icon-names.zip");
const ENTRY: &str = "names.txt";
/// The list unpacked is never larger than this.
const MOST_BYTES: u64 = 8 * 1024 * 1024;

/// The collections listed, apps' and companies' marks first: all under a
/// licence that asks for no credit in the icon (checked again whenever the
/// list is read: a collection whose licence is not one of those is left
/// out).
pub const SETS: [&str; 18] = [
    "simple-icons",
    "logos",
    "cib",
    "devicon",
    "skill-icons",
    "tabler",
    "lucide",
    "ph",
    "mdi",
    "ri",
    "material-symbols",
    "bi",
    "carbon",
    "mingcute",
    "heroicons",
    "ion",
    "iconoir",
    "fluent-emoji-flat",
];

/// A collection with more names than this is not one of ours.
const MOST_NAMES: usize = 60_000;

/// One collection's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Set {
    pub prefix: String,
    /// The collection's name ("Tabler Icons").
    pub name: String,
    pub licence: String,
    /// Its shapes carry their own colours.
    pub palette: bool,
    /// In name order, each once.
    pub names: Vec<String>,
}

/// The list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Index {
    pub sets: Vec<Set>,
}

/// A collection's package: its shapes by name (`icons.json`).
#[derive(Deserialize)]
struct Package {
    prefix: String,
    icons: BTreeMap<String, Shape>,
}

#[derive(Deserialize)]
struct Shape {
    #[serde(default)]
    hidden: bool,
}

/// What a package says of itself (`info.json`).
#[derive(Deserialize)]
struct Info {
    name: String,
    license: Licence,
    #[serde(default)]
    palette: bool,
}

#[derive(Deserialize)]
struct Licence {
    spdx: String,
}

/// A name the library could have given: safe in an address and a file.
fn plain(s: &str) -> bool {
    iconify::parts(&format!("a:{s}")).is_some()
}

/// One collection from its package: `None` when either file isn't what it
/// should be, or its licence is not a free one. Shapes the collection has
/// withdrawn (hidden) are left out.
pub fn parse_package(info: &str, icons: &str) -> Option<Set> {
    let info: Info = serde_json::from_str(info).ok()?;
    let pack: Package = serde_json::from_str(icons).ok()?;
    if !plain(&pack.prefix) || !iconify::free_licence(&info.license.spdx) {
        return None;
    }
    // In name order already (a sorted map), each once.
    let names: Vec<String> = pack
        .icons
        .into_iter()
        .filter(|(n, shape)| !shape.hidden && plain(n))
        .map(|(n, _)| n)
        .collect();
    if names.is_empty() || names.len() > MOST_NAMES {
        return None;
    }
    Some(Set {
        name: info.name.replace(['\t', '\n', '\r'], " "),
        licence: info.license.spdx,
        palette: info.palette,
        prefix: pack.prefix,
        names,
    })
}

/// The list carried in the app. Some milliseconds and a few megabytes:
/// call it off the UI thread and drop it when done.
pub fn bundled() -> Index {
    unpack(PACKED).map(|t| Index::parse(&t)).unwrap_or_default()
}

fn unpack(packed: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(packed)).ok()?;
    let entry = zip.by_name(ENTRY).ok()?;
    let mut text = String::new();
    entry.take(MOST_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
}

impl Index {
    /// How many shapes are listed.
    pub fn len(&self) -> usize {
        self.sets.iter().map(|s| s.names.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The list as it is kept on disk: a line per collection (`#prefix`,
    /// name, licence, `1` when coloured, tabs between), then its names, a
    /// line each.
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(self.len() * 16);
        for s in &self.sets {
            out.push_str(&format!(
                "#{}\t{}\t{}\t{}\n",
                s.prefix,
                s.name,
                s.licence,
                u8::from(s.palette)
            ));
            for n in &s.names {
                out.push_str(n);
                out.push('\n');
            }
        }
        out
    }

    /// Reads the list back. Lines that are not what `to_text` writes are
    /// passed over (a file cut short still gives what it holds).
    pub fn parse(text: &str) -> Index {
        let mut sets: Vec<Set> = Vec::new();
        for line in text.lines() {
            if let Some(head) = line.strip_prefix('#') {
                let mut f = head.split('\t');
                let (Some(prefix), Some(name), Some(licence), Some(palette)) =
                    (f.next(), f.next(), f.next(), f.next())
                else {
                    continue;
                };
                if !plain(prefix) || !iconify::free_licence(licence) {
                    // Its names are passed over too.
                    sets.push(Set {
                        prefix: String::new(),
                        name: String::new(),
                        licence: String::new(),
                        palette: false,
                        names: Vec::new(),
                    });
                    continue;
                }
                sets.push(Set {
                    prefix: prefix.to_owned(),
                    name: name.to_owned(),
                    licence: licence.to_owned(),
                    palette: palette == "1",
                    names: Vec::new(),
                });
            } else if let Some(set) = sets.last_mut() {
                if !set.prefix.is_empty() && plain(line) {
                    set.names.push(line.to_owned());
                }
            }
        }
        sets.retain(|s| !s.prefix.is_empty() && !s.names.is_empty());
        Index { sets }
    }

    /// The shape with this id, when the list holds it.
    pub fn hit(&self, id: &str) -> Option<Hit> {
        let (prefix, name) = iconify::parts(id)?;
        let set = self.sets.iter().find(|s| s.prefix == prefix)?;
        set.names.binary_search_by(|n| n.as_str().cmp(name)).ok()?;
        Some(Hit {
            id: id.to_owned(),
            set: set.name.clone(),
            licence: set.licence.clone(),
            palette: set.palette,
            credit: None,
        })
    }

    /// The shapes whose names hold every word of `query`, best first, at
    /// most `limit`. A word matches a part of the name it equals or begins
    /// ("disc" finds "discord"); a name that is the query itself comes
    /// first, apps' marks before drawings of the word, short names before
    /// long.
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let query = iconify::tidy(query);
        let all: Vec<&str> = query
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        // Words that say how a shape is drawn ("outline", "logo") are not
        // what it is; they are searched only when nothing else was typed.
        let what: Vec<&str> = all
            .iter()
            .copied()
            .filter(|w| !iconify::STYLE_WORDS.contains(w))
            .collect();
        let words = if what.is_empty() { all } else { what };
        if words.is_empty() || limit == 0 {
            return Vec::new();
        }
        let glued = words.concat();
        let mut found: Vec<(i32, usize, usize)> = Vec::new();
        for (si, set) in self.sets.iter().enumerate() {
            for (ni, name) in set.names.iter().enumerate() {
                if let Some(score) = score(&set.prefix, name, &words, &glued) {
                    found.push((score, si, ni));
                }
            }
        }
        // Best first; equal scores in the collections' order, then by name.
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        found
            .into_iter()
            .take(limit)
            .map(|(_, si, ni)| {
                let set = &self.sets[si];
                Hit {
                    id: format!("{}:{}", set.prefix, set.names[ni]),
                    set: set.name.clone(),
                    licence: set.licence.clone(),
                    palette: set.palette,
                    credit: None,
                }
            })
            .collect()
    }
}

/// How well `name` answers the words; `None` when it does not hold them
/// all.
fn score(prefix: &str, name: &str, words: &[&str], glued: &str) -> Option<i32> {
    // A cheap look first: most names hold none of the first word.
    if !name.contains(words[0]) && !name.replace('-', "").contains(glued) {
        return None;
    }
    let is_style = |t: &&str| iconify::STYLE_WORDS.contains(t);
    let core = || name.split('-').filter(|t| !is_style(t));
    let whole: String = core().collect();
    let (mut exact, mut begins) = (0, 0);
    let all = words.iter().all(|w| {
        if core().any(|t| t == *w) {
            exact += 1;
            true
        } else if core().any(|t| t.starts_with(w)) {
            begins += 1;
            true
        } else {
            false
        }
    });
    let mut s = if whole == glued {
        1000
    } else if all {
        200 * exact + 120 * begins
    } else if whole.starts_with(glued) {
        // Written as one word in the library ("visualstudiocode").
        150
    } else {
        return None;
    };
    // Fewer other words in the name is closer to what was asked.
    s -= 12 * (core().count() as i32 - words.len() as i32).max(0);
    if iconify::is_brand(prefix, name) {
        s += 60;
    }
    if name
        .split('-')
        .any(|t| matches!(t, "outline" | "outlined" | "line"))
    {
        s -= 2;
    }
    Some(s - name.len() as i32 / 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn set(prefix: &str, palette: bool, names: &[&str]) -> Set {
        Set {
            prefix: prefix.to_owned(),
            name: format!("{prefix} icons"),
            licence: "MIT".to_owned(),
            palette,
            names: names.iter().map(|n| (*n).to_owned()).collect(),
        }
    }

    fn sample() -> Index {
        Index {
            sets: vec![
                set(
                    "simple-icons",
                    false,
                    &[
                        "discord",
                        "blender",
                        "visualstudiocode",
                        "steam",
                        "epicgames",
                    ],
                ),
                set("logos", true, &["discord-icon", "steam", "chrome"]),
                set(
                    "tabler",
                    false,
                    &[
                        "brand-discord",
                        "brand-discord-filled",
                        "blender",
                        "home",
                        "home-2",
                        "smart-home",
                        "disc",
                        "disc-golf",
                        "phone-call",
                    ],
                ),
                set(
                    "mdi",
                    false,
                    &["home", "home-outline", "home-account", "discord"],
                ),
            ],
        }
    }

    fn ids(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|h| h.id.as_str()).collect()
    }

    #[test]
    fn a_collection_is_read_with_its_licence() {
        let info = r#"{"prefix":"heroicons","name":"HeroIcons","total":3,
            "license":{"title":"MIT","spdx":"MIT"},"palette":false}"#;
        let icons = r#"{"prefix":"heroicons","icons":{
            "home":{"body":"<path d=\"M0 0\"/>"},"bolt":{"body":"<g/>","width":20},
            "Bad Name":{"body":""},"secret":{"body":"","hidden":true},
            "arrow-up":{"body":""}},"aliases":{"house":{"parent":"home"}},"width":24}"#;
        let s = parse_package(info, icons).unwrap();
        assert_eq!(
            (s.prefix.as_str(), s.name.as_str()),
            ("heroicons", "HeroIcons")
        );
        assert_eq!(s.licence, "MIT");
        assert_eq!(s.names, ["arrow-up", "bolt", "home"]);
        // A licence that asks for credit, or none given: not listed.
        assert_eq!(
            parse_package(
                &info.replace("\"spdx\":\"MIT\"", "\"spdx\":\"CC-BY-4.0\""),
                icons
            ),
            None
        );
        assert_eq!(parse_package(r#"{"name":"x"}"#, icons), None);
        assert_eq!(parse_package(info, "<html>Bad gateway</html>"), None);
        assert_eq!(
            parse_package(info, r#"{"prefix":"heroicons","icons":{}}"#),
            None
        );
    }

    #[test]
    fn the_list_is_written_and_read_back_the_same() {
        let index = sample();
        assert_eq!(index.len(), 21);
        assert_eq!(Index::parse(&index.to_text()), index);
        // A file cut short gives what it holds.
        let text = index.to_text();
        let cut = Index::parse(&text[..text.len() / 2]);
        assert!(!cut.is_empty() && cut.len() < index.len());
        // A collection whose licence line was changed is passed over whole.
        let odd = text.replacen("\tMIT\t", "\tGPL-3.0\t", 1);
        let read = Index::parse(&odd);
        assert_eq!(read.sets.len(), index.sets.len() - 1);
        assert!(read.sets.iter().all(|s| s.prefix != "simple-icons"));
        assert_eq!(Index::parse(""), Index::default());
    }

    #[test]
    fn an_apps_own_mark_comes_first() {
        let index = sample();
        let hits = index.search("discord", 10);
        // Marks first, in the collections' order ("brand", "icon" and
        // "filled" say how it is drawn, not what it is); then the drawing
        // of the word from a general collection.
        assert_eq!(
            ids(&hits),
            [
                "simple-icons:discord",
                "logos:discord-icon",
                "tabler:brand-discord",
                "tabler:brand-discord-filled",
                "mdi:discord",
            ]
        );
        assert!(hits[1].palette && !hits[0].palette);
        // Asked with a word of style: the same shapes.
        assert_eq!(ids(&index.search("discord logo", 10)), ids(&hits));
        assert_eq!(hits[0].set, "simple-icons icons");
        assert_eq!(hits[0].licence, "MIT");
    }

    #[test]
    fn words_match_whole_or_from_their_start() {
        let index = sample();
        // The exact word before names that only begin with it.
        let hits = index.search("disc", 10);
        assert_eq!(&ids(&hits)[..2], ["tabler:disc", "tabler:disc-golf"]);
        assert!(ids(&hits).contains(&"simple-icons:discord"));
        // Every word must be there, in any order.
        assert_eq!(ids(&index.search("account home", 10)), ["mdi:home-account"]);
        assert!(index.search("home zebra", 10).is_empty());
        // Several words the library writes as one.
        assert_eq!(
            ids(&index.search("Visual Studio Code", 10)),
            ["simple-icons:visualstudiocode"]
        );
        assert_eq!(
            ids(&index.search("epic games", 10)),
            ["simple-icons:epicgames"]
        );
        // "home" exactly before "home-2", "smart-home" and the rest.
        let home = index.search("home", 10);
        assert_eq!(&ids(&home)[..2], ["tabler:home", "mdi:home"]);
        assert_eq!(home.len(), 6);
        // The limit holds, and nothing asked finds nothing.
        assert_eq!(index.search("home", 2).len(), 2);
        assert!(index.search("  ", 10).is_empty());
        assert!(index.search("home", 0).is_empty());
        // A word inside another is not a match ("all" in "call").
        assert!(index.search("all", 10).is_empty());
    }

    #[test]
    fn the_list_in_the_app_is_whole_and_quick() {
        let t = std::time::Instant::now();
        let index = bundled();
        let read = t.elapsed();
        // Every collection, in the fixed order, with its names in order.
        let order: Vec<&str> = index.sets.iter().map(|s| s.prefix.as_str()).collect();
        assert_eq!(order, SETS);
        assert!(index.len() > 50_000, "{} names", index.len());
        for s in &index.sets {
            assert!(
                s.names.windows(2).all(|w| w[0] < w[1]),
                "{} is in order",
                s.prefix
            );
            assert!(
                iconify::free_licence(&s.licence),
                "{}: {}",
                s.prefix,
                s.licence
            );
        }
        // Apps people have are found by their names, their own mark first.
        for (asked, first) in [
            ("discord", "simple-icons:discord"),
            ("steam", "simple-icons:steam"),
            ("google chrome", "simple-icons:googlechrome"),
            ("spotify", "simple-icons:spotify"),
            ("epic games", "simple-icons:epicgames"),
        ] {
            assert_eq!(ids(&index.search(asked, 5))[0], first, "{asked}");
        }
        assert!(index.search("home", 120).len() == 120);
        // Quick enough to answer every key pressed (generous: test builds
        // are not optimised and the machine may be busy).
        let t = std::time::Instant::now();
        for q in [
            "discord",
            "home",
            "call of duty",
            "a",
            "epic games launcher",
        ] {
            let _ = index.search(q, 120);
        }
        let five = t.elapsed();
        println!(
            "{} names read in {read:?}; five searches in {five:?}",
            index.len()
        );
        assert!(read.as_secs() < 5 && five.as_secs() < 5);
        // Not a list at all: nothing, and no panic.
        assert_eq!(unpack(b"not a zip"), None);
    }

    proptest! {
        /// Whatever is typed, searching never panics, never gives more than
        /// asked, and gives only shapes the list holds, each once.
        #[test]
        fn any_words_can_be_searched(query in "\\PC{0,40}", limit in 0usize..30) {
            let index = sample();
            let hits = index.search(&query, limit);
            prop_assert!(hits.len() <= limit);
            let mut seen = std::collections::HashSet::new();
            for h in &hits {
                let (prefix, name) = iconify::parts(&h.id).expect("a plain id");
                let set = index.sets.iter().find(|s| s.prefix == prefix).expect("its set");
                prop_assert!(set.names.iter().any(|n| n == name));
                prop_assert!(seen.insert(h.id.clone()));
            }
        }

        /// Whatever a file holds, reading it never panics and never gives a
        /// name that is unsafe in an address or a file.
        #[test]
        fn any_file_can_be_read(text in "[#a-z0-9\\t\\n\\-MIT./ ]{0,300}") {
            let index = Index::parse(&text);
            for s in &index.sets {
                prop_assert!(plain(&s.prefix));
                prop_assert!(iconify::free_licence(&s.licence));
                for n in &s.names {
                    prop_assert!(plain(n));
                }
            }
        }

        /// A name always finds itself, first of its collection.
        #[test]
        fn a_name_finds_itself(pick in 0usize..21) {
            let index = sample();
            let (set, name) = index
                .sets
                .iter()
                .flat_map(|s| s.names.iter().map(move |n| (s, n)))
                .nth(pick)
                .expect("21 names");
            let hits = index.search(&name.replace('-', " "), 50);
            let id = format!("{}:{}", set.prefix, name);
            prop_assert!(hits.iter().any(|h| h.id == id), "{} not in {:?}", id, ids(&hits));
        }
    }

    /// Run by hand to renew the list in the app: `VANTA_ICON_SETS` names a
    /// folder holding each collection's `<prefix>.info.json` and
    /// `<prefix>.icons.json` (its published package's files).
    #[test]
    #[ignore = "rewrites assets/icon-names.zip"]
    fn the_bundled_list_is_rebuilt() {
        use std::io::Write;
        let dir =
            std::path::PathBuf::from(std::env::var_os("VANTA_ICON_SETS").expect("the folder"));
        let read = |name: String| std::fs::read_to_string(dir.join(name)).expect("a package file");
        let sets: Vec<Set> = SETS
            .iter()
            .map(|p| {
                let set = parse_package(
                    &read(format!("{p}.info.json")),
                    &read(format!("{p}.icons.json")),
                )
                .unwrap_or_else(|| panic!("{p} is a free collection"));
                assert_eq!(set.prefix, *p);
                println!("{p}: {} names, {}", set.names.len(), set.licence);
                set
            })
            .collect();
        let index = Index { sets };
        let text = index.to_text();
        assert_eq!(Index::parse(&text), index);
        let out =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon-names.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&out).expect("the file"));
        let small = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(9));
        zip.start_file(ENTRY, small).expect("an entry");
        zip.write_all(text.as_bytes()).expect("written");
        zip.finish().expect("closed");
        println!(
            "{} names, {} KB of text, {} KB packed",
            index.len(),
            text.len() / 1024,
            out.metadata().unwrap().len() / 1024
        );
    }
}
