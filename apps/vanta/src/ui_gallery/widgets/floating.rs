//! The pages of what floats over the page (F1.9): Lists (selects, combo
//! boxes, a menu and a context menu) and Dialogs (a popover, two dialogs,
//! a side sheet and toasts). All of it opens in the page's layer.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::icon::Icon;
use vanta_ui::input::{By, Event, Interactive};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Rect, Stack, Tree};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::{Checkbox, Toggle};
use vanta_ui::widgets::dialog::{Dialog, Popover, Sheet};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::menu::{Item as MenuItem, Menu};
use vanta_ui::widgets::select::{ComboBox, Select};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::{Message, Toaster};
use vanta_ui::widgets::{Access, Checked, Pin, Widget};
use vanta_ui::Window;
use windows::core::Result;

use super::{held, side_by_side, Builder, Pinner, State};
use crate::i18n::tr;
use crate::ui_gallery::keep_last_sentence;

/// A combo box has no look of its own when pressed (its field's).
const COMBO_STATES: [State; 4] = [State::Rest, State::Hover, State::Focus, State::Disabled];

/// How often the toast's progress moves on, and by how much.
const STEP: Duration = Duration::from_millis(400);
const STEP_SHARE: f64 = 0.1;

/// Opens something floating: given the window, the frame of what opens
/// it and whether the keyboard did.
type Open = Box<dyn Fn(&Window, Rect, bool) -> Result<()>>;

/// A button that opens something floating where it is.
struct Opener {
    button: Rc<dyn Widget>,
    node: NodeId,
    frame: Cell<Rect>,
    open: Open,
}

impl Opener {
    fn new<W: Widget + 'static>(
        button: W,
        open: impl Fn(&Window, Rect, bool) -> Result<()> + 'static,
    ) -> Self {
        Self {
            node: button.node(),
            button: Rc::new(button),
            frame: Cell::new(Rect::default()),
            open: Box::new(open),
        }
    }
}

