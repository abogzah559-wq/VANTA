//! The microphone's simple mode (`06` M5): five cards with one slider each.
//! A card opens to everything there is to turn of what it does.

use std::cell::Cell;
use std::rc::Rc;

use vanta_audio::eq::Band;
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::tokens::space;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::{Context, Range, Widget};
use windows::core::Result;

use super::microphone_help::{self as help, Helps};
use super::microphone_knobs::{figured, gained, percent, Made, Stage, SLIDER};
use super::microphone_page::Found;
use super::microphone_sound::{change, follow, kept, log, Shows};
use crate::i18n::{tr, trf};
use crate::microphone::simple::Slide;
use crate::microphone::sound::Kept;

/// A card: its slider, and the stages it opens to.
struct Def {
    slide: Slide,
    icon: Icon,
    name: &'static str,
    says: &'static str,
    stages: &'static [Stage],
    /// The knobs that do what the slider does already.
    without: &'static [&'static str],
}

const CARDS: [Def; 5] = [
    Def {
        slide: Slide::Noise,
        icon: Icon::Wind,
        name: "Noise suppression",
        says: "Takes out fans, the room and what goes on behind you.",
        stages: &[Stage::Noise, Stage::Clicks, Stage::Hum, Stage::Rumble],
        without: &["How much noise goes"],
    },
    Def {
        slide: Slide::Gate,
        icon: Icon::DoorOpen,
        name: "Noise gate",
        says: "Silence between your words; higher lets less by.",
        stages: &[Stage::Gate],
        without: &[],
    },
    Def {
        slide: Slide::Clarity,
        icon: Icon::SlidersVertical,
        name: "Voice clarity",
        says: "A clearer tone, and a little air over it.",
        stages: &[Stage::Equaliser, Stage::Air, Stage::Hiss],
        without: &[],
    },
    Def {
        slide: Slide::Even,
        icon: Icon::AudioLines,
        name: "Even volume",
        says: "Quiet words come up, loud ones stay where they are.",
        stages: &[Stage::Even],
        without: &[],
    },
    Def {
        slide: Slide::Output,
        icon: Icon::ArrowUpToLine,
        name: "Output level",
        says: "How loud apps hear you.",
        stages: &[Stage::Input, Stage::Output],
        without: &["Louder or quieter"],
    },
];

thread_local! {
    /// The cards that are open, as long as VANTA runs.
    static OPEN: Cell<[bool; CARDS.len()]> = const { Cell::new([false; CARDS.len()]) };
}

/// A row of a card but its first.
pub(super) enum Line {
    /// A stage's own switch.
    Switch(Stage, SettingRow, Toggle),
    Knob(Stage, Made),
    /// What VANTA sets by listening.
    Help(SettingRow),
}

impl Line {
    pub fn row(&self) -> &SettingRow {
        match self {
            Line::Switch(_, row, _) | Line::Help(row) => row,
            Line::Knob(_, made) => &made.row,
        }
    }

    /// Whether it has a place now: a knob of what is off does nothing.
    pub fn counts(&self, k: &Kept) -> bool {
        match self {
            Line::Knob(stage, made) => {
                let chosen = matches!(stage, Stage::Noise | Stage::Equaliser);
                let works = stage.works(&k.sound) || made.is_held();
                made.counts(k) && (chosen || works || !stage.has_switch())
            }
            _ => true,
        }
    }

    pub fn show(&self, k: &Kept) -> Result<()> {
        match self {
            Line::Switch(stage, _, toggle) => toggle.set_on(stage.works(&k.sound)),
            Line::Knob(_, made) => made.show(k),
            Line::Help(_) => Ok(()),
        }
    }
}

