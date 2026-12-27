//! An icon pack (`07` P1.9, 0.1.0's `icon_pack`): the look for every app
//! and each app's own choice in one `.vantaicons` file, to keep or to
//! hand on. Apps are named, not pointed at: no path, nothing of the PC it
//! was made on goes with it. The library's shapes and the pictures it
//! uses are inside it, so it is taken without the internet.
//!
//! What is in a pack is checked as it is taken: a shape must be an SVG, a
//! picture is read again as any picture given ([`crate::app_picture`]),
//! every value is put back in its range.

use std::collections::BTreeMap;

use base64::Engine;
use serde::{Deserialize, Serialize};
use vanta_core::app_look::AppLook;

use crate::app_choice::{Choice, Choices, Source, Styled};

/// The file's ending.
pub const EXT: &str = "vantaicons";
/// This build's packs. 0.1.0's are 1: its looks and shapes are not this
/// VANTA's.
const FORMAT: u32 = 2;
/// A file bigger than this is not read (0.1.0's).
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;

/// A pack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    /// The format's number; also what tells the file is a pack.
    pub vanta_icon_pack: u32,
    /// The look for every app.
    #[serde(default)]
    pub look: AppLook,
    #[serde(default)]
    pub apps: Vec<Item>,
    /// The library's shapes it uses: `prefix:name` → its SVG.
    #[serde(default)]
    pub shapes: BTreeMap<String, String>,
    /// The pictures it uses: their names in the choices → the picture's
    /// file, base64.
    #[serde(default)]
    pub pictures: BTreeMap<String, String>,
}

/// One app's choice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The app's name, as its shortcut is called.
    pub name: String,
    pub choice: Choice,
}

/// Why a file is not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It is not a pack.
    NotOne,
    /// 0.1.0's.
    Older,
    /// A newer VANTA's.
    Newer,
}

/// What taking a pack did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Taken {
    /// The pack's apps on this PC that took their choice.
    pub dressed: usize,
    /// The pack's apps that are not on this PC.
    pub missing: usize,
}

/// An app of this PC: its id and its name.
pub type Named = (String, String);

/// The pack of `choices` and `look`, for the apps of `apps`. `svg_of`
/// gives a shape's SVG (kept on this PC), `picture_of` a picture's file.
/// A choice whose shape or picture is not on this PC is left out.
pub fn build(
    choices: &Choices,
    look: AppLook,
    apps: &[Named],
    svg_of: impl Fn(&str) -> Option<String>,
    picture_of: impl Fn(&str) -> Option<Vec<u8>>,
) -> Pack {
    let mut pack = Pack {
        vanta_icon_pack: FORMAT,
        look,
        apps: Vec::new(),
        shapes: BTreeMap::new(),
        pictures: BTreeMap::new(),
    };
    for (id, name) in apps {
        // An app listed twice goes in once.
        if pack.apps.iter().any(|i| same_name(&i.name, name)) {
            continue;
        }
        let Some(choice) = choices.get(id) else {
            continue;
        };
        if let Choice::Styled(s) = choice {
            match &s.source {
                Source::Own => {}
                Source::Library(shape) => {
                    let Some(svg) = svg_of(&shape.id) else {
                        continue;
                    };
                    pack.shapes.insert(shape.id.clone(), svg);
                }
                Source::Picture(file) => {
                    let Some(bytes) = picture_of(file) else {
                        continue;
                    };
                    pack.pictures.insert(
                        file.clone(),
                        base64::engine::general_purpose::STANDARD.encode(bytes),
                    );
                }
            }
        }
        pack.apps.push(Item {
            name: name.clone(),
            choice: choice.clone(),
        });
    }
    pack
}

#[must_use]
pub fn to_bytes(pack: &Pack) -> Vec<u8> {
    serde_json::to_vec_pretty(pack).unwrap_or_default()
}

