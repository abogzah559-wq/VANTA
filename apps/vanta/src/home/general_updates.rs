//! General's "Updates" (`07` P8): where an update stands, with the one
//! thing to do about it; whether VANTA looks once a day; whether it takes
//! release candidates; and what is new, in a sheet, which also opens by
//! itself the first time the settings window shows after an update.
//!
//! The first three rows are one: the version and a button to look, a
//! download's bar, or the version that is ready with its buttons. Only the
//! one that holds shows.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use vanta_core::settings::{Settings, UpdateChannel};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Size, Stack, Tree};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::{Toggle, WeakToggle};
use vanta_ui::widgets::dialog::Sheet;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::progress::ProgressBar;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::window::{WeakWindow, Window};
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use super::updates::{self, Failure, Status};
use crate::i18n::{arabic, is_arabic, tr, trf};
use crate::news;
use crate::update_check::APP_VERSION;

/// The width of a download's bar.
const BAR: f32 = 200.0;

/// The rows that say where an update stands, and which holds.
const RESTS: usize = 0;
const COMES: usize = 1;
const READY: usize = 2;
/// The rows under them.
const OTHERS: usize = 3;
/// The last of them: this version's news.
const NEWS: usize = 5;

/// The section, while its window lasts (kept by the page).
struct Shown {
    cx: Rc<Context>,
    group: SettingGroup,
    look: Button,
    bar: ProgressBar,
    install: Button,
    news: Button,
    daily: WeakToggle,
    /// Which of the first rows shows.
    at: Cell<usize>,
}

/// The sheet, as it was built last.
struct Paper {
    sheet: Sheet,
    close: NodeId,
}

#[derive(Default)]
struct State {
    shown: Weak<Shown>,
    paper: Weak<Paper>,
    window: Option<WeakWindow>,
    /// The sheet is asked for: what of, and whether it stands already.
    open: Option<(About, bool)>,
    /// The user opened it: closed, the keyboard goes back to what they
    /// opened it with.
    asked: bool,
    /// The installer did not start.
    refused: bool,
    /// The keyboard was on the row that went: it goes to the next one's
    /// button.
    keyboard: bool,
}