/// The rows of `stage`: its switch where `switch`, its knobs but `without`,
/// and what VANTA can set of it.
pub(super) fn lines(
    b: &mut Builder,
    stage: Stage,
    switch: bool,
    without: &[&str],
    k: &Kept,
) -> Result<Vec<Line>> {
    let cx = Rc::clone(b.cx());
    let mut all = Vec::new();
    if switch && stage.has_switch() {
        let (name, says) = stage.words();
        let toggle = Toggle::new(&cx, b.tree(), "")?;
        toggle.on_change(move |on| change(|k| stage.turn(k, on)));
        let trailing = Trailing::Toggle(toggle.clone());
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(tr(says)), trailing)?
            .wrap(b.tree());
        all.push(Line::Switch(stage, row, toggle));
    }
    for knob in stage.knobs() {
        if !without.contains(&knob.name) {
            all.push(Line::Knob(stage, Made::new(b, knob, k)?));
        }
    }
    let helps = match stage {
        Stage::Input => Some(Helps::Level),
        Stage::Noise => Some(Helps::Room),
        Stage::Output => Some(Helps::Loudness),
        _ => None,
    };
    if let Some(helps) = helps {
        all.push(Line::Help(help::row(b, helps)?));
    }
    Ok(all)
}

/// What a slider stands at, in words.
fn stands(slide: Slide, v: f64, k: &Kept) -> String {
    // A curve drawn by hand works with the slider at nothing.
    let drawn = || k.sound.eq && k.sound.bands.iter().any(Band::works);
    match slide {
        Slide::Output => gained(v),
        Slide::Clarity if v <= 0.0 && drawn() => tr("Custom").to_owned(),
        _ if v <= 0.0 => tr("Off").to_owned(),
        _ => percent(v),
    }
}

struct Card {
    at: usize,
    cx: Rc<Context>,
    group: SettingGroup,
    slider: Slider,
    figure: Value,
    opens: Button,
    lines: Vec<Line>,
}

impl Card {
    fn arrange(&self, k: &Kept) {
        let open = OPEN.get()[self.at];
        let rows = self.lines.iter().map(|l| open && l.counts(k));
        let keep: Vec<bool> = std::iter::once(true).chain(rows).collect();
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &keep) {
                log(&e);
            }
        });
    }

    fn turn(&self) -> Result<()> {
        let mut open = OPEN.get();
        open[self.at] = !open[self.at];
        OPEN.set(open);
        self.opens.set_icon(chevron(open[self.at]))?;
        let says = says_open(self.at, open[self.at]);
        self.opens.set_label(&says)?;
        self.opens.set_description(&says);
        self.arrange(&kept());
        Ok(())
    }
}

fn chevron(open: bool) -> Icon {
    if open {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    }
}

fn says_open(card: usize, open: bool) -> String {
    let name = tr(CARDS[card].name);
    if open {
        trf("Fewer settings: {}", &[&name])
    } else {
        trf("More settings: {}", &[&name])
    }
}

impl Shows for Card {
    fn show(&self, k: &Kept) -> Result<()> {
        let slide = CARDS[self.at].slide;
        let v = slide.get(k);
        self.figure.set_text(&stands(slide, v, k))?;
        if !self.slider.dragged() {
            self.slider.set_value(v)?;
        }
        for line in &self.lines {
            line.show(k)?;
        }
        if OPEN.get()[self.at] {
            self.arrange(k);
        }
        Ok(())
    }
}

/// What there is to gain, in `parent`, while the effect is off.
pub(super) fn promise(b: &mut Builder, parent: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let gains = CARDS
        .iter()
        .filter(|c| matches!(c.slide, Slide::Noise | Slide::Clarity | Slide::Even));
    let rows = gains
        .map(|c| {
            let (icon, says) = (Some(c.icon), Some(tr(c.says)));
            SettingRow::new(&cx, b.tree(), icon, tr(c.name), says, Trailing::Nothing)
        })
        .collect::<Result<Vec<_>>>()?;
    let group = SettingGroup::new(&cx, b.tree(), tr("What it does"), rows)?;
    b.tree().append(parent, group.node());
    b.live(group);
    Ok(())
}