/// The pack in a file's bytes.
pub fn from_bytes(bytes: &[u8]) -> Result<Pack, Refused> {
    #[derive(Deserialize)]
    struct Number {
        vanta_icon_pack: u32,
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Refused::NotOne);
    }
    let number: Number = serde_json::from_slice(bytes).map_err(|_| Refused::NotOne)?;
    match number.vanta_icon_pack {
        0 => Err(Refused::NotOne),
        n if n < FORMAT => Err(Refused::Older),
        n if n > FORMAT => Err(Refused::Newer),
        _ => serde_json::from_slice(bytes).map_err(|_| Refused::NotOne),
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// `styled` with every value in its range.
fn checked(mut styled: Styled) -> Styled {
    styled.style = styled.style.clamped();
    styled.size = styled
        .size
        .filter(|s| s.is_finite())
        .map(|s| s.clamp(0.05, 1.0));
    styled.cut.background = styled
        .cut
        .background
        .filter(|b| b.is_finite())
        .map(|b| b.clamp(0.0, 1.0));
    styled
        .cut
        .dabs
        .retain(|d| d.x.is_finite() && d.y.is_finite() && d.r.is_finite() && d.r > 0.0);
    styled
}

/// Puts the pack's choices into `choices` for the apps of this PC, by
/// name; an app the pack does not name keeps what it had. `keep_svg` keeps
/// a shape on this PC, `false` when it is not one; `keep_picture` keeps a
/// picture's file, its name here, `None` when it is not a picture.
pub fn take(
    pack: &Pack,
    apps: &[Named],
    choices: &mut Choices,
    mut keep_svg: impl FnMut(&str, &str) -> bool,
    mut keep_picture: impl FnMut(&[u8]) -> Option<String>,
) -> Taken {
    let mut taken = Taken::default();
    for item in &pack.apps {
        let here: Vec<&str> = apps
            .iter()
            .filter(|(_, name)| same_name(name, &item.name))
            .map(|(id, _)| id.as_str())
            .collect();
        if here.is_empty() {
            taken.missing += 1;
            continue;
        }
        let choice = match &item.choice {
            Choice::Own => Some(Choice::Own),
            Choice::Styled(s) => {
                let mut s = checked(s.clone());
                let source = match &s.source {
                    Source::Own => Some(Source::Own),
                    Source::Library(shape) => pack
                        .shapes
                        .get(&shape.id)
                        .is_some_and(|svg| keep_svg(&shape.id, svg))
                        .then(|| {
                            let mut shape = shape.clone();
                            shape.credit = shape.credit.map(|c| Box::new(c.cleaned()));
                            Source::Library(shape)
                        }),
                    Source::Picture(file) => pack
                        .pictures
                        .get(file)
                        .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
                        .and_then(|bytes| keep_picture(&bytes))
                        .map(Source::Picture),
                };
                source.map(|source| {
                    s.source = source;
                    Choice::Styled(s)
                })
            }
        };
        let Some(choice) = choice else {
            continue;
        };
        for id in here {
            choices.0.insert(id.to_owned(), choice.clone());
        }
        taken.dressed += 1;
    }
    taken
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_choice::{Cut, Shape};
    use crate::icon_art::edit::Dab;
    use crate::icon_art::Style;
    use crate::iconify::Credit;
    use vanta_core::app_look::Look;

    const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"M2 2h20v20H2z\"/></svg>";

    fn named(id: &str, name: &str) -> Named {
        (id.to_owned(), name.to_owned())
    }

    fn styled(source: Source) -> Choice {
        Choice::Styled(Styled {
            source,
            ..Styled::default()
        })
    }

    #[test]
    fn a_pack_carries_the_choices_by_name_and_no_paths() {
        let apps = [
            named(r"C:\Users\Someone\Desktop\Discord.lnk", "Discord"),
            named(r"C:\Users\Someone\Desktop\Steam.lnk", "Steam"),
            named(r"C:\Users\Someone\Desktop\Notes.lnk", "Notes"),
            named(r"C:\Users\Someone\Desktop\Plain.lnk", "Plain"),
            named(r"C:\Users\Someone\AppData\Start\Discord.lnk", "Discord"),
        ];
        let shape = Shape {
            id: "simple-icons:discord".into(),
            palette: false,
            credit: None,
        };
        let mut choices = Choices::default();
        choices
            .0
            .insert(apps[0].0.clone(), styled(Source::Library(shape.clone())));
        choices.0.insert(apps[1].0.clone(), Choice::Own);
        choices.0.insert(
            apps[2].0.clone(),
            styled(Source::Picture("ab12.png".into())),
        );
        let look = AppLook {
            look: Look::Smoked,
            ..AppLook::default()
        };
        let pack = build(
            &choices,
            look,
            &apps,
            |_| Some(SVG.to_owned()),
            |_| Some(b"picture".to_vec()),
        );
        assert_eq!(pack.apps.len(), 3, "an app with no choice stays out");
        assert_eq!(pack.shapes.len(), 1);
        assert_eq!(pack.pictures.len(), 1);
        let text = String::from_utf8(to_bytes(&pack)).unwrap();
        assert!(!text.contains("Someone") && !text.contains("Desktop"));

        // On another PC: other paths, the names in other cases, one app
        // missing, one listed twice.
        let there = [
            named(r"D:\Desk\discord.lnk", "discord"),
            named(r"D:\Start\discord.lnk", "DISCORD "),
            named(r"D:\Desk\Notes.lnk", "Notes"),
        ];
        let mut theirs = Choices::default();
        let mut kept = Vec::new();
        let taken = take(
            &from_bytes(text.as_bytes()).unwrap(),
            &there,
            &mut theirs,
            |id, svg| {
                kept.push((id.to_owned(), svg.to_owned()));
                true
            },
            |bytes| (bytes == b"picture").then(|| "cd34.png".to_owned()),
        );
        assert_eq!(
            taken,
            Taken {
                dressed: 2,
                missing: 1
            }
        );
        assert_eq!(theirs.0.len(), 3);
        assert_eq!(
            theirs.get(r"D:\Start\discord.lnk"),
            Some(&styled(Source::Library(shape)))
        );
        assert_eq!(kept, [("simple-icons:discord".to_owned(), SVG.to_owned())]);
        // The picture under the name it has here.
        assert_eq!(
            theirs.get(r"D:\Desk\Notes.lnk"),
            Some(&styled(Source::Picture("cd34.png".into())))
        );
    }

    #[test]
    fn what_is_not_a_shape_or_a_picture_is_left_out_and_values_kept_in_range() {
        let credit = Credit {
            set: "Set".into(),
            author: "Someone".into(),
            author_url: "javascript:alert(1)".into(),
            licence: "CC BY 4.0".into(),
            licence_url: "https://creativecommons.org/licenses/by/4.0/".into(),
        };
        let wild = Choice::Styled(Styled {
            source: Source::Library(Shape {
                id: "set:good".into(),
                palette: false,
                credit: Some(Box::new(credit)),
            }),
            style: Style {
                scale: f32::NAN,
                shadow: 9.0,
                ..Style::default()
            },
            size: Some(f32::INFINITY),
            cut: Cut {
                background: Some(-3.0),
                dabs: vec![
                    Dab {
                        x: f32::NAN,
                        y: 0.5,
                        r: 0.1,
                    },
                    Dab {
                        x: 0.5,
                        y: 0.5,
                        r: 0.1,
                    },
                ],
            },
        });
        let pack = Pack {
            vanta_icon_pack: FORMAT,
            look: AppLook::default(),
            apps: vec![
                Item {
                    name: "A".into(),
                    choice: styled(Source::Library(Shape {
                        id: "x:y".into(),
                        ..Shape::default()
                    })),
                },
                Item {
                    name: "B".into(),
                    choice: styled(Source::Picture("p.png".into())),
                },
                Item {
                    name: "C".into(),
                    choice: styled(Source::Library(Shape {
                        id: "no:svg".into(),
                        ..Shape::default()
                    })),
                },
                Item {
                    name: "D".into(),
                    choice: wild,
                },
            ],
            shapes: BTreeMap::from([
                ("x:y".to_owned(), "<html>".to_owned()),
                ("set:good".to_owned(), SVG.to_owned()),
            ]),
            pictures: BTreeMap::from([("p.png".to_owned(), "bm90IGEgcGljdHVyZQ==".to_owned())]),
        };
        let apps = [
            named("a", "A"),
            named("b", "B"),
            named("c", "C"),
            named("d", "D"),
        ];
        let mut choices = Choices::default();
        let taken = take(
            &pack,
            &apps,
            &mut choices,
            |_, svg| svg.starts_with("<svg"),
            |_| None,
        );
        assert_eq!(taken.dressed, 1);
        let Some(Choice::Styled(d)) = choices.get("d") else {
            panic!("{choices:?}");
        };
        assert_eq!(d.style.scale, 1.0);
        assert_eq!(d.style.shadow, 1.0);
        assert_eq!(d.size, None);
        assert_eq!(d.cut.background, Some(0.0));
        assert_eq!(d.cut.dabs.len(), 1);
        let Source::Library(shape) = &d.source else {
            panic!();
        };
        let credit = shape.credit.as_ref().unwrap();
        assert_eq!(credit.author_url, "");
        assert_eq!(
            credit.licence_url,
            "https://creativecommons.org/licenses/by/4.0/"
        );
    }

    #[test]
    fn only_a_pack_of_this_vanta_is_read() {
        assert_eq!(from_bytes(b"{}"), Err(Refused::NotOne));
        assert_eq!(from_bytes(b"not json"), Err(Refused::NotOne));
        assert_eq!(
            from_bytes(br#"{"vanta_icon_pack":0}"#),
            Err(Refused::NotOne)
        );
        // 0.1.0's.
        assert_eq!(
            from_bytes(br#"{"vanta_icon_pack":1,"look":{"mode":"dark"},"auto":true}"#),
            Err(Refused::Older)
        );
        assert_eq!(from_bytes(br#"{"vanta_icon_pack":3}"#), Err(Refused::Newer));
        assert_eq!(
            from_bytes(br#"{"vanta_icon_pack":2,"apps":[{"name":"A"}]}"#),
            Err(Refused::NotOne)
        );
        let empty = from_bytes(br#"{"vanta_icon_pack":2}"#).unwrap();
        assert!(empty.apps.is_empty());
        assert_eq!(empty.look, AppLook::default());
    }
}
