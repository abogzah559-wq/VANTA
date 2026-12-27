//! What one app wears by its own choice (`07` P1.3), made in the editor
//! of its icon and kept in `<data>\app-icons.json` by the app's id.
//!
//! An app with no choice wears the look chosen for every app (0.1.0's
//! "Same as all apps"). Its own icon ([`Choice::Own`]) stays whatever
//! every app wears; a style ([`Choice::Styled`]) is drawn on its own icon
//! on a picture of the user's, kept in `<data>\app-images\` under a
//! name made from its bytes, or on a shape of the icon library (`07` P1.5,
//! [`crate::iconify`]), its credit kept with it for About. A look for every app leaves the apps with a
//! choice as they are (`app_wear`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::icon_art::edit::{self, Dab};
use crate::icon_art::{self, Canvas, Style};
use crate::iconify::Credit;

/// The file of the choices, in VANTA's data folder.
const FILE: &str = "app-icons.json";
/// The folder of the pictures the choices are drawn from.
const PICTURES: &str = "app-images";

/// What one app wears.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Its own icon, whatever every app wears.
    Own,
    /// A style drawn on its own icon or on a picture.
    Styled(Styled),
}

/// What a style is drawn on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// The app's own icon: its symbol, its tile taken away when it is one.
    #[default]
    Own,
    /// A picture of the user's: its file's name in `app-images`.
    Picture(String),
    /// A shape of the icon library.
    Library(Shape),
}

/// A shape of the icon library, as chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shape {
    /// `prefix:name`, as the library writes it.
    pub id: String,
    /// It carries its own colours (a logo).
    pub palette: bool,
    /// What its licence asks to be said in About; none when nothing.
    pub credit: Option<Box<Credit>>,
}

/// How a picture's background is taken away.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cut {
    /// From its corners, with this tolerance (0–1).
    pub background: Option<f32>,
    /// By hand.
    pub dabs: Vec<Dab>,
}

/// A style on a source.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Styled {
    pub source: Source,
    pub style: Style,
    /// The visual size the finished icon is made (the apps beside it's,
    /// `edit::visual_size`); `None`: as the style draws it.
    pub size: Option<f32>,
    /// A picture's background taken away.
    pub cut: Cut,
}

impl Styled {
    /// The name of its look, for its icon's file: the same style on the
    /// same source always gives the same name.
    #[must_use]
    pub fn key(&self) -> String {
        format!(
            "own {}",
            serde_json::to_string(self).unwrap_or_else(|_| "?".to_owned())
        )
    }
}

/// The choices of every app that has one, by app id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Choices(pub BTreeMap<String, Choice>);

impl Choices {
    /// The choices kept in `data`; none when there is no file or it cannot
    /// be read.
    #[must_use]
    pub fn load(data: &Path) -> Choices {
        std::fs::read(data.join(FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Keeps them in `data`.
    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        let text = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let path = data.join(FILE);
        let part = data.join(format!("{FILE}.part"));
        std::fs::write(&part, text)?;
        std::fs::rename(part, path)
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Choice> {
        self.0.get(id)
    }

    /// The credits the shapes worn ask for, each once, in the order of
    /// their collections' names: what About lists (`07` P1.5).
    #[must_use]
    pub fn credits(&self) -> Vec<Credit> {
        let mut out: Vec<Credit> = Vec::new();
        for choice in self.0.values() {
            if let Choice::Styled(Styled {
                source:
                    Source::Library(Shape {
                        credit: Some(c), ..
                    }),
                ..
            }) = choice
            {
                if !out.contains(&**c) {
                    out.push((**c).clone());
                }
            }
        }
        out.sort_by(|a, b| a.set.cmp(&b.set).then(a.author.cmp(&b.author)));
        out
    }
}

/// Where the picture named `name` is kept.
#[must_use]
pub fn picture_path(data: &Path, name: &str) -> PathBuf {
    data.join(PICTURES).join(name)
}

/// Keeps a copy of `picture` (as PNG) in `data`'s pictures, named by its
/// bytes: the same picture is kept once. Gives its name.
pub fn keep_picture(data: &Path, picture: &Canvas) -> std::io::Result<String> {
    let png = icon_art::ico::png(picture);
    let hash = crate::elevated::sha256(&png);
    let name: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("{name}.png");
    let path = picture_path(data, &name);
    if !path.is_file() {
        std::fs::create_dir_all(path.parent().unwrap_or(data))?;
        std::fs::write(&path, png)?;
    }
    Ok(name)
}

/// The picture named `name`, kept in `data`.
#[must_use]
pub fn read_picture(data: &Path, name: &str) -> Option<Canvas> {
    let bytes = std::fs::read(picture_path(data, name)).ok()?;
    let rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Canvas::from_rgba8(rgba.width(), rgba.height(), rgba.as_raw())
}

/// What `styled` is drawn on: the app's own icon's symbol (`own`), the
/// picture (`picture`) with its background cut away, or the library's
/// shape drawn ([`shape`], given as `picture`). `None` without it.
#[must_use]
pub fn glyph(styled: &Styled, own: Option<&Canvas>, picture: Option<&Canvas>) -> Option<Canvas> {
    match styled.source {
        Source::Own => own.map(|o| icon_art::looks::split(o).symbol),
        Source::Picture(_) => picture.map(|p| cut(p, &styled.cut)),
        Source::Library(_) => picture.cloned(),
    }
}

/// The library's shape `svg`, `side` pixels square: in white when it takes
/// a colour (a style's symbol colour tints it; its own colour is white), in
/// its own colours when it carries them. `None` when it cannot be drawn.
#[must_use]
pub fn shape(svg: &str, palette: bool, side: u32) -> Option<Canvas> {
    let drawn = crate::glyph_icon::draw_svg(svg, (!palette).then_some([0xFF, 0xFF, 0xFF]), side)?;
    Canvas::from_rgba8(drawn.width(), drawn.height(), drawn.as_raw())
}

/// `picture` with its background taken away as `cut` says.
#[must_use]
pub fn cut(picture: &Canvas, cut: &Cut) -> Canvas {
    let auto = match cut.background {
        Some(t) => edit::without_background(picture, t),
        None => picture.clone(),
    };
    if cut.dabs.is_empty() {
        auto
    } else {
        edit::erased(&auto, &cut.dabs)
    }
}

/// `glyph` (from [`glyph`]) drawn by `styled`, `side` pixels.
#[must_use]
pub fn draw(glyph: &Canvas, styled: &Styled, side: u32) -> Canvas {
    let out = icon_art::style::render(glyph, &styled.style, side);
    match styled.size {
        Some(size) => edit::sized_to(&out, size),
        None => out,
    }
}

/// The `.ico` of `glyph` drawn by `styled`, through the master (`07`
/// P1.2).
#[must_use]
pub fn ico(glyph: &Canvas, styled: &Styled) -> Vec<u8> {
    let master = draw(&icon_art::master(glyph), styled, icon_art::MASTER);
    icon_art::ico::ico(&icon_art::ico::ladder(&master))
}

#[cfg(test)]
mod tests;
