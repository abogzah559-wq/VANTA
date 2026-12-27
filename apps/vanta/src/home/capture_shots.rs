//! The Capture page's screenshots, under "Files" (`05` C6): the kind of
//! file one is, and what else is made of it.

use vanta_capture::shot::{Kind, Shots};
use vanta_core::settings::Settings;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::Widget;
use windows::core::Result;

use std::rc::Rc;

use super::capture_page::{save, Spots};
use crate::i18n::tr;

/// The kinds of picture: what each is good for.
const KINDS: [(Kind, &str, &str); 3] = [
    (Kind::Png, "PNG", "Exact, and every program opens it."),
    (
        Kind::Jpeg,
        "JPEG",
        "Small, for sending; fine detail blurs a little.",
    ),
    (
        Kind::Webp,
        "WebP",
        "Exact, and smaller than PNG; some old programs can't open it.",
    ),
];

/// What the recorder makes of a screenshot.
pub fn shots(s: &Settings) -> Shots {
    Shots {
        kind: Kind::parse(&s.capture_shot_kind),
        hdr: s.capture_shot_hdr,
        copy: s.capture_shot_copy,
    }
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    kind: (SettingRow, Segmented),
    hdr: Toggle,
    copy: Toggle,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let shots = shots(s);
        let i = KINDS.iter().position(|k| k.0 == shots.kind).unwrap_or(0);
        let (row, kinds) = &self.kind;
        kinds.select(i)?;
        row.set_text(tr("Screenshot files"), Some(tr(KINDS[i].2)))?;
        self.hdr.set_on(shots.hdr)?;
        self.copy.set_on(shots.copy)
    }
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());

    let words = KINDS.map(|(_, name, _)| name);
    let kind = Segmented::new(&cx, b.tree(), tr("Screenshot files"), &words, 0)?;
    kind.on_change(|i| save(|s| s.capture_shot_kind = KINDS[i].0.word().into()));
    let kind = (spots.row(b, "Screenshot files", kind.node())?, kind);
    let copy = spots.switch(
        b,
        "Copy screenshots",
        tr("Each is on the clipboard too, ready to paste."),
    )?;
    copy.1.on_change(|on| save(|s| s.capture_shot_copy = on));
    let hdr = spots.switch(
        b,
        "Keep the light of HDR screens",
        tr("A second file (JPEG XR) beside the picture, for HDR screens."),
    )?;
    hdr.1.on_change(|on| save(|s| s.capture_shot_hdr = on));
    let rows = vec![kind.0.clone(), copy.0, hdr.0];
    let group = SettingGroup::new(&cx, b.tree(), tr("Screenshots"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    b.live(kind.1.clone());
    Ok(Controls {
        kind,
        hdr: hdr.1,
        copy: copy.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_say_what_a_screenshot_is() {
        let mut s = Settings::default();
        let first = Shots {
            kind: Kind::Png,
            hdr: false,
            copy: true,
        };
        assert_eq!(shots(&s), first);
        s.capture_shot_kind = "webp".into();
        s.capture_shot_hdr = true;
        s.capture_shot_copy = false;
        let other = Shots {
            kind: Kind::Webp,
            hdr: true,
            copy: false,
        };
        assert_eq!(shots(&s), other);
        s.capture_shot_kind = "bmp".into();
        assert_eq!(shots(&s).kind, Kind::Png);
        for kind in Kind::ALL {
            assert!(KINDS.iter().any(|k| k.0 == kind));
        }
    }
}