/// The five cards, in `parent`.
pub(super) fn build(b: &mut Builder, parent: NodeId) -> Result<Vec<Found>> {
    (0..CARDS.len()).map(|at| card(b, parent, at)).collect()
}

fn card(b: &mut Builder, parent: NodeId, at: usize) -> Result<Found> {
    let def = &CARDS[at];
    let k = kept();
    let cx = Rc::clone(b.cx());
    let slide = def.slide;
    let (min, max, step, comes) = match slide {
        Slide::Output => (-24.0, 24.0, 0.5, 0.0),
        _ => (0.0, 100.0, 1.0, 50.0),
    };
    let range = Range {
        min,
        max,
        value: slide.get(&k),
        step,
    };
    let mut slider = Slider::new(&cx, b.tree(), tr(def.name), range)?
        .width(b.tree(), SLIDER)
        .default_value(comes)
        .format(move |v| stands(slide, v, &kept()));
    if slide == Slide::Output {
        slider = slider.origin(0.0);
    }
    slider.on_change(move |v| change(|k| slide.set(k, v)));
    let (line, figure) = figured(b, &slider);
    let open = OPEN.get()[at];
    let opens = IconButton::new(
        &cx,
        b.tree(),
        chevron(open),
        &says_open(at, open),
        Variant::Ghost,
    )?;
    let ends = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(ends, line);
    b.tree().append(ends, opens.node());
    let first = SettingRow::new(
        &cx,
        b.tree(),
        Some(def.icon),
        tr(def.name),
        Some(tr(def.says)),
        Trailing::Control(ends),
    )?
    .wrap(b.tree());
    b.live(opens.clone());
    let found = (def.name, first.node(), slider.node());

    let mut all = Vec::new();
    for (i, stage) in def.stages.iter().enumerate() {
        all.extend(lines(b, *stage, i > 0, def.without, &k)?);
    }
    let rows = std::iter::once(first).chain(all.iter().map(|l| l.row().clone()));
    let group = SettingGroup::new(&cx, b.tree(), tr(def.name), rows.collect())?;
    if !open {
        group.show_first(b.tree(), 1)?;
    }
    b.tree().append(parent, group.node());
    b.live(group.clone());
    let card = Rc::new(Card {
        at,
        cx,
        group,
        slider,
        figure,
        opens: opens.clone(),
        lines: all,
    });
    let weak = Rc::downgrade(&card);
    opens.on_invoke(move || {
        if let Some(Err(e)) = weak.upgrade().map(|c| c.turn()) {
            log(&e);
        }
    });
    follow(b, card)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Voice clarity" said "Off" over a curve that apps hear.
    #[test]
    fn a_curve_that_works_is_not_off() {
        use crate::microphone::simple::draw;
        use vanta_audio::settings::Profile;
        let says = |k: &Kept| stands(Slide::Clarity, Slide::Clarity.get(k), k);
        let mut k = Kept::from(Profile::Chat);
        assert_eq!(says(&k), "Off");
        k.change(|k| draw(k, 2, 3000.0, 6.0));
        assert_eq!(says(&k), "Custom");
        k.change(|k| k.sound.eq = false);
        assert_eq!(says(&k), "Off");
        k.change(|k| Slide::Clarity.set(k, 40.0));
        assert_eq!(says(&k), "40%");
    }

    #[test]
    fn every_stage_is_in_one_card() {
        for stage in Stage::ALL {
            let holding = CARDS.iter().filter(|c| c.stages.contains(&stage));
            assert_eq!(holding.count(), 1, "{stage:?}");
        }
        // What a card leaves out is there to be left out.
        for card in &CARDS {
            for name in card.without {
                let mut knobs = card.stages.iter().flat_map(|s| s.knobs());
                assert!(knobs.any(|k| k.name == *name), "{name}");
            }
        }
    }
}
