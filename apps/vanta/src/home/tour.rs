//! The first-run tour (`03` F5): four steps in a window of its own, the
//! first time VANTA is opened after it was installed. A look (the kits,
//! each drawn live, and VANTA's taskbar), the colours, the shortcuts worth
//! knowing, and where VANTA is from now on. Each choice is on at once and
//! saved as its page saves it; nothing here is a choice of the tour's own.
//! Finished or closed, it does not come again.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use vanta_core::files::Part;
use vanta_core::kit;
use vanta_core::settings::Settings;
use vanta_core::shortcut::{Action, Shortcut, PANIC};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{
    Align, Grid, GridCell, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Track, Tree,
};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::title_bar::HEIGHT;
use vanta_ui::tokens::{
    radius, space, Color, Theme, ACCENT_DEFAULT, ACCENT_PRESETS, TEXT_PRIMARY, TEXT_SECONDARY,
};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, Builder, View};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::frame::{Card, SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::titlebar::{TitleBar, Words};
use vanta_ui::widgets::wizard::{Wizard, WizardWords};
use vanta_ui::widgets::{Context, Drawing, Widget};
use vanta_ui::window::{Window, WindowOptions};
use windows::core::Result;
use windows::UI::Composition::ContainerVisual;

use super::bar_preview::Preview;
use super::general_look::{accent_of, segmented, swatch_of, ACCENTS, MODES};
use super::{appearance, keys, kits, parts, shortcuts, starts};
use crate::i18n::tr;

/// The window's client area, DIPs: the first step, the tallest, whole.
const WINDOW: (f32, f32) = (880.0, 640.0);
/// What a step shows is at least so high: the buttons under it stay where
/// they are from step to step.
const PANEL: f32 = 420.0;
/// The picture and what is chosen beside it (`02` §8: 56 to 44).
const HALVES: [Track; 2] = [Track::Flex(56.0), Track::Flex(44.0)];
/// The kits beside each other, next to the picture.
const ACROSS: usize = 2;
/// A kit's own small picture.
const SMALL: (f32, f32) = (64.0, 36.0);
/// The last step's words and switch, across, in the middle.
const LAST: f32 = 520.0;
/// The mark on the last step.
const MARK: f32 = 72.0;

/// The parts made again when a kit was put on: the desktop as it is now,
/// beside the kits and beside the colours.
const PICTURES: [usize; 2] = [0, 1];

/// The steps' names, in order.
const STEPS: [&str; 4] = ["Look", "Colours", "Shortcuts", "Ready"];

/// The shortcuts worth knowing from the first day.
const WORTH: [Action; 5] = [
    Action::Overlay,
    Action::CapturePanel,
    Action::SaveReplay,
    Action::Microphone,
    Action::Island,
];

struct Open {
    window: Window,
    view: View,
    made: Rc<Made>,
}

#[derive(Default)]
struct Made {
    step: Cell<usize>,
    tiles: RefCell<Vec<Tile>>,
    wizard: RefCell<Option<Wizard>>,
    /// Where the [`PICTURES`] go.
    pictures: Cell<[Option<NodeId>; 2]>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Open>>> = const { RefCell::new(None) };
    /// Tests: where its window opens (physical pixels), off every screen.
    static PLACE: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    /// Light or dark whatever the settings say (the design gate's pictures).
    static MODE: Cell<Option<Theme>> = const { Cell::new(None) };
}

fn current() -> Option<Rc<Open>> {
    OPEN.with(|o| o.borrow().clone())
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// Its window while it is open (tests).
pub fn window() -> Option<Window> {
    current().map(|o| o.window.clone())
}

/// What it shows to assistive technology (tests).
pub fn snapshot() -> Option<vanta_ui::access::Snapshot> {
    current()?.view.snapshot()
}

/// Its steps (tests).
pub fn wizard() -> Option<Wizard> {
    current()?.made.wizard.borrow().clone()
}

/// The kits' cards (tests).
pub fn tiles() -> Vec<Tile> {
    current().map_or_else(Vec::new, |o| o.made.tiles.borrow().clone())
}

/// Tests: its window opens here (physical pixels), off every screen.
pub fn place_at(at: Option<(i32, i32)>) {
    PLACE.set(at);
}

/// Opens it light or dark whatever the settings say, until `None`.
#[doc(hidden)]
pub fn picture_in(mode: Option<Theme>) {
    MODE.set(mode);
}

fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// Whether it is still to be shown.
pub fn is_due() -> bool {
    vanta_core::paths::data_dir().is_some() && saved().tour_due
}

/// Shows it, or brings it to the front.
pub fn open() -> Result<()> {
    let open = match current() {
        Some(open) => open,
        None => {
            let Some(ui) = super::ui_now()? else {
                return Ok(());
            };
            make(&ui)?
        }
    };
    open.window.show(true);
    open.window.take_foreground();
    Ok(())
}

/// Closes it for good: it was seen.
pub fn end() {
    if let Some(dir) = vanta_core::paths::data_dir() {
        let mut s = vanta_core::settings::load_settings(&dir);
        if std::mem::replace(&mut s.tour_due, false) {
            if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
                crate::log::error("the tour", &e);
            }
        }
    }
    close();
}

/// Closes it: nothing of it is left.
pub fn close() {
    let Some(open) = OPEN.with(|o| o.borrow_mut().take()) else {
        return;
    };
    open.made.tiles.borrow_mut().clear();
    open.made.wizard.borrow_mut().take();
    open.window.close();
    if let Some(app) = super::App::running() {
        app.gone();
    }
}

fn make(ui: &Rc<Ui>) -> Result<Rc<Open>> {
    let theme = MODE.get().unwrap_or_else(appearance::theme);
    let window = Window::new(
        ui,
        &WindowOptions {
            title: tr("Welcome to VANTA"),
            size: WINDOW,
            theme,
            title_bar: Some(HEIGHT),
            position: PLACE.get(),
            fixed: true,
            hidden: true,
            ..WindowOptions::default()
        },
    )?;
    let made = Rc::new(Made::default());
    let build: Build = {
        let made = Rc::clone(&made);
        Rc::new(move |b| build(b, &made))
    };
    let view = View::new(
        ui,
        &window,
        theme,
        super::direction(),
        super::menu::words(),
        build,
    )?;
    window.set_glass(ui, appearance::background())?;
    let later = Rc::clone(ui);
    window.on_close(move || {
        // After the message: its window goes in its turn.
        let _ = later.after(Duration::ZERO, end);
        false
    });
    let open = Rc::new(Open { window, view, made });
    OPEN.with(|o| *o.borrow_mut() = Some(Rc::clone(&open)));
    Ok(open)
}

/// The app's look, its language or its text is another (`always`: not
/// only light or dark): it is built again in it, on the same step.
pub(super) fn restyle(theme: Theme, always: bool) -> Result<()> {
    let Some(open) = current() else {
        return Ok(());
    };
    if !always && open.view.theme() == theme {
        return Ok(());
    }
    open.window.set_title(tr("Welcome to VANTA"))?;
    open.window
        .set_glass(open.view.ui(), appearance::background())?;
    open.view
        .restyle(theme, super::direction(), super::menu::words())
}

/// Runs `f` once what is being handled is done.
fn later(f: impl FnOnce() + 'static) {
    let Some(open) = current() else {
        return;
    };
    if let Err(e) = open.view.ui().after(Duration::ZERO, f) {
        crate::log::error("the tour", &e);
    }
}

fn build(b: &mut Builder, made: &Rc<Made>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let words = Words {
        title: tr("Welcome to VANTA"),
        minimize: tr("Minimise"),
        maximize: "",
        restore: "",
        close: tr("Close"),
    };
    let bar = TitleBar::fixed(&cx, b.tree(), &words)?;
    let (top, node) = (b.top(), bar.node());
    b.tree().append(top, node);
    bar.use_tips(b.tips())?;
    b.live(bar);
    b.page_under(HEIGHT);

    let gutter = space::PAGE_GUTTER;
    let pad = b.tree().add(
        Kind::Padding(Insets {
            start: gutter,
            top: space::SCALE[4],
            end: gutter,
            bottom: space::SCALE[6],
        }),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let names = STEPS.map(tr);
    let wizard = Wizard::new(
        &cx,
        b.tree(),
        &WizardWords {
            name: tr("Welcome to VANTA"),
            steps: &names,
            back: tr("Back"),
            next: tr("Next"),
            finish: tr("Open VANTA"),
        },
        made.step.get(),
    )?;
    b.tree().append(pad, wizard.node());
    for i in 0..STEPS.len() {
        let panel = wizard.content(i);
        let props = b.tree().props(panel);
        b.tree().set_props(
            panel,
            Props {
                min: Size::new(0.0, PANEL),
                ..props
            },
        );
    }
    let step = Rc::downgrade(made);
    wizard.on_step(move |i| {
        if let Some(made) = step.upgrade() {
            made.step.set(i);
        }
    });
    wizard.on_finish(|| {
        later(|| {
            // The settings first: the app has a window all along.
            if let Some(app) = super::App::running() {
                if let Err(e) = app.open_settings() {
                    crate::log::error("the tour", &e);
                }
            }
            end();
        });
    });
    let scroll = ScrollView::new(&cx, b.tree(), pad, tr("Welcome to VANTA"))?;
    let page = b.page();
    b.tree().append(page, scroll.node());
    b.live(scroll);
    b.live(wizard.clone());

    look(b, made, wizard.content(0))?;
    colours(b, made, wizard.content(1))?;
    worth_knowing(b, wizard.content(2))?;
    ready(b, wizard.content(3))?;
    *made.wizard.borrow_mut() = Some(wizard);
    Ok(())
}

/// The whole width of a panel.
fn wide() -> Props {
    Props {
        align: Some((Align::Stretch, Align::Start)),
        ..Props::default()
    }
}

/// What a step is about, in a sentence.
fn about(b: &mut Builder, at: NodeId, words: &str) {
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), words, Style::BODY, TEXT_SECONDARY);
    b.tree().set_props(label.node(), wide());
    b.tree().append(at, label.node());
    b.still(label);
}