/// Whose news the sheet tells.
#[derive(Clone, Copy, PartialEq, Eq)]
enum About {
    This,
    Next,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn stored() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

fn save(change: impl FnOnce(&mut Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("updates", &e);
    }
}

/// Turns the daily look on or off; the row's switch follows (About has
/// one of it too).
pub(super) fn turn_daily(on: bool) {
    save(|s| s.update_checks = on);
    if let Some(app) = super::App::running() {
        app.follow_updates();
    }
    let toggle = shown().and_then(|s| s.daily.upgrade());
    if let Some(Err(e)) = toggle.filter(|t| t.is_on() != on).map(|t| t.set_on(on)) {
        crate::log::error("updates", &e);
    }
}

fn shown() -> Option<Rc<Shown>> {
    STATE.with(|s| s.borrow().shown.upgrade())
}

/// Bytes as megabytes: "12.4".
fn megabytes(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

/// A download's line: how much came, of how much when that is said.
fn came(done: u64, total: u64) -> String {
    if total > 0 {
        trf("{} of {} MB", &[&megabytes(done), &megabytes(total)])
    } else {
        trf("{} MB", &[&megabytes(done)])
    }
}

/// The resting row's words: its title, its line and its button's.
fn rests(
    status: &Status,
    found: Option<&str>,
    checked: Option<String>,
) -> (String, String, &'static str) {
    let here = || format!("VANTA {APP_VERSION}");
    let never = || tr("Not checked yet").to_owned();
    match (status, found) {
        (Status::Looking, _) => (here(), tr("Checking for updates…").to_owned(), "Check now"),
        (Status::Failed(_), Some(v)) => (out(v), you_have(), "Try again"),
        // The note under it says what failed.
        (Status::Failed(_), None) => {
            let line = checked.map_or_else(never, |when| trf("Last checked: {}", &[&when]));
            (here(), line, "Try again")
        }
        (_, Some(v)) => (out(v), you_have(), "Download now"),
        (_, None) => {
            let line = match checked {
                None => never(),
                // As an alert's line on its page: what, then when.
                Some(when) => format!("{} · {when}", tr("You're up to date")),
            };
            (here(), line, "Check now")
        }
    }
}

fn out(version: &str) -> String {
    trf("VANTA {} is out", &[&version])
}

fn you_have() -> String {
    trf("You have {}.", &[&APP_VERSION])
}

/// What a failure says under the row.
fn note(status: &Status) -> Option<Note> {
    let Status::Failed(why) = status else {
        return None;
    };
    let text = match why {
        Failure::Look => "GitHub could not be reached. Check your connection.",
        Failure::Download => "The download stopped before its end.",
        Failure::Refused => "What came was not VANTA's own, so it was thrown away.",
    };
    Some(Note {
        level: Level::Danger,
        text: tr(text).to_owned(),
    })
}

/// Says what an update's state is now.
pub fn arrived() {
    let Some(s) = shown() else {
        return;
    };
    let status = updates::status();
    if let Err(e) = say(&s, &status) {
        crate::log::error("updates", &e);
    }
}

fn which(status: &Status) -> usize {
    match status {
        Status::Downloading { .. } => COMES,
        Status::Ready(_) => READY,
        _ => RESTS,
    }
}

fn say(s: &Rc<Shown>, status: &Status) -> Result<()> {
    let rows = s.group.rows();
    match status {
        Status::Downloading {
            version,
            done,
            total,
        } => {
            rows[COMES].set_text(
                &trf("Downloading VANTA {}", &[version]),
                Some(&came(*done, *total)),
            )?;
            s.bar
                .set_value((*total > 0).then(|| *done as f64 / *total as f64))?;
        }
        Status::Ready(r) => {
            rows[READY].set_text(&trf("VANTA {} is ready", &[&r.version]), Some(tr(INSTALL)))?;
        }
        _ => {
            let (title, line, button) = rests(
                status,
                updates::found().as_deref(),
                updates::checked().map(super::alerts::when),
            );
            rows[RESTS].set_text(&title, Some(&line))?;
            s.look.set_label(tr(button))?;
        }
    }
    let at = which(status);
    let note = note(status);
    let refused = STATE.with(|st| st.borrow().refused);
    let was = s.at.replace(at);
    if was == at && rows[RESTS].note() == note {
        return Ok(());
    }
    if was != at {
        leave(s, was);
        if let Some(settings) = super::App::running().and_then(|app| app.settings()) {
            settings.aim("Updates", "General", now(s));
        }
    }
    let me = Rc::clone(s);
    s.cx.change_tree(move |tree| {
        let rows = me.group.rows();
        let done = rows[RESTS]
            .set_note(tree, note, false)
            .and_then(|()| rows[READY].set_note(tree, refused.then(not_started), false))
            .and_then(|()| me.group.show_only(tree, &keep(at, rows.len())));
        if let Err(e) = done {
            crate::log::error("updates", &e);
        }
    });
    if was != at {
        let me = Rc::downgrade(s);
        s.cx.when_laid_out(move || {
            if let Some(me) = me.upgrade() {
                enter(&me);
            }
        });
    }
    Ok(())
}

fn keep(at: usize, rows: usize) -> Vec<bool> {
    (0..rows).map(|i| i >= OTHERS || i == at).collect()
}

fn not_started() -> Note {
    Note {
        level: Level::Danger,
        text: tr("The installer did not start. Try again.").to_owned(),
    }
}

/// The row `was` goes: whether the keyboard is on it.
fn leave(s: &Shown, was: usize) {
    let window = STATE.with(|st| st.borrow().window.as_ref().and_then(WeakWindow::upgrade));
    let on = window.and_then(|w| w.focused());
    let here = match was {
        RESTS => on == Some(s.look.node()),
        READY => on == Some(s.install.node()) || on == Some(s.news.node()),
        _ => STATE.with(|st| st.borrow().keyboard),
    };
    STATE.with(|st| st.borrow_mut().keyboard = here);
}

/// The one thing to do now.
fn now(s: &Shown) -> NodeId {
    if s.at.get() == READY {
        s.install.node()
    } else {
        s.look.node()
    }
}

/// Another row came: its button takes the keyboard its row had.
fn enter(s: &Shown) {
    if s.at.get() == COMES {
        return;
    }
    let to = now(s);
    let window = STATE.with(|st| {
        let mut st = st.borrow_mut();
        std::mem::take(&mut st.keyboard)
            .then(|| st.window.as_ref().and_then(WeakWindow::upgrade))
            .flatten()
    });
    if let Some(w) = window {
        w.focus(Some(to), None);
    }
}

/// Where what changed is told: the app's thread, through its tray's
/// window, or this UI's own (a page shown without the app, in a test).
fn post(cx: &Context) -> Option<Box<dyn Fn() + Send>> {
    if let Some(p) = super::App::running().and_then(|app| app.alerter()) {
        return Some(p);
    }
    let poster = cx.ui.poster().ok()?;
    Some(Box::new(move || {
        poster.post(arrived);
    }))
}

fn look_now() {
    if let Some(post) = shown().and_then(|s| post(&s.cx)) {
        updates::look_now(post);
    }
}

fn install_now() {
    let Some(poster) = shown().and_then(|s| s.cx.ui.poster().ok()) else {
        return;
    };
    STATE.with(|s| s.borrow_mut().refused = false);
    updates::install(move |failed| {
        poster.post(move || {
            STATE.with(|s| s.borrow_mut().refused = failed);
            let Some(s) = shown() else {
                return;
            };
            let me = Rc::clone(&s);
            s.cx.change_tree(move |tree| {
                let note = failed.then(not_started);
                if let Err(e) = me.group.rows()[READY].set_note(tree, note, false) {
                    crate::log::error("updates", &e);
                }
            });
        });
    });
}

/// What installing does.
const INSTALL: &str = "VANTA closes, updates itself and opens again.";

/// Builds the group into the General page, and the sheet when it is asked
/// for.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let s = stored();
    let status = updates::status();
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Updates"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);

    // Where an update stands: at rest, on its way, ready.
    let look = Button::new(&cx, b.tree(), tr("Check now"), Variant::Secondary)?
        .describe(tr("Asks GitHub for VANTA's newest version."));
    look.on_invoke(look_now);
    let rest = SettingRow::new(
        &cx,
        b.tree(),
        None,
        "",
        Some(""),
        Trailing::Control(look.node()),
    )?
    .told()
    .noted(b.tree(), None)?;
    let bar = ProgressBar::new(&cx, b.tree(), tr("Downloading"), None)?.width(b.tree(), BAR);
    let comes = SettingRow::new(
        &cx,
        b.tree(),
        None,
        "",
        Some(""),
        Trailing::Control(bar.node()),
    )?
    .told();
    let ends = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    let news_of = Button::new(&cx, b.tree(), tr("What's new"), Variant::Secondary)?;
    news_of.on_invoke(|| open(About::Next));
    let install =
        Button::new(&cx, b.tree(), tr("Install now"), Variant::Primary)?.describe(tr(INSTALL));
    install.on_invoke(install_now);
    b.tree().append(ends, news_of.node());
    b.tree().append(ends, install.node());
    let ready = SettingRow::new(&cx, b.tree(), None, "", Some(""), Trailing::Control(ends))?
        .told()
        .noted(b.tree(), None)?;

    let daily = Toggle::new(&cx, b.tree(), "")?.on(s.update_checks);
    daily.on_change(|on| {
        turn_daily(on);
        super::general_about::follow();
    });
    let (daily_node, weak_daily) = (daily.node(), daily.downgrade());
    let every = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Check for updates every day"),
        Some(tr(
            "Asks GitHub once a day, never while a game is in front.",
        )),
        Trailing::Toggle(daily),
    )?;
    let early =
        Toggle::new(&cx, b.tree(), "")?.on(s.update_channel == UpdateChannel::ReleaseCandidates);
    early.on_change(|on| {
        save(|s| {
            s.update_channel = if on {
                UpdateChannel::ReleaseCandidates
            } else {
                UpdateChannel::Stable
            };
        });
    });
    let early_node = early.node();
    let candidates = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Release candidates too"),
        Some(tr(
            "Release candidates come before a release, for testing it — they can have bugs. Counts from the next check.",
        )),
        Trailing::Toggle(early),
    )?
    .wrap(b.tree());
    let news_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("What's new"),
        Some(&trf("What VANTA {} brought.", &[&APP_VERSION])),
        Trailing::Chevron,
    )?;
    news_row.on_invoke(|| open(About::This));

    let mut spots = vec![
        ("Check for updates every day", every.node(), daily_node),
        ("Release candidates too", candidates.node(), early_node),
        ("What's new", news_row.node(), news_row.node()),
    ];
    let group = SettingGroup::new(
        &cx,
        b.tree(),
        tr("Updates"),
        vec![rest, comes, ready, every, candidates, news_row],
    )?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(look.clone());
    b.live(bar.clone());
    b.live(news_of.clone());
    b.live(install.clone());
    let section = Rc::new(Shown {
        cx: Rc::clone(&cx),
        group,
        look,
        bar,
        install,
        news: news_of,
        daily: weak_daily,
        at: Cell::new(which(&status)),
    });
    // The group, by its name: the one thing to do now has the keyboard.
    spots.push(("Updates", section.group.node(), now(&section)));
    STATE.with(|st| st.borrow_mut().shown = Rc::downgrade(&section));
    say(&section, &status)?;
    first(&section, b.tree(), &status)?;
    b.keep(section);

    for (name, row, control) in spots {
        index.add(
            name,
            arabic(name),
            ("General", arabic("General")),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    let asked = STATE.with(|st| st.borrow().open.map(|(about, _)| about));
    if let Some(about) = asked {
        paper(b, about)?;
    }
    Ok(())
}

/// The rows as they are when they are built: what [`say`] asks the tree
/// for later.
fn first(s: &Shown, tree: &mut Tree, status: &Status) -> Result<()> {
    let rows = s.group.rows();
    let refused = STATE.with(|st| st.borrow().refused);
    rows[RESTS].set_note(tree, note(status), false)?;
    rows[READY].set_note(tree, refused.then(not_started), false)?;
    s.group.show_only(tree, &keep(which(status), rows.len()))
}

/// Shows the sheet: the page is made again with it.
fn open(about: About) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = Some((about, false));
        s.asked = true;
    });
    rebuild();
}

