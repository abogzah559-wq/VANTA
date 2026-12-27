//! The microphone's studio (`06` M5): everything that is done to the sound
//! as a path of modules, from the microphone to the apps, each with its
//! level. The order is the effect's and stays. Under the path is all there
//! is to turn of the module that is chosen; the equaliser's over it its
//! curve ([`super::microphone_tone`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use vanta_audio::chain::Stage as At;
use vanta_ui::icon::Icon;
use vanta_ui::input::{Event, Interactive};
use vanta_ui::layout::{Align, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, TEXT_SECONDARY, TEXT_TERTIARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::frame::{SettingGroup, Tile};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::level::LevelMeter;
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::{Access, Context, Widget};
use vanta_ui::window::Window;
use windows::core::Result;
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::microphone_cards::{lines, Line};
use super::microphone_knobs::Stage;
use super::microphone_meters::{hears, said, share, Hears, Now, DOWN, PARTS, TURNS};
use super::microphone_page::Found;
use super::microphone_sound::{follow, kept, log, Shows};
use super::microphone_tone::Equaliser;
use crate::i18n::tr;
use crate::microphone::sound::Kept;

/// A module's width, and what it holds from its edge: eleven of them are
/// the page's width.
const MODULE: f32 = 66.0;
const INSET: f32 = space::SCALE[1];
const GLYPH: f32 = 20.0;
/// How high its meters are.
const THIN: f32 = 4.0;

thread_local! {
    /// The module that is chosen, as long as VANTA runs.
    static CHOSEN: Cell<usize> = const { Cell::new(0) };
}

/// Where a stage's level is taken.
fn after(stage: Stage) -> At {
    match stage {
        Stage::Input => At::Trim,
        Stage::Rumble => At::Cut,
        Stage::Hum => At::Hum,
        Stage::Noise => At::Noise,
        Stage::Clicks => At::Clicks,
        Stage::Gate => At::Gate,
        Stage::Hiss => At::Soft,
        Stage::Equaliser => At::Equaliser,
        Stage::Even => At::Compressor,
        Stage::Air => At::Air,
        Stage::Output => At::Out,
    }
}

/// An icon that is lit while its stage works.
#[derive(Clone)]
struct Mark(Rc<MarkInner>);

struct MarkInner {
    cx: Rc<Context>,
    node: NodeId,
    icon: Icon,
    lit: Cell<bool>,
    root: ContainerVisual,
    sprite: SpriteVisual,
}

impl Mark {
    fn new(cx: &Rc<Context>, tree: &mut Tree, icon: Icon) -> Result<Mark> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(GLYPH, GLYPH))),
            Props::default(),
        );
        let c = cx.ui.compositor();
        let mark = Mark(Rc::new(MarkInner {
            cx: Rc::clone(cx),
            node,
            icon,
            lit: Cell::new(false),
            root: c.CreateContainerVisual()?,
            sprite: c.CreateSpriteVisual()?,
        }));
        mark.paint()?;
        Ok(mark)
    }

    fn paint(&self) -> Result<()> {
        let me = &self.0;
        let colour = match me.lit.get() {
            true => me.cx.accent,
            false => me.cx.colour(TEXT_TERTIARY),
        };
        me.sprite.SetBrush(&me.cx.icon(me.icon, colour, GLYPH)?)
    }

    fn light(&self, on: bool) -> Result<()> {
        if self.0.lit.replace(on) == on {
            return Ok(());
        }
        self.paint()
    }
}

impl Widget for Mark {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        scene.show(tree, me.node, &me.root)?;
        me.sprite
            .SetSize(windows_numerics::Vector2 { X: GLYPH, Y: GLYPH })?;
        me.root.Children()?.InsertAtTop(&me.sprite)
    }

    fn place(&self, _tree: &Tree) -> Result<()> {
        Ok(())
    }
}

/// A module of the path. What it holds is read with its tile.
struct Module {
    stage: Stage,
    tile: Tile,
    mark: Mark,
    meter: LevelMeter,
    /// How far it turns the sound down, and which of [`TURNS`] it is.
    down: Option<(usize, LevelMeter)>,
}

/// What the tile holds says nothing of its own to assistive technology.
struct Quiet<W>(W);

impl<W: Widget> Widget for Quiet<W> {
    fn node(&self) -> NodeId {
        self.0.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.0.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.0.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        self.0.input(window, event)
    }

    fn access(&self, _: &mut Vec<Access>) {}
}

/// What there is to turn of a stage.
struct Bench {
    group: SettingGroup,
    lines: Vec<Line>,
}

struct Studio {
    cx: Rc<Context>,
    modules: Vec<Module>,
    benches: Vec<Bench>,
    /// Holds the chosen bench, and the curve over the equaliser's.
    holder: NodeId,
    tone: Rc<Equaliser>,
}

impl Studio {
    /// The chosen bench in the page, with the rows that have a place now.
    fn arrange(&self, k: &Kept) {
        let i = CHOSEN.get();
        let Some(bench) = self.benches.get(i) else {
            return;
        };
        let mut keep: Vec<bool> = bench.lines.iter().map(|l| l.counts(k)).collect();
        let mut nodes = vec![bench.group.node()];
        if Stage::ALL[i] == Stage::Equaliser {
            keep.extend(self.tone.counts(k));
            nodes.insert(0, self.tone.editor.node());
        }
        let (holder, group) = (self.holder, bench.group.clone());
        self.cx.change_tree(move |tree| {
            if tree.children(holder) != nodes {
                for old in tree.children(holder).to_vec() {
                    tree.detach(old);
                }
                for node in nodes {
                    tree.append(holder, node);
                }
            }
            if let Err(e) = group.show_only(tree, &keep) {
                log(&e);
            }
        });
    }