/// `rows` as one group.
fn group(b: &mut Builder, at: NodeId, name: &str, rows: Vec<SettingRow>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let group = SettingGroup::new(&cx, b.tree(), name, rows)?;
    b.tree().set_props(group.node(), wide());
    b.tree().append(at, group.node());
    b.live(group);
    Ok(())
}

/// Two halves in `at`: the desktop as it is now, and what `made` puts in
/// the other.
fn halves(b: &mut Builder, made: &Rc<Made>, at: NodeId, which: usize) -> Result<NodeId> {
    let grid = b.tree().add(
        Kind::Grid(Grid::new(HALVES.to_vec()).gaps(space::CARD_GAP, space::CARD_GAP)),
        wide(),
    );
    b.tree().append(at, grid);
    let halves = [0, 1].map(|i| {
        let props = Props {
            cell: GridCell::at(0, i),
            ..wide()
        };
        let half = b
            .tree()
            .add(Kind::Stack(Stack::column().gap(space::SCALE[4])), props);
        b.tree().append(grid, half);
        half
    });
    let mut all = made.pictures.get();
    all[which] = Some(halves[0]);
    made.pictures.set(all);
    b.part(PICTURES[which], |b| picture(b, halves[0], which))?;
    Ok(halves[1])
}

/// The desktop as the settings make it now, in `at`; beside the kits with
/// the name of the one that is on.
fn picture(b: &mut Builder, at: NodeId, which: usize) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let s = saved();
    let column = b
        .tree()
        .add(Kind::Stack(Stack::column().gap(space::SCALE[1])), wide());
    b.tree().append(at, column);
    let on = kit::builtin().into_iter().find(|k| k.worn(&s));
    let name = on.as_ref().map_or(tr("Desktop preview"), |k| tr(&k.name));
    let stage = PreviewStage::new(&cx, b.tree(), name)?.rounded(radius::LG)?;
    b.tree().append(column, stage.node());
    let preview = Preview::card(&cx, &stage, s)?;
    b.still(stage);
    b.keep(Rc::new(preview));
    if let Some(k) = on.filter(|_| which == 0) {
        let room = b.tree().add(
            Kind::Stack(Stack::row()),
            Props::fixed(0.0, space::SCALE[1]),
        );
        b.tree().append(column, room);
        let name = Label::new(&cx, b.tree(), tr(&k.name), Style::BODY_STRONG, TEXT_PRIMARY);
        let about = Label::new(&cx, b.tree(), tr(&k.about), Style::CAPTION, TEXT_SECONDARY);
        for words in [name, about] {
            b.tree().set_props(words.node(), wide());
            b.tree().append(column, words.node());
            b.still(words);
        }
    }
    Ok(column)
}

