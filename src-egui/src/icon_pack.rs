//! An icon pack: every choice made on the Apps page in one file, to keep or
//! to hand to someone else. Apps are named, not pointed at (no paths, so
//! nothing of the PC it was made on travels with it); the shapes and the
//! pictures it uses are inside it, so it works without the internet.

use crate::desktop_icons::{App, Choice, Saved};
use crate::glyph_icon::Glyph;
use crate::icon_looks::{self, Look};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The file's ending.
pub const EXT: &str = "vantaicons";
/// The newest pack this build reads.
const FORMAT: u32 = 1;
/// A pack bigger than this isn't read.
const MAX_BYTES: usize = 32 * 1024 * 1024;
/// A picture inside a pack is at most this many pixels square.
const PICTURE: u32 = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    /// The format's number; also what tells the file is a pack.
    pub vanta_icon_pack: u32,
    #[serde(default)]
    pub look: Look,
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub apps: Vec<Item>,
    /// The shapes the pack uses: `prefix:name` → its SVG.
    #[serde(default)]
    pub shapes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The app's name, as its shortcut is called.
    pub name: String,
    pub wear: Wear,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Wear {
    Look(Look),
    Glyph(Glyph),
    /// A PNG picture, base64.
    Picture(String),
}

/// What taking a pack did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Taken {
    /// Apps on this PC that got their look from the pack.
    pub dressed: usize,
    /// Apps of the pack that aren't on this PC.
    pub missing: usize,
}