    fn choose(&self, i: usize) -> Result<()> {
        CHOSEN.set(i);
        for (at, m) in self.modules.iter().enumerate() {
            m.tile.set_chosen(at == i)?;
        }
        self.arrange(&kept());
        Ok(())
    }
}

impl Shows for Studio {
    fn show(&self, k: &Kept) -> Result<()> {
        for m in &self.modules {
            let works = m.stage.works(&k.sound);
            m.mark.light(works)?;
            let on = if works { tr("On") } else { tr("Off") };
            m.tile
                .set_description(&[on, tr(m.stage.words().1)].join(". "));
        }
        for bench in &self.benches {
            for line in &bench.lines {
                line.show(k)?;
            }
        }
        self.arrange(k);
        Ok(())
    }
}

impl Hears for Studio {
    fn hear(&self, now: &Now) -> Result<()> {
        for m in &self.modules {
            let needle = now.needles[after(m.stage) as usize];
            m.meter.set(share(needle.at), None, &said(needle.mark))?;
            if let Some((i, meter)) = &m.down {
                meter.set(now.downs[*i] / DOWN, None, "")?;
            }
        }
        Ok(())
    }
}

fn module(b: &mut Builder, stage: Stage) -> Result<Module> {
    let cx = Rc::clone(b.cx());
    let name = tr(stage.words().0);
    let tile = Tile::new(&cx, b.tree(), name, space::SCALE[1])?
        .rounded(radius::MD)
        .inset(b.tree(), INSET);
    let props = b.tree().props(tile.node());
    let wide = Props {
        min: Size::new(MODULE, props.min.h),
        max: Size::new(MODULE, props.max.h),
        ..props
    };
    b.tree().set_props(tile.node(), wide);
    let mark = Mark::new(&cx, b.tree(), stage.icon())?;
    let middle = Props {
        align: Some((Align::Center, Align::Center)),
        ..b.tree().props(mark.node())
    };
    b.tree().set_props(mark.node(), middle);
    let label = Value::new(&cx, b.tree(), name, Style::CAPTION, TEXT_SECONDARY)
        .centred()
        .unread();
    let meter = LevelMeter::new(&cx, b.tree(), name, THIN, &PARTS)?;
    // The others have its place empty: all are as high.
    let down = match TURNS.iter().position(|t| *t == after(stage)) {
        Some(i) => {
            let parts = [(0.0, Tone::Info)];
            let meter = LevelMeter::new(&cx, b.tree(), name, THIN, &parts)?.from_end();
            Some((i, meter))
        }
        None => None,
    };
    let under = match &down {
        Some((_, meter)) => meter.node(),
        None => b.tree().add(
            Kind::Stack(Stack::row()),
            Props::fixed(MODULE - 2.0 * INSET, THIN),
        ),
    };
    for node in [mark.node(), label.node(), meter.node(), under] {
        b.tree().append(tile.content(), node);
    }
    b.live(tile.clone());
    b.still(mark.clone());
    b.still(label);
    b.still(Quiet(meter.clone()));
    if let Some((_, meter)) = &down {
        b.still(Quiet(meter.clone()));
    }
    Ok(Module {
        stage,
        tile,
        mark,
        meter,
        down,
    })
}

/// The path and its bench, in `parent`.
pub(super) fn build(b: &mut Builder, parent: NodeId) -> Result<Vec<Found>> {
    let k = kept();
    let cx = Rc::clone(b.cx());
    let path = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).wrap(space::SCALE[2])),
        Props::default(),
    );
    b.tree().append(parent, path);
    let modules = Stage::ALL
        .into_iter()
        .map(|stage| {
            let m = module(b, stage)?;
            b.tree().append(path, m.tile.node());
            Ok(m)
        })
        .collect::<Result<Vec<_>>>()?;
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props::default(),
    );
    b.tree().append(parent, holder);

    let found = modules
        .iter()
        .map(|m| (m.stage.words().0, m.tile.node(), m.tile.node()))
        .collect();

    let tone = Equaliser::new(b)?;
    let benches = Stage::ALL
        .into_iter()
        .map(|stage| {
            let lines = lines(b, stage, true, &[], &k)?;
            let mut rows: Vec<_> = lines.iter().map(|l| l.row().clone()).collect();
            if stage == Stage::Equaliser {
                rows.extend(tone.rows.iter().cloned());
            }
            let group = SettingGroup::new(&cx, b.tree(), tr(stage.words().0), rows)?;
            b.live(group.clone());
            Ok(Bench { group, lines })
        })
        .collect::<Result<Vec<_>>>()?;
    let studio = Rc::new(Studio {
        cx,
        modules,
        benches,
        holder,
        tone: Rc::clone(&tone),
    });
    for (i, m) in studio.modules.iter().enumerate() {
        let weak = Rc::downgrade(&studio);
        m.tile.on_invoke(move || {
            if let Some(Err(e)) = weak.upgrade().map(|s| s.choose(i)) {
                log(&e);
            }
        });
    }
    studio.choose(CHOSEN.get())?;
    let weak = Rc::downgrade(&studio);
    tone.on_pick(move || {
        if let Some(studio) = weak.upgrade() {
            studio.arrange(&kept());
        }
    });
    hears(b, Rc::clone(&tone));
    follow(b, tone)?;
    hears(b, Rc::clone(&studio));
    follow(b, studio)?;
    Ok(found)
}