/// The [`PICTURES`] again, after a choice.
fn pictures_again(open: &Open) {
    for (which, at) in open.made.pictures.get().into_iter().enumerate() {
        let Some(at) = at else {
            continue;
        };
        let made = open.view.part(PICTURES[which], |b| picture(b, at, which));
        if let Err(e) = made {
            crate::log::error("the tour", &e);
        }
    }
}

/// The kits, each with the desktop it makes, and VANTA's taskbar.
fn look(b: &mut Builder, made: &Rc<Made>, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    about(
        b,
        at,
        tr("Start from a look. It is on at once, and everything in it can be changed later."),
    );
    let half = halves(b, made, at, 0)?;
    let gap = space::SCALE[2];
    let grid = b.tree().add(
        Kind::Grid(Grid::new(vec![Track::Flex(1.0); ACROSS]).gaps(gap, gap)),
        wide(),
    );
    b.tree().append(half, grid);
    let s = saved();
    // Those that came with VANTA: a file's are chosen on their own page.
    let all = kit::builtin();
    let worn = all.iter().position(|k| k.worn(&s));
    let (mut tiles, mut previews) = (Vec::new(), Vec::new());
    for (i, k) in all.iter().enumerate() {
        let name = tr(&k.name);
        let tile = Tile::new(&cx, b.tree(), name, space::SCALE[2])?
            .rounded(radius::MD)
            .inset(b.tree(), space::SCALE[2])
            .describe(tr(&k.about));
        let props = b.tree().props(tile.node());
        b.tree().set_props(
            tile.node(),
            Props {
                cell: GridCell::at(i / ACROSS, i % ACROSS),
                align: Some((Align::Stretch, Align::Stretch)),
                ..props
            },
        );
        b.tree().append(grid, tile.node());
        b.live(tile.clone());
        let accent = k
            .accent
            .map_or(ACCENT_DEFAULT, |c| super::bar_parts::colour(c, 1.0));
        let kit_cx = Context::tinted(&cx.ui, cx.theme, cx.direction, cx.scale, accent)?;
        let line = b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::default(),
        );
        b.tree().append(tile.content(), line);
        let small = b
            .tree()
            .add(Kind::Stack(Stack::column()), Props::fixed(SMALL.0, SMALL.1));
        b.tree().append(line, small);
        let stage = PreviewStage::new(&kit_cx, b.tree(), name)?
            .rounded(radius::XS)?
            .filling(b.tree());
        b.tree().append(small, stage.node());
        previews.push(Preview::card(&kit_cx, &stage, k.put_on(&s))?);
        b.still(stage);
        let label = Label::new(&cx, b.tree(), name, Style::BODY_STRONG, TEXT_PRIMARY);
        let props = b.tree().props(label.node());
        b.tree()
            .set_props(label.node(), Props { flex: 1.0, ..props });
        b.tree().append(line, label.node());
        b.still(label);
        tile.set_chosen(worn == Some(i))?;
        tile.on_invoke(move || later(move || put_on(i)));
        tiles.push(tile);
    }
    b.keep(Rc::new(previews));
    *made.tiles.borrow_mut() = tiles;

    let bar = Toggle::new(&cx, b.tree(), "")?.on(s.vanta_bar);
    bar.on_change(|on| {
        later(move || {
            if let Some(app) = super::App::running() {
                if let Err(e) = app.set_bar(on) {
                    crate::log::error("the tour", &e);
                }
            }
        });
    });
    let row = SettingRow::new(
        &cx,
        b.tree(),
        Some(Icon::PanelTop),
        tr("VANTA bar"),
        Some(tr(
            "Takes the place of Windows' taskbar. You can change it back any time.",
        )),
        Trailing::Toggle(bar),
    )?;
    group(b, at, tr("VANTA bar"), vec![row])
}

