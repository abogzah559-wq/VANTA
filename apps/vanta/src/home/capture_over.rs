//! The Capture page's "Over the video" group (`05` C6): the webcam in a
//! corner, rings where the mouse is pressed, the keys pressed. All of it is
//! off until it is chosen, and there only while a recording runs.
//!
//! The recorder says which webcams there are (`vanta-capture.exe
//! --webcams`), on a thread, each time the page is made with the webcam on
//! or that is turned on: they come and go. Listing them turns none on. The
//! page is made again when there are others.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_capture::over::{Corner, Large, Over, Webcam};
use vanta_capture::protocol::Event;
use vanta_core::settings::Settings;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::capture_page::{again, save, Spots};
use crate::i18n::tr;

/// A webcam: Windows' name for it, and what it is called.
pub type Camera = (String, String);

const CORNERS: [(Corner, &str); 4] = [
    (Corner::TopLeft, "Top left"),
    (Corner::TopRight, "Top right"),
    (Corner::BottomLeft, "Bottom left"),
    (Corner::BottomRight, "Bottom right"),
];

const SIZES: [(Large, &str, &str); 3] = [
    (
        Large::Small,
        "Small",
        "Nearly a fifth of the video's height.",
    ),
    (Large::Medium, "Medium", "A quarter of the video's height."),
    (Large::Large, "Large", "A third of the video's height."),
];

const SHAPES: [(&str, &str); 2] = [
    ("Rounded", "The whole picture, with rounded corners."),
    ("Circle", "Only the middle of the picture."),
];

/// What the recorder draws over a recording.
pub fn over(s: &Settings) -> Over {
    Over {
        webcam: s.capture_webcam.then(|| Webcam {
            link: s.capture_webcam_link.clone(),
            corner: Corner::parse(&s.capture_webcam_corner),
            large: Large::parse(&s.capture_webcam_size),
            circle: s.capture_webcam_circle,
            mirror: s.capture_webcam_mirror,
        }),
        clicks: s.capture_clicks,
        keys: s.capture_keys,
    }
}