/// The news of this version, the next time the settings window shows
/// (VANTA was updated).
pub fn tell_news() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.open = Some((About::This, false));
        s.asked = false;
    });
}

/// Whether the news waits for the settings window ([`tell_news`]).
pub fn tells() -> bool {
    STATE.with(|s| matches!(s.borrow().open, Some((About::This, false))))
}

fn rebuild() {
    let Some(ui) = shown().map(|s| Rc::clone(&s.cx.ui)) else {
        return;
    };
    let again = || {
        let Some(s) = super::App::running().and_then(|app| app.settings()) else {
            return;
        };
        s.again("General");
    };
    if let Err(e) = ui.after(std::time::Duration::ZERO, again) {
        crate::log::error("updates", &e);
    }
}

/// The sheet: what a version brings, and the way to all of it.
fn paper(b: &mut Builder, about: About) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let (version, items) = match (about, updates::status()) {
        (About::Next, Status::Ready(r)) => {
            let items = news::items(&r.notes, is_arabic());
            (r.version, items)
        }
        _ => (APP_VERSION.to_owned(), news::here(is_arabic())),
    };
    let name = trf("What's new in VANTA {}", &[&version]);
    let content = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props {
            flex: 1.0,
            align: Some((Align::Stretch, Align::Stretch)),
            ..Props::default()
        },
    );
    let head = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(content, head);
    let title = Label::new(&cx, b.tree(), name.clone(), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().set_props(title.node(), Props::flex(1.0));
    b.tree().append(head, title.node());
    b.still(title);
    let close = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    b.tree().append(head, close.node());

    let body = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    for item in items {
        let entry = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[1])),
            Props::default(),
        );
        b.tree().append(body, entry);
        if let Some(t) = item.title {
            let t = Label::new(&cx, b.tree(), t, Style::BODY_STRONG, TEXT_PRIMARY).heading();
            b.tree().append(entry, t.node());
            b.still(t);
        }
        if !item.text.is_empty() {
            let t = Label::new(&cx, b.tree(), item.text, Style::BODY, TEXT_SECONDARY);
            b.tree().append(entry, t.node());
            b.still(t);
        }
    }
    let scroll = ScrollView::new(&cx, b.tree(), body, &name)?;
    b.tree().set_props(scroll.node(), Props::flex(1.0));
    b.tree().append(content, scroll.node());

    let foot = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::End, Align::Start)),
            min: Size::new(0.0, 0.0),
            ..Props::default()
        },
    );
    b.tree().append(content, foot);
    let all = Button::new(
        &cx,
        b.tree(),
        tr("Every change on GitHub"),
        Variant::Secondary,
    )?;
    all.on_invoke(move || updates::open_page(&version));
    b.tree().append(foot, all.node());
    let sheet = Sheet::new(&cx, &b.layer().clone(), b.tree(), content, &name)?;
    b.floating(sheet.clone());
    let s = sheet.clone();
    close.on_invoke(move || {
        if let Err(e) = s.close() {
            crate::log::error("updates", &e);
        }
    });
    sheet.on_close(|| {
        // Read, or put away: this version's news does not open again.
        let about = STATE.with(|s| s.borrow_mut().open.take());
        if matches!(about, Some((About::This, _))) {
            updates::news_seen();
        }
    });
    let close_node = close.node();
    b.live(close);
    b.live(scroll);
    b.live(all);
    let paper = Rc::new(Paper {
        sheet,
        close: close_node,
    });
    STATE.with(|s| s.borrow_mut().paper = Rc::downgrade(&paper));
    b.keep(paper);
    Ok(())
}