/// Puts kit `i` on.
fn put_on(i: usize) {
    let Some(open) = current() else {
        return;
    };
    let Some(k) = kit::builtin().into_iter().nth(i) else {
        return;
    };
    let _ = kits::put_on(open.view.ui(), &k);
    // With an accent of its own everything was built again meanwhile.
    pictures_again(&open);
    let s = saved();
    let all = kit::builtin();
    for (tile, k) in open.made.tiles.borrow().iter().zip(&all) {
        if let Err(e) = tile.set_chosen(k.worn(&s)) {
            crate::log::error("the tour", &e);
        }
    }
}

/// Light or dark, and the accent: the window itself shows them, and the
/// desktop beside them.
fn colours(b: &mut Builder, made: &Rc<Made>, at: NodeId) -> Result<()> {
    about(
        b,
        at,
        tr("Light or dark, and a colour of your own. The picture follows."),
    );
    let cx = Rc::clone(b.cx());
    let s = saved();
    let mode = segmented(b, "Mode", &MODES, &s.appearance)?;
    mode.on_change(|i| {
        let choice = MODES[i.min(MODES.len() - 1)].0;
        later(move || appearance::set_theme(choice));
    });
    let half = halves(b, made, at, 1)?;
    choice(
        b,
        half,
        "Mode",
        "Automatic follows Windows' light or dark mode.",
        mode.node(),
    )?;
    let all: Vec<(Color, &str)> = ACCENT_PRESETS.into_iter().zip(ACCENTS.map(tr)).collect();
    let chosen = swatch_of(s.accent).filter(|_| !s.accent_from_wallpaper);
    let accent = ColorSwatchRow::new(&cx, b.tree(), tr("Accent colour"), &all, chosen)?;
    accent.on_change(|i| {
        later(move || {
            // A colour pressed is the one wanted, whatever the wallpaper's.
            appearance::set_from_wallpaper(false);
            appearance::set_accent(accent_of(i));
        });
    });
    choice(
        b,
        half,
        "Accent colour",
        "For switches, sliders and buttons.",
        accent.node(),
    )?;
    b.live(mode);
    b.live(accent);
    Ok(())
}