fn png(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The pack of `saved`, for the apps in `apps`. `svg_of` gives a shape's
/// SVG (from what is kept on this PC).
pub fn build(saved: &Saved, apps: &[App], svg_of: impl Fn(&str) -> Option<String>) -> Pack {
    let mut pack = Pack {
        vanta_icon_pack: FORMAT,
        look: saved.look,
        auto: saved.auto,
        apps: Vec::new(),
        shapes: BTreeMap::new(),
    };
    for app in apps {
        // The same app on the desktop and the taskbar goes in once.
        if pack.apps.iter().any(|i| same_name(&i.name, &app.name)) {
            continue;
        }
        let wear = match saved.apps.get(&app.key) {
            None | Some(Choice::Follow) => continue,
            Some(Choice::Look(l)) => Wear::Look(*l),
            Some(Choice::Glyph(g)) => {
                // A shape that isn't on this PC can't be handed on.
                let Some(svg) = svg_of(&g.icon) else {
                    continue;
                };
                pack.shapes.insert(g.icon.clone(), svg);
                Wear::Glyph(g.clone())
            }
            Some(Choice::Picture(path)) => {
                let Some(bytes) = icon_looks::load_picture(Path::new(path))
                    .map(|i| icon_looks::square(&i, PICTURE))
                    .and_then(|i| png(&i))
                else {
                    continue;
                };
                Wear::Picture(base64::engine::general_purpose::STANDARD.encode(bytes))
            }
        };
        pack.apps.push(Item {
            name: app.name.clone(),
            wear,
        });
    }
    pack
}

pub fn to_bytes(pack: &Pack) -> Vec<u8> {
    serde_json::to_vec_pretty(pack).unwrap_or_default()
}

/// The pack in a file's bytes; `None` when it isn't one this build reads.
pub fn from_bytes(bytes: &[u8]) -> Option<Pack> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let pack: Pack = serde_json::from_slice(bytes).ok()?;
    (1..=FORMAT).contains(&pack.vanta_icon_pack).then_some(pack)
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn name_of(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    format!("{:016x}.png", h.finish())
}

/// A pack's picture, checked (it must be a picture, and is made again from
/// its pixels) and written into `dir`. The path it has there.
fn keep_picture(b64: &str, dir: &Path) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let clean = png(&icon_looks::square(&img, PICTURE))?;
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(name_of(&clean));
    std::fs::write(&path, clean).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// Puts the pack's choices into `saved` for the apps of this PC (by name;
/// an app the pack doesn't name keeps what it had). `keep_svg` keeps a shape
/// on this PC and says whether it is a real one; pictures go into
/// `pictures`.
pub fn take(
    pack: &Pack,
    apps: &[App],
    saved: &mut Saved,
    mut keep_svg: impl FnMut(&str, &str) -> bool,
    pictures: &Path,
) -> Taken {
    saved.look = pack.look;
    saved.look.hue = saved.look.hue.clamp(0.0, 0.999);
    saved.look.strength = saved.look.strength.clamp(0.0, 1.0);
    saved.auto = pack.auto;
    let mut taken = Taken::default();
    for item in &pack.apps {
        let here: Vec<&App> = apps
            .iter()
            .filter(|a| !a.locked && same_name(&a.name, &item.name))
            .collect();
        if here.is_empty() {
            taken.missing += 1;
            continue;
        }
        let choice = match &item.wear {
            Wear::Look(l) => Some(Choice::Look(Look {
                hue: l.hue.clamp(0.0, 0.999),
                strength: l.strength.clamp(0.0, 1.0),
                ..*l
            })),
            Wear::Glyph(g) => pack
                .shapes
                .get(&g.icon)
                .is_some_and(|svg| keep_svg(&g.icon, svg))
                .then(|| {
                    Choice::Glyph(Glyph {
                        size: if g.size.is_finite() {
                            g.size.clamp(0.3, 1.0)
                        } else {
                            0.6
                        },
                        ..g.clone()
                    })
                }),
            Wear::Picture(b64) => keep_picture(b64, pictures).map(Choice::Picture),
        };
        let Some(choice) = choice else {
            continue;
        };
        for app in here {
            saved.apps.insert(app.key.clone(), choice.clone());
        }
        taken.dressed += 1;
    }
    taken
}

/// Where the pictures of packs taken on this PC are kept.
pub fn pictures_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("VANTA")
            .join("icons")
            .join("pack-pictures")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icon_looks::Mode;
    use image::RgbaImage;

    fn app(key: &str, name: &str) -> App {
        App {
            key: key.to_owned(),
            name: name.to_owned(),
            locked: false,
            fixed: None,
            on_taskbar: false,
            on_start: false,
            icon: RgbaImage::new(4, 4),
        }
    }

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path fill=\"currentColor\" d=\"M2 2h20v20H2z\"/></svg>";

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("vanta-pack-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_pack_carries_the_choices_by_name_and_no_paths() {
        let dir = tmp("build");
        let pic = dir.join("mine.png");
        RgbaImage::from_pixel(8, 8, image::Rgba([200, 10, 10, 255]))
            .save(&pic)
            .unwrap();
        let apps = [
            app(r"C:\Users\Someone\Desktop\Discord.lnk", "Discord"),
            app(r"C:\Users\Someone\Desktop\Steam.lnk", "Steam"),
            app(r"C:\Users\Someone\Desktop\Notes.lnk", "Notes"),
            app(r"C:\Users\Someone\Desktop\Plain.lnk", "Plain"),
        ];
        let mut saved = Saved {
            auto: true,
            ..Saved::default()
        };
        let glyph = Glyph {
            icon: "tabler:brand-discord".into(),
            ..Glyph::default()
        };
        saved
            .apps
            .insert(apps[0].key.clone(), Choice::Glyph(glyph.clone()));
        saved.apps.insert(
            apps[1].key.clone(),
            Choice::Look(Look {
                mode: Mode::Dark,
                ..Look::default()
            }),
        );
        saved.apps.insert(
            apps[2].key.clone(),
            Choice::Picture(pic.to_string_lossy().into_owned()),
        );
        let pack = build(&saved, &apps, |_| Some(SVG.to_owned()));
        assert_eq!(
            pack.apps.len(),
            3,
            "an app with no choice of its own stays out"
        );
        assert_eq!(pack.shapes.len(), 1);
        let text = String::from_utf8(to_bytes(&pack)).unwrap();
        assert!(!text.contains("Someone") && !text.contains("Desktop"));

        // On another PC: other paths, one app missing.
        let there = [
            app(r"D:\Desk\discord.lnk", "discord"),
            app(r"D:\Desk\Notes.lnk", "Notes"),
        ];
        let mut theirs = Saved::default();
        let mut kept = Vec::new();
        let taken = take(
            &from_bytes(text.as_bytes()).unwrap(),
            &there,
            &mut theirs,
            |id, svg| {
                kept.push((id.to_owned(), svg.to_owned()));
                true
            },
            &dir.join("pictures"),
        );
        assert_eq!(
            taken,
            Taken {
                dressed: 2,
                missing: 1
            }
        );
        assert!(theirs.auto);
        assert_eq!(theirs.apps[r"D:\Desk\discord.lnk"], Choice::Glyph(glyph));
        assert_eq!(kept, [("tabler:brand-discord".to_owned(), SVG.to_owned())]);
        let Choice::Picture(path) = &theirs.apps[r"D:\Desk\Notes.lnk"] else {
            panic!("the picture came along");
        };
        assert_eq!(
            image::open(path).unwrap().to_rgba8().get_pixel(3, 3).0[0],
            200
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_shape_that_is_not_one_and_a_picture_that_is_not_one_are_left_out() {
        let dir = tmp("bad");
        let pack = Pack {
            vanta_icon_pack: 1,
            look: Look::default(),
            auto: false,
            apps: vec![
                Item {
                    name: "A".into(),
                    wear: Wear::Glyph(Glyph {
                        icon: "x:y".into(),
                        size: f32::NAN,
                        ..Glyph::default()
                    }),
                },
                Item {
                    name: "B".into(),
                    wear: Wear::Picture("bm90IGEgcGljdHVyZQ==".into()),
                },
                Item {
                    name: "C".into(),
                    wear: Wear::Glyph(Glyph {
                        icon: "no:svg".into(),
                        ..Glyph::default()
                    }),
                },
            ],
            shapes: BTreeMap::from([("x:y".to_owned(), "<html>".to_owned())]),
        };
        let apps = [app("a", "A"), app("b", "B"), app("c", "C")];
        let mut saved = Saved::default();
        let taken = take(
            &pack,
            &apps,
            &mut saved,
            |_, svg| svg.starts_with("<svg"),
            &dir,
        );
        assert_eq!(taken.dressed, 0);
        assert!(saved.apps.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_pack_is_read_as_one() {
        assert!(from_bytes(b"{}").is_none());
        assert!(from_bytes(b"not json").is_none());
        assert!(from_bytes(br#"{"vanta_icon_pack":99}"#).is_none());
        let empty = from_bytes(br#"{"vanta_icon_pack":1}"#).unwrap();
        assert!(empty.apps.is_empty() && !empty.auto);
    }
}