impl Widget for Opener {
    fn node(&self) -> NodeId {
        self.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.button.show(tree, scene)?;
        self.frame.set(tree.absolute(self.node));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.button.place(tree)?;
        self.frame.set(tree.absolute(self.node));
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.button.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let taken = self.button.input(window, event)?;
        match *event {
            Event::Invoke(n, by) if n == self.node => {
                (self.open)(window, self.frame.get(), by != By::Pointer)?;
                Ok(true)
            }
            _ => Ok(taken),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.button.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.button.pin(pin)
    }
}

/// A row with a context menu: the secondary button opens it at the
/// pointer, the menu key or Shift+F10 under the row.
struct ContextRow {
    row: SettingRow,
    menu: Menu,
    frame: Cell<Rect>,
}

impl Widget for ContextRow {
    fn node(&self) -> NodeId {
        self.row.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.row.show(tree, scene)?;
        self.frame.set(tree.absolute(self.row.node()));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.row.place(tree)?;
        self.frame.set(tree.absolute(self.row.node()));
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.row.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        if let Event::ContextMenu(Some(n), at) = *event {
            if n == self.row.node() {
                let place = match at {
                    Some(point) => Place::At(point),
                    None => Place::Below(self.frame.get()),
                };
                self.menu.open(window, place, at.is_none());
                return Ok(true);
            }
        }
        self.row.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.row.access(out);
    }
}

/// Where the overlay shows (a select's options).
pub(super) fn corners() -> Vec<String> {
    [
        tr("Top left"),
        tr("Top right"),
        tr("Bottom left"),
        tr("Bottom right"),
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Fonts a PC may have: names, never translated.
fn fonts() -> Vec<String> {
    [
        "Segoe UI Variable",
        "Segoe UI",
        "Arial",
        "Bahnschrift",
        "Calibri",
        "Cambria",
        "Candara",
        "Cascadia Code",
        "Consolas",
        "Constantia",
        "Corbel",
        "Georgia",
        "Noto Naskh Arabic",
        "Sitka",
        "Tahoma",
        "Thmanyah Sans",
        "Times New Roman",
        "Trebuchet MS",
        "Verdana",
    ]
    .map(str::to_owned)
    .to_vec()
}

fn select_of(b: &mut Builder, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let s = Select::new(b.cx, b.layer, b.tree, tr("Position"), &corners(), Some(1))?;
    s.set_enabled(state.enabled())?;
    held(s)
}

fn combo_of(b: &mut Builder, state: State) -> Result<(Rc<dyn Widget>, Option<Pinner>)> {
    let c = ComboBox::new(
        b.cx,
        b.layer,
        b.tree,
        tr("Font"),
        tr("Type or choose a font"),
        &fonts(),
    )?;
    c.name_button(tr("Show the fonts"));
    c.set_text("Segoe UI Variable")?;
    c.set_enabled(state.enabled())?;
    held(c)
}

/// The menu behind the "More" button: icons, keys, check items, a
/// submenu, separators and an item that is off.
fn more_menu(b: &mut Builder) -> Result<Menu> {
    let items = vec![
        MenuItem::action(1, tr("Copy the readings"))
            .icon(Icon::Copy)
            .keys("Ctrl+C"),
        MenuItem::action(2, tr("Pause the readings"))
            .icon(Icon::Pause)
            .keys("Ctrl+P"),
        MenuItem::separator(),
        MenuItem::check(3, tr("Show the overlay"), true).keys("Ctrl+Shift+O"),
        MenuItem::check(4, tr("Quiet hours"), false),
        MenuItem::turning(
            20,
            (Icon::Mic, tr("Mute the microphone")),
            (Icon::MicOff, tr("Unmute the microphone")),
            false,
        ),
        MenuItem::sub(
            tr("Readings"),
            vec![
                MenuItem::check(5, tr("Processor"), true),
                MenuItem::check(6, tr("Graphics card"), true),
                MenuItem::check(7, tr("Memory"), false),
                MenuItem::check(8, tr("Frame rate"), true),
            ],
        ),
        MenuItem::separator(),
        MenuItem::action(9, tr("Export a report")).disabled(),
    ];
    Menu::new(b.cx, b.layer, b.tree, tr("More"), items)
}

fn profile_menu(b: &mut Builder) -> Result<Menu> {
    let items = vec![
        MenuItem::action(10, tr("Start the game")).icon(Icon::Gamepad2),
        MenuItem::action(11, tr("Duplicate"))
            .icon(Icon::Copy)
            .keys("Ctrl+D"),
        MenuItem::action(12, tr("Rename")).keys("F2"),
        MenuItem::separator(),
        MenuItem::action(13, tr("Delete")).keys("Del"),
    ];
    Menu::new(b.cx, b.layer, b.tree, tr("Quiet evening"), items)
}

pub(super) fn lists(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    // The selects' and the combo boxes' cards as wide as their tables (a
    // card wider than its boxes leaves room after them); the menus take the
    // rest.
    let selects = b.card(row, tr("Select"), None, 0.0)?;
    b.table(selects, &[], &[""], None, |b, _, state| select_of(b, state))?;
    let combos = b.card(row, tr("Combo box"), None, 0.0)?;
    b.table_of(combos, &[], &[""], &COMBO_STATES, None, |b, _, state| {
        combo_of(b, state)
    })?;

    let menus = b.card(
        row,
        tr("Menus"),
        Some(tr(
            "The button opens a menu. The row has its own: right-click it or press the menu key.",
        )),
        1.0,
    )?;
    let menu = more_menu(b)?;
    let more = IconButton::new(b.cx, b.tree, Icon::Ellipsis, tr("More"), Variant::Secondary)?;
    let m = menu.clone();
    b.live(
        menus,
        Opener::new(more, move |window, frame, keyboard| {
            m.open(window, Place::Below(frame), keyboard);
            Ok(())
        }),
    );
    b.floating(menu);
    let menu = profile_menu(b)?;
    let profile = SettingRow::new(
        b.cx,
        b.tree,
        Some(Icon::Gamepad2),
        tr("Quiet evening"),
        Some(tr("Game profile")),
        Trailing::Chevron,
    )?;
    let node = profile.node();
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.tree.append(menus, node);
    let row_widget: Rc<dyn Widget> = Rc::new(ContextRow {
        row: profile,
        menu: menu.clone(),
        frame: Cell::new(Rect::default()),
    });
    b.nodes
        .items
        .push(super::Item::Widget(Rc::clone(&row_widget)));
    b.nodes.live.push(row_widget);
    b.floating(menu);

    let try_it = b.card(
        page,
        tr("Try it"),
        Some(tr("Type a letter to jump to an option. In the combo box, type to narrow the list; the arrow keys and Enter choose.")),
        0.0,
    )?;
    let line = b.row(try_it, space::SCALE[6]);
    let position = b.column(line, space::SCALE[1]);
    b.caption(position, tr("Position"));
    let select = Select::new(b.cx, b.layer, b.tree, tr("Position"), &corners(), Some(1))?;
    b.live(position, select);
    let font = b.column(line, space::SCALE[1]);
    b.caption(font, tr("Font"));
    let combo = ComboBox::new(
        b.cx,
        b.layer,
        b.tree,
        tr("Font"),
        tr("Type or choose a font"),
        &fonts(),
    )?;
    combo.name_button(tr("Show the fonts"));
    b.live(font, combo);
    Ok(())
}

/// What a popover or a sheet holds: a column whose widgets are shown
/// after it, so the builder makes it first and fills it after.
fn holder(b: &mut Builder, gap: f32) -> NodeId {
    b.tree.add(
        Kind::Stack(Stack::column().gap(gap).align(Align::Stretch)),
        Props::default(),
    )
}

pub(super) fn dialogs(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    popover(b, row)?;
    dialog(b, row)?;
    let row = side_by_side(b, page);
    sheet(b, row)?;
    toasts(b, row)
}

fn popover(b: &mut Builder, row: NodeId) -> Result<()> {
    let card = b.card(
        row,
        tr("Popover"),
        Some(tr(
            "Opens under its button and closes when you click elsewhere or press Escape.",
        )),
        1.0,
    )?;
    let content = holder(b, space::SCALE[3]);
    let popover = Popover::new(b.cx, b.layer, b.tree, content, tr("Fans"))?;
    b.floating(popover.clone());
    b.label(content, tr("Fans"), Style::BODY_STRONG, TEXT_PRIMARY);
    b.caption(
        content,
        tr("The fans follow the hottest part: now the graphics card, at 74°C."),
    );
    let quiet = Toggle::new(b.cx, b.tree, tr("Quiet fans"))?;
    let focus = quiet.node();
    b.live(content, quiet);
    let button = Button::new(b.cx, b.tree, tr("Fans"), Variant::Secondary)?;
    b.live(
        card,
        Opener::new(button, move |window, frame, keyboard| {
            popover.open(window, frame, Some(focus), keyboard);
            Ok(())
        }),
    );
    Ok(())
}

fn dialog(b: &mut Builder, row: NodeId) -> Result<()> {
    let card = b.card(
        row,
        tr("Dialogs"),
        Some(tr(
            "Over a dimmed page, until one of its buttons is chosen.",
        )),
        1.0,
    )?;
    let line = b.row(card, space::SCALE[2]);
    let restore = Dialog::new(
        b.cx,
        b.layer,
        b.tree,
        tr("Restore the default settings?"),
        tr("Every setting goes back to how it was when VANTA was installed. You can change them again at any time."),
        &[
            (tr("Cancel"), Variant::Secondary),
            (tr("Restore"), Variant::Primary),
        ],
    )?;
    b.floating(restore.clone());
    let button = Button::new(b.cx, b.tree, tr("Restore defaults"), Variant::Secondary)?;
    b.live(
        line,
        Opener::new(button, move |window, _, keyboard| {
            restore.open(window, keyboard)
        }),
    );
    let delete = Dialog::new(
        b.cx,
        b.layer,
        b.tree,
        tr("Delete the “Quiet evening” profile?"),
        &keep_last_sentence(tr(
            "The game will run with the same fans and power as every other game. This can't be undone.",
        )),
        &[
            (tr("Cancel"), Variant::Secondary),
            (tr("Hold to delete"), Variant::Danger),
        ],
    )?;
    b.floating(delete.clone());
    let button = Button::new(b.cx, b.tree, tr("Delete profile"), Variant::Danger)?;
    b.live(
        line,
        Opener::new(button, move |window, _, keyboard| {
            delete.open(window, keyboard)
        }),
    );
    // One that holds a list to tick between its text and its buttons.
    let ticks = b.tree.add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    for (name, on) in [
        (tr("Record the microphone"), true),
        (tr("Show the pointer"), true),
        (tr("Show the keys pressed"), false),
    ] {
        let tick =
            Checkbox::new(b.cx, b.tree, name)?.checked(if on { Checked::On } else { Checked::Off });
        b.live(ticks, tick);
    }
    let choose = Dialog::new(
        b.cx,
        b.layer,
        b.tree,
        tr("Recording options"),
        tr("Tick what goes into the clip."),
        &[
            (tr("Cancel"), Variant::Secondary),
            (tr("Save"), Variant::Primary),
        ],
    )?
    .holding(b.tree, ticks);
    b.floating(choose.clone());
    let line = b.row(card, space::SCALE[2]);
    let button = Button::new(
        b.cx,
        b.tree,
        tr("Choose what to record"),
        Variant::Secondary,
    )?;
    b.live(
        line,
        Opener::new(button, move |window, _, keyboard| {
            choose.open(window, keyboard)
        }),
    );
    Ok(())
}

fn sheet(b: &mut Builder, row: NodeId) -> Result<()> {
    let card = b.card(
        row,
        tr("Side sheet"),
        Some(tr(
            "Slides in from the side with more options, over a dimmed page.",
        )),
        1.0,
    )?;
    let content = holder(b, space::SCALE[3]);
    let sheet = Sheet::new(b.cx, b.layer, b.tree, content, tr("Recording options"))?;
    b.floating(sheet.clone());
    b.label(content, tr("Recording options"), Style::TITLE, TEXT_PRIMARY);
    // Settings' rows: each option's name first, what it does under it, and
    // its switch at the end.
    let mut rows = Vec::new();
    for (name, about, on) in [
        (
            tr("Record the microphone"),
            tr("Your voice goes into the clip"),
            true,
        ),
        (
            tr("Show the pointer"),
            tr("The pointer shows in the clip"),
            true,
        ),
        (
            tr("Show the keys pressed"),
            tr("The keys you press show in a corner"),
            false,
        ),
    ] {
        let t = Toggle::new(b.cx, b.tree, "")?.on(on);
        rows.push(SettingRow::new(
            b.cx,
            b.tree,
            None,
            name,
            Some(about),
            Trailing::Toggle(t),
        )?);
    }
    let first = rows.first().map(SettingRow::node);
    let group = SettingGroup::new(b.cx, b.tree, tr("Recording options"), rows)?;
    b.live(content, group);
    let button = Button::new(b.cx, b.tree, tr("Options"), Variant::Secondary)?;
    b.live(
        card,
        Opener::new(button, move |window, _, keyboard| {
            sheet.open(window, first, keyboard);
            Ok(())
        }),
    );
    Ok(())
}

fn toasts(b: &mut Builder, row: NodeId) -> Result<()> {
    let card = b.card(
        row,
        tr("Toasts"),
        Some(tr(
            "They gather in a corner and leave on their own, or when dragged aside.",
        )),
        1.0,
    )?;
    let toaster = Toaster::new(b.cx, b.layer, b.tree)?;
    b.floating(toaster.clone());
    let line = b.row(card, space::SCALE[2]);
    let t = toaster.clone();
    let button = Button::new(b.cx, b.tree, tr("Saved"), Variant::Secondary)?;
    b.live(
        line,
        Opener::new(button, move |_, _, _| {
            t.push(
                Message::new(
                    Icon::CircleCheck,
                    tr("Clip saved"),
                    tr("Find it in Videos."),
                )
                .tone(Tone::Ok)
                .action(tr("Open")),
            );
            Ok(())
        }),
    );
    let t = toaster.clone();
    let ui = Rc::clone(&b.cx.ui);
    let button = Button::new(b.cx, b.tree, tr("Exporting"), Variant::Secondary)?;
    b.live(
        line,
        Opener::new(button, move |_, _, _| {
            let id = t.push(
                Message::new(
                    Icon::Info,
                    tr("Exporting the report"),
                    tr("Collecting the logs of the last day."),
                )
                .tone(Tone::Info)
                .progress(0.0),
            );
            advance(Rc::clone(&ui), t.clone(), id, 0.0);
            Ok(())
        }),
    );
    let t = toaster;
    let button = Button::new(b.cx, b.tree, tr("Critical"), Variant::Secondary)?;
    b.live(
        line,
        Opener::new(button, move |_, _, _| {
            t.push(
                Message::new(
                    Icon::CircleExclamationPoint,
                    tr("The fan service stopped"),
                    tr("VANTA can start it again."),
                )
                .action(tr("Start it"))
                .critical(),
            );
            Ok(())
        }),
    );
    Ok(())
}

/// Moves toast `id`'s progress on until it is full, then dismisses it.
fn advance(ui: Rc<vanta_ui::Ui>, toaster: Toaster, id: u64, share: f64) {
    if !toaster.showing().contains(&id) {
        return;
    }
    if share >= 1.0 {
        let _ = toaster.dismiss(id);
        return;
    }
    let next = (share + STEP_SHARE).min(1.0);
    let later = Rc::clone(&ui);
    let _ = ui.after(STEP, move || {
        let _ = toaster.set_progress(id, next);
        advance(later, toaster, id, next);
    });
}