/// A card in half a panel: what is chosen, a sentence, the control under
/// them.
fn choice(b: &mut Builder, at: NodeId, name: &str, says: &str, control: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let card = Card::new(&cx, b.tree(), space::SCALE[1])?;
    b.tree().append(at, card.node());
    let title = Label::new(&cx, b.tree(), tr(name), Style::BODY_STRONG, TEXT_PRIMARY);
    let says = Label::new(&cx, b.tree(), tr(says), Style::CAPTION, TEXT_SECONDARY);
    b.still(card.clone());
    for words in [title, says] {
        b.tree().set_props(words.node(), wide());
        b.tree().append(card.content(), words.node());
        b.still(words);
    }
    let room = b.tree().add(
        Kind::Stack(Stack::row()),
        Props::fixed(0.0, space::SCALE[2]),
    );
    b.tree().append(card.content(), room);
    // As wide as its choices, not as the card.
    let props = b.tree().props(control);
    b.tree().set_props(
        control,
        Props {
            align: Some((Align::Start, Align::Start)),
            ..props
        },
    );
    b.tree().append(card.content(), control);
    Ok(())
}

/// The shortcuts as they are now, without those of a part that was left
/// out when VANTA was installed.
fn worth_knowing(b: &mut Builder, at: NodeId) -> Result<()> {
    about(
        b,
        at,
        tr("They work in every app and game, once what they are for is on. Change them on the Shortcuts page."),
    );
    let now = keys::now();
    let mut rows = Vec::new();
    let captures = parts::left_out(Part::Capture).is_none();
    let known = WORTH
        .iter()
        .filter(|a| captures || !matches!(a, Action::CapturePanel | Action::SaveReplay))
        .filter_map(|&a| now.get(a).map(|chord| (tr(keys::title(a)), chord)));
    let all: Vec<(&str, Shortcut)> = known.chain([(tr("VANTA's panic key"), PANIC)]).collect();
    for (name, chord) in all {
        let cx = Rc::clone(b.cx());
        let caps = shortcuts::caps(b, chord)?;
        let said = keys::caps(chord).join(" + ");
        rows.push(
            SettingRow::new(&cx, b.tree(), None, name, None, Trailing::Control(caps))?.fact(&said),
        );
    }
    group(b, at, tr("Shortcuts"), rows)
}