/// The window was built: the sheet asked for opens, at once when it was
/// open.
pub fn wire(window: &Window) {
    // One the window was closed with was put away: it does not come back in
    // the next.
    let left = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let another = super::page_sheet::another(s.window.as_ref(), window);
        s.open.take_if(|(_, stood)| another && *stood)
    });
    if matches!(left, Some((About::This, _))) {
        updates::news_seen();
    }
    let (paper, stood) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.window = Some(window.downgrade());
        let stood = s
            .open
            .as_mut()
            .is_some_and(|(_, stood)| std::mem::replace(stood, true));
        (s.paper.upgrade(), stood)
    });
    let Some(p) = paper else {
        return;
    };
    let Some((about, asked)) = STATE.with(|s| {
        let s = s.borrow();
        s.open.map(|(about, _)| (about, s.asked))
    }) else {
        return;
    };
    // The window was built with it: what opened it is another node now, and
    // the sheet gives the keyboard back to what has it as it opens.
    if let Some(s) = shown().filter(|_| asked) {
        let from = match about {
            About::Next if s.at.get() == READY => s.news.node(),
            About::Next => now(&s),
            About::This => s.group.rows()[NEWS].node(),
        };
        window.focus(Some(from), None);
    }
    if stood {
        // The keyboard was in it.
        p.sheet.open_still(window, Some(p.close));
    } else {
        p.sheet.open(window, Some(p.close), false);
    }
}
