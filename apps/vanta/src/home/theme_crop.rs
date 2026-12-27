//! The editor of one of the user's themes (`07` P9, `04` S6: "crop/focus
//! editor"): a sheet with the theme on the open island and on the island
//! at rest as they will show it, the whole picture with the point of it
//! that stays in view ([`FocalPoint`]), how close it is seen, and the
//! theme's name. A new theme is saved by it; one that is there is saved
//! again.
//!
//! What is edited is kept apart from the page ([`Draft`]): a page built
//! again while the sheet stands (another language, light or dark) shows it
//! as it was.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_core::theme::{self as core, Theme, NAME_MOST, ZOOM};
use vanta_ui::layout::{Align, NodeId, Props, Size};
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, widget, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::field::TextField;
use vanta_ui::widgets::focal::FocalPoint;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Context, Range, Widget};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::page_sheet::PageSheet;
use super::theme::{self, Place, Still};
use super::theme_media::Made;
use super::theme_picker;
use super::theme_sample::{Sample, Spot, Writing};
use crate::i18n::{tr, trf};

/// The picture is decoded this large for the editor, pixels.
pub const PICTURE: u32 = 1280;
/// The tallest the whole picture stands in the sheet, DIPs.
const TALLEST: f32 = 190.0;

/// The surfaces on the stage, DIPs of the screen it stands for: the open
/// island and the island at rest under it.
const OPEN: (f32, f32) = (361.0, 176.0);
const REST: (f32, f32) = (180.0, 36.0);
/// Between the two, and from the stage's top.
const GAP: f32 = space::SCALE[5];

/// A theme being edited.
pub struct Draft {
    theme: Theme,
    pixels: Rc<Pixels>,
    /// What a new theme is made of, until it is saved.
    made: RefCell<Option<Made>>,
    focus: Cell<[f32; 2]>,
    zoom: Cell<f32>,
    name: RefCell<String>,
}

impl Draft {
    /// A theme just made, not saved yet.
    pub fn made(mut made: Made) -> Self {
        let pixels = std::mem::replace(
            &mut made.pixels,
            Pixels {
                width: 0,
                height: 0,
                bgra: Vec::new(),
            },
        );
        let draft = Self::kept(made.theme.clone(), pixels);
        *draft.made.borrow_mut() = Some(made);
        draft
    }

    /// One of the user's, its still decoded to `pixels`.
    pub fn kept(theme: Theme, pixels: Pixels) -> Self {
        Self {
            focus: Cell::new(theme.focus),
            zoom: Cell::new(theme.zoom),
            name: RefCell::new(theme::name_of(&theme).to_owned()),
            pixels: Rc::new(pixels),
            made: RefCell::new(None),
            theme,
        }
    }

    fn is_new(&self) -> bool {
        self.made.borrow().is_some()
    }

    /// Its name as it was typed, or as it was where nothing is left of it.
    fn named(&self) -> String {
        core::named(&self.name.borrow()).unwrap_or_else(|| theme::name_of(&self.theme).to_owned())
    }
}