#[derive(Default)]
struct State {
    /// The webcams there were at the last look.
    all: Option<Vec<Camera>>,
    busy: bool,
    fake: Option<Vec<Camera>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn cameras() -> Option<Vec<Camera>> {
    STATE.with(|s| s.borrow().all.clone())
}

/// Tests: these are the webcams, and the recorder is not asked.
pub fn use_fake(all: Option<Vec<Camera>>) {
    STATE.with(|s| {
        *s.borrow_mut() = State {
            fake: all,
            ..State::default()
        };
    });
}

/// Asks for the webcams on a thread.
fn read(ui: &Rc<Ui>) {
    let Ok(poster) = ui.poster() else {
        return;
    };
    let fake = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let begins = !std::mem::replace(&mut s.busy, true);
        begins.then(|| s.fake.clone())
    });
    let Some(fake) = fake else {
        return;
    };
    let done = move |all: Vec<Camera>| {
        let news = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.busy = false;
            s.all.replace(all) != s.all
        });
        if news {
            again();
        }
    };
    if let Some(all) = fake {
        poster.post(move || done(all));
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-webcams".into())
        .spawn(move || {
            let all = ask();
            poster.post(move || done(all));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("capture page", &e);
    }
}

fn ask() -> Vec<Camera> {
    let said = super::capture_video::answer("--webcams").unwrap_or_default();
    let all = said.lines().filter_map(|l| match Event::parse(l) {
        Some(Event::Webcam(link, name)) => Some((link, name)),
        _ => None,
    });
    all.collect()
}

/// Which of `all` the settings mean: the one chosen, else the first; `None`:
/// that one is not connected, or there is none.
fn meant(s: &Settings, all: &[Camera]) -> Option<usize> {
    let link = &s.capture_webcam_link;
    if link.is_empty() {
        return (!all.is_empty()).then_some(0);
    }
    all.iter().position(|(l, _)| l.eq_ignore_ascii_case(link))
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    cx: Rc<Context>,
    group: SettingGroup,
    webcam: Toggle,
    camera: (SettingRow, Select),
    corner: Select,
    size: (SettingRow, Segmented),
    shape: (SettingRow, Segmented),
    mirror: Toggle,
    clicks: Toggle,
    keys: Toggle,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let over = over(s);
        self.webcam.set_on(over.webcam.is_some())?;
        let (row, select) = &self.camera;
        let known = cameras();
        let i = meant(s, known.as_deref().unwrap_or_default());
        select.set_chosen(i)?;
        let any = known.as_ref().is_some_and(|all| !all.is_empty());
        select.set_placeholder(tr(if any { "Choose…" } else { "None" }))?;
        select.set_enabled(any)?;
        let says = match (&known, i) {
            (None, _) => "Looking for cameras…",
            (Some(_), Some(_)) => "It is on only while a recording runs.",
            (Some(all), None) if all.is_empty() => "No camera is connected.",
            (Some(_), None) => "The one you chose isn't connected.",
        };
        row.set_text(tr("Camera"), Some(tr(says)))?;
        let place = |at: Option<usize>| at.unwrap_or_default();
        let (corner, large) = (
            Corner::parse(&s.capture_webcam_corner),
            Large::parse(&s.capture_webcam_size),
        );
        let corner = CORNERS.iter().position(|c| c.0 == corner);
        self.corner.set_chosen(Some(place(corner)))?;
        let size = place(SIZES.iter().position(|l| l.0 == large));
        self.size.1.select(size)?;
        self.size.0.set_text(tr("Size"), Some(tr(SIZES[size].2)))?;
        let shape = usize::from(s.capture_webcam_circle);
        self.shape.1.select(shape)?;
        let says = tr(SHAPES[shape].1);
        self.shape.0.set_text(tr("Shape"), Some(says))?;
        self.mirror.set_on(s.capture_webcam_mirror)?;
        self.clicks.set_on(s.capture_clicks)?;
        self.keys.set_on(s.capture_keys)?;

        let on = s.capture_webcam;
        let shown = [true, on, on, on, on, on, true, true];
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &shown) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

/// The group, at the end of `column`.
pub(super) fn build(
    b: &mut Builder,
    column: NodeId,
    spots: &mut Spots,
    s: &Settings,
) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    if s.capture_webcam {
        read(&cx.ui);
    }
    let layer = b.layer().clone();

    let webcam = spots.switch(
        b,
        "Webcam",
        tr("You, in a corner of the video while you record."),
    )?;
    {
        let ui = Rc::clone(&cx.ui);
        webcam.1.on_change(move |on| {
            if on {
                read(&ui);
            }
            save(|s| s.capture_webcam = on);
        });
    }
    let all = cameras().unwrap_or_default();
    let names: Vec<String> = all.iter().map(|c| c.1.clone()).collect();
    let select = Select::new(&cx, &layer, b.tree(), tr("Camera"), &names, None)?;
    select.on_change(move |i| {
        if let Some((link, _)) = all.get(i) {
            save(|s| s.capture_webcam_link.clone_from(link));
        }
    });
    let camera = (spots.row(b, "Camera", select.node())?, select);

    let names = CORNERS.map(|c| tr(c.1).to_owned());
    let corner = Select::new(&cx, &layer, b.tree(), tr("Corner"), &names, None)?;
    corner.on_change(|i| save(|s| s.capture_webcam_corner = CORNERS[i].0.word().into()));
    let corner_row = spots.row(b, "Corner", corner.node())?;
    let says = tr("Choose one that covers nothing you need.");
    corner_row.set_text(tr("Corner"), Some(says))?;

    let words = SIZES.map(|l| tr(l.1));
    let size = Segmented::new(&cx, b.tree(), tr("Size"), &words, 1)?;
    size.on_change(|i| save(|s| s.capture_webcam_size = SIZES[i].0.word().into()));
    let size = (spots.row(b, "Size", size.node())?, size);

    let words = SHAPES.map(|l| tr(l.0));
    let shape = Segmented::new(&cx, b.tree(), tr("Shape"), &words, 0)?;
    shape.on_change(|i| save(|s| s.capture_webcam_circle = i == 1));
    let shape = (spots.row(b, "Shape", shape.node())?, shape);

    let mirror = spots.switch(b, "Mirrored", tr("As you see yourself in a mirror."))?;
    mirror
        .1
        .on_change(|on| save(|s| s.capture_webcam_mirror = on));

    let clicks = spots.switch(
        b,
        "Mouse clicks",
        tr("A ring where you click, in recordings of a screen."),
    )?;
    clicks.1.on_change(|on| save(|s| s.capture_clicks = on));
    let keys = spots.switch(
        b,
        "Keys you press",
        tr("At the bottom, in recordings of a screen. Whatever you type is seen, passwords too."),
    )?;
    keys.1.on_change(|on| save(|s| s.capture_keys = on));

    let rows = vec![
        webcam.0,
        camera.0.clone(),
        corner_row,
        size.0.clone(),
        shape.0.clone(),
        mirror.0,
        clicks.0,
        keys.0,
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Over the video"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(camera.1.clone());
    b.live(corner.clone());
    b.live(size.1.clone());
    b.live(shape.1.clone());
    Ok(Controls {
        cx,
        group,
        webcam: webcam.1,
        camera,
        corner,
        size,
        shape,
        mirror: mirror.1,
        clicks: clicks.1,
        keys: keys.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_drawn_until_it_is_chosen() {
        let mut s = Settings::default();
        assert!(over(&s).is_empty());
        s.capture_webcam_link = "one".into();
        s.capture_webcam_corner = "tl".into();
        s.capture_webcam_size = "large".into();
        s.capture_webcam_circle = true;
        assert!(over(&s).is_empty());
        s.capture_webcam = true;
        s.capture_keys = true;
        let webcam = Webcam {
            link: "one".into(),
            corner: Corner::TopLeft,
            large: Large::Large,
            circle: true,
            mirror: false,
        };
        let all = Over {
            webcam: Some(webcam),
            clicks: false,
            keys: true,
        };
        assert_eq!(over(&s), all);
    }

    #[test]
    fn the_camera_chosen_is_kept_while_it_is_away() {
        let one = |n: &str| (n.to_owned(), n.to_uppercase());
        let mut s = Settings::default();
        assert_eq!(meant(&s, &[]), None);
        assert_eq!(meant(&s, &[one("a"), one("b")]), Some(0));
        s.capture_webcam_link = "B".into();
        assert_eq!(meant(&s, &[one("a"), one("b")]), Some(1));
        assert_eq!(meant(&s, &[one("a")]), None);
    }
}