/// VANTA's mark. It says nothing: the window's name does.
struct Mark {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    drawing: RefCell<Option<Drawing>>,
}

impl Mark {
    fn new(cx: &Rc<Context>, tree: &mut Tree) -> Result<Mark> {
        let size = Kind::Leaf(Leaf::Fixed(Size::new(MARK, MARK)));
        Ok(Mark {
            cx: Rc::clone(cx),
            node: tree.add(size, Props::aligned(Align::Center, Align::Start)),
            root: cx.ui.compositor().CreateContainerVisual()?,
            drawing: RefCell::default(),
        })
    }
}

impl Widget for Mark {
    fn node(&self) -> NodeId {
        self.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        scene.show(tree, self.node, &self.root)?;
        let paint = super::menu::mark(self.cx.colour(TEXT_PRIMARY))?;
        let drawing = Drawing::new(&self.cx, &self.root, (MARK, MARK), paint)?;
        *self.drawing.borrow_mut() = Some(drawing);
        Ok(())
    }

    fn place(&self, _: &Tree) -> Result<()> {
        Ok(())
    }
}

/// Where VANTA is from now on.
fn ready(b: &mut Builder, at: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    // In the middle of the panel, as the installer's words are.
    let whole = b.tree().add(
        Kind::Overlay,
        Props {
            min: Size::new(0.0, PANEL),
            ..wide()
        },
    );
    b.tree().append(at, whole);
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        Props {
            min: Size::new(LAST, 0.0),
            max: Size::new(LAST, f32::INFINITY),
            ..Props::aligned(Align::Center, Align::Center)
        },
    );
    b.tree().append(whole, column);
    let mark = Mark::new(&cx, b.tree())?;
    b.tree().append(column, mark.node());
    b.still(mark);
    let title = Label::new(
        &cx,
        b.tree(),
        tr("You are set"),
        Style::DISPLAY,
        TEXT_PRIMARY,
    )
    .heading()
    .centred();
    let where_ = Label::new(
        &cx,
        b.tree(),
        tr("VANTA is beside the clock: click its icon to open it, right-click it for more."),
        Style::BODY,
        TEXT_SECONDARY,
    )
    .centred();
    for words in [title, where_] {
        b.tree().append(column, words.node());
        b.still(words);
    }
    let (row, _) = starts::row(b)?;
    group(b, column, starts::NAME, vec![row])
}