/// The page the editor is asked for on, and what it edits.
type Asked = Option<(&'static str, Rc<Draft>)>;

/// The editor while its page is built.
struct Shown {
    draft: Rc<Draft>,
    still: Still,
    samples: RefCell<Vec<Sample>>,
    focal: FocalPoint,
    zoom: Slider,
    zoom_row: SettingRow,
}

thread_local! {
    static SHEET: PageSheet = PageSheet::default();
    static ASKED: RefCell<Asked> = const { RefCell::new(None) };
    static SHOWN: RefCell<std::rc::Weak<Shown>> = const { RefCell::new(std::rc::Weak::new()) };
}

fn log(e: &dyn std::fmt::Display) {
    crate::log::error("theme editor", &e.to_string());
}

/// Opens the editor for `draft` on `page`.
pub fn open(page: &'static str, draft: Draft) {
    ASKED.with(|a| *a.borrow_mut() = Some((page, Rc::new(draft))));
    SHEET.with(|s| {
        // Its picture is not kept once it is done with.
        s.on_close(|| ASKED.with(|a| drop(a.borrow_mut().take())));
        s.open(page);
    });
}

/// What the editor edits, while it is asked for on `page`.
fn asked(page: &str) -> Option<Rc<Draft>> {
    if !SHEET.with(PageSheet::wanted) {
        return None;
    }
    ASKED.with(|a| {
        a.borrow()
            .as_ref()
            .filter(|(p, _)| *p == page)
            .map(|(_, d)| Rc::clone(d))
    })
}

/// The focal point, the zoom and the samples' first look, while the editor
/// stands (tests).
pub fn parts() -> Option<(FocalPoint, Slider)> {
    SHOWN.with(|s| {
        s.borrow()
            .upgrade()
            .map(|s| (s.focal.clone(), s.zoom.clone()))
    })
}

/// How the samples draw the theme now: the open island, the island at rest
/// (tests).
pub fn looks() -> Vec<core::Look> {
    SHOWN.with(|s| {
        s.borrow().upgrade().map_or_else(Vec::new, |s| {
            s.samples.borrow().iter().filter_map(Sample::look).collect()
        })
    })
}

/// How close the picture is seen, in words.
fn percent_of(zoom: f64) -> String {
    trf("{} %", &[&format!("{zoom:.0}")])
}

/// Where the point is, in words.
pub fn point_says(x: f32, y: f32) -> String {
    let pct = |v: f32| format!("{:.0}", v * 100.0);
    trf("{} % from the left, {} % from the top", &[&pct(x), &pct(y)])
}

impl Shown {
    /// The samples show the picture framed as it is now.
    fn follow(&self) {
        let still = self
            .still
            .framed(self.draft.focus.get(), self.draft.zoom.get());
        for s in self.samples.borrow().iter() {
            if let Err(e) = s.show(Some(&still)) {
                log(&e);
            }
        }
    }

    /// Draws the two surfaces on the stage of `size`, where the island is:
    /// the top of the screen, in its middle.
    fn draw(&self, cx: &Rc<Context>, on: &ContainerVisual, (w, h): (f32, f32)) -> Result<()> {
        if w <= 0.0 || h <= 0.0 {
            return Ok(());
        }
        // The screen the stage stands for has room for both.
        let k = (w / (OPEN.0 + 2.0 * GAP)).min(h / (OPEN.1 + REST.1 + 3.0 * GAP));
        let still = self
            .still
            .framed(self.draft.focus.get(), self.draft.zoom.get());
        let spot = |y: f32, size: (f32, f32), radius: f32, place, writing| {
            let size = ((size.0 * k).round(), (size.1 * k).round());
            Spot {
                at: (((w - size.0) / 2.0).round(), (y * k).round()),
                size,
                radius: radius * k,
                scale: cx.scale,
                place,
                glass: vanta_ui::glass::Kind::Solid,
                writing,
            }
        };
        let all = [
            spot(GAP, OPEN, radius::XL, Place::Island, Writing::Media),
            spot(
                2.0 * GAP + OPEN.1,
                REST,
                REST.1 / 2.0,
                Place::Plate,
                Writing::Time,
            ),
        ];
        let made = all
            .into_iter()
            .map(|spot| Sample::new(cx, on, spot, Some(&still)))
            .collect::<Result<Vec<_>>>()?;
        *self.samples.borrow_mut() = made;
        Ok(())
    }
}

/// Builds the editor on `page` when it is asked for there; `from` is what
/// opens it.
pub(super) fn build(b: &mut Builder, page: &'static str, from: NodeId) -> Result<()> {
    let Some(draft) = asked(page) else {
        return Ok(());
    };
    let cx = Rc::clone(b.cx());
    let still = Still::draft(&cx.ui, draft.theme.clone(), (*draft.pixels).clone())?;
    let new = draft.is_new();
    let word = if new { "Add theme" } else { "Save" };
    let save = Button::new(&cx, b.tree(), tr(word), Variant::Primary)?;
    save.on_invoke(move || saved(page));
    let title = if new { "New theme" } else { "Edit this theme" };
    SHEET.with(|sheet| {
        sheet.build(b, tr(title), from, Some(save), |b, body| {
            fill(b, body, &cx, &draft, still)
        })
    })
}

fn fill(
    b: &mut Builder,
    body: NodeId,
    cx: &Rc<Context>,
    draft: &Rc<Draft>,
    still: Still,
) -> Result<()> {
    let stage = PreviewStage::new(cx, b.tree(), tr("Theme preview"))?.rounded(radius::SM)?;
    stage.paint(super::game_frame::paint)?;
    b.tree().append(body, stage.node());
    b.live(stage.clone());

    let hint = Label::new(
        cx,
        b.tree(),
        tr("Drag the point to what should stay in view."),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(body, hint.node());
    b.still(hint);

    let room = Size::new(widget::SHEET - 2.0 * space::CARD_PADDING, TALLEST);
    let focal = FocalPoint::new(
        cx,
        b.tree(),
        tr("Point that stays in view"),
        Rc::clone(&draft.pixels),
        room,
    )?
    .says(point_says);
    let [x, y] = draft.focus.get();
    focal.put(x, y)?;
    let props = b.tree().props(focal.node());
    b.tree().set_props(
        focal.node(),
        Props {
            align: Some((Align::Center, Align::Start)),
            ..props
        },
    );
    b.tree().append(body, focal.node());
    b.live(focal.clone());

    let percent = |v: f32| f64::from(v) * 100.0;
    let now = percent(draft.zoom.get());
    let zoom = Slider::new(
        cx,
        b.tree(),
        tr("Zoom"),
        Range {
            min: percent(ZOOM.0),
            max: percent(ZOOM.1),
            value: now,
            step: 5.0,
        },
    )?
    .default_value(100.0)
    .format(percent_of);
    let zoom_row = SettingRow::new(
        cx,
        b.tree(),
        None,
        tr("Zoom"),
        Some(&percent_of(now)),
        Trailing::Control(zoom.node()),
    )?;
    let name = TextField::new(cx, b.tree(), tr("Name"), tr("Name"))?;
    name.set_max(NAME_MOST);
    name.set_text(&draft.name.borrow())?;
    let props = b.tree().props(name.node());
    b.tree().set_props(
        name.node(),
        Props {
            min: Size::new(NAME_WIDE, 0.0),
            max: Size::new(NAME_WIDE, f32::INFINITY),
            ..props
        },
    );
    let name_row = SettingRow::new(
        cx,
        b.tree(),
        None,
        tr("Name"),
        None,
        Trailing::Control(name.node()),
    )?;
    let group = SettingGroup::new(cx, b.tree(), tr("Theme"), vec![zoom_row.clone(), name_row])?;
    b.tree().append(body, group.node());
    b.live(group);
    b.live(zoom.clone());
    b.live(name.clone());

    let editor = Rc::new(Shown {
        draft: Rc::clone(draft),
        still,
        samples: RefCell::default(),
        focal: focal.clone(),
        zoom: zoom.clone(),
        zoom_row,
    });
    // What the controls keep must not keep the editor, which keeps them.
    let weak = Rc::downgrade(&editor);
    focal.on_change({
        let weak = weak.clone();
        move |(x, y)| {
            if let Some(e) = weak.upgrade() {
                e.draft.focus.set([x, y]);
                e.follow();
            }
        }
    });
    zoom.on_change({
        let weak = weak.clone();
        move |v| {
            if let Some(e) = weak.upgrade() {
                e.draft.zoom.set((v / 100.0) as f32);
                if let Err(e) = e.zoom_row.set_text(tr("Zoom"), Some(&percent_of(v))) {
                    log(&e);
                }
                e.follow();
            }
        }
    });
    name.on_change({
        let draft = Rc::clone(draft);
        move |text| *draft.name.borrow_mut() = text
    });
    stage.on_size({
        // The stage keeps this: it must not keep the stage.
        let (cx, content) = (Rc::clone(cx), stage.content().clone());
        move |size| {
            if let Some(Err(e)) = weak.upgrade().map(|e| e.draw(&cx, &content, size)) {
                log(&e);
            }
        }
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&editor));
    b.keep(editor);
    Ok(())
}

/// How wide the name's field is, DIPs.
const NAME_WIDE: f32 = 220.0;

/// The page was made: the sheet opens when it is asked for there.
pub fn wire(page: &str, window: &Window) {
    if asked(page).is_some() {
        SHEET.with(|s| s.wire(window));
    }
}

/// Saves the theme as it is framed, on a thread, and closes the sheet.
fn saved(page: &'static str) {
    let Some(draft) = asked(page) else {
        return;
    };
    let (focus, zoom, name) = (draft.focus.get(), draft.zoom.get(), draft.named());
    let id = draft.theme.id.clone();
    let made = draft.made.borrow_mut().take();
    SHEET.with(PageSheet::close);
    let new = made.is_some();
    let of = id.clone();
    theme_picker::work(
        page,
        move || match made {
            Some(mut made) => {
                made.theme.focus = focus;
                made.theme.zoom = zoom;
                made.theme.name = [("en".to_owned(), name)].into();
                theme::add(&made)
            }
            None => theme::reframe(&of, focus, zoom, &name),
        },
        move |came| theme_picker::was_saved(page, &id, new, came),
    );
}
