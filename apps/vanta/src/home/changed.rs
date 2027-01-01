//! "What VANTA changed" on the General page (`03` F4.4, `07` P8): every
//! change the ledger holds (`01` §7) as a row with its Undo, the first few
//! and the rest behind "Show all" (as 0.1.0 showed them), and "Reset
//! everything" under them as a slide to confirm (`02` §5).
//!
//! The ledger is read, and a change undone, on a thread of their own (an
//! undo may wait on Windows' administrator prompt); what they find comes
//! back to the UI thread, which builds the settings window again with it
//! ([`on_rebuild`]). The list is read when a new settings window first
//! builds the page ([`fresh`]), again after each undo or reset, and when a
//! page is shown after the ledger's file changed ([`look`]).

use std::cell::RefCell;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::time::SystemTime;

use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::Ledger;
use vanta_core::tweaks::catalog;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::slide::SlideConfirm;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result as WinResult;

use super::extras::{self, Extra};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr, trf, trn};

/// The rows shown before "Show all"; a list one longer shows whole.
const FIRST: usize = 6;

/// What "Reset everything" does.
const RESET: &str = "Puts back every change above.";

/// What the list is (0.1.0's words).
const ABOUT: &str =
    "Every change VANTA made in Windows that is in place now. Undo one here, or all of them below.";

/// One change in the list: the ledger's source, and its name and kind as
/// its own page says them (English: translated when shown). A source the
/// app has no name for shows as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: String,
    pub name: Option<(&'static str, &'static str)>,
    /// The app whose look it is (an app's look, `07` P1.7).
    pub app: Option<String>,
}

impl Item {
    fn title(&self) -> String {
        #[cfg(windows)]
        if let Some(name) = super::health_startup::named(&self.source) {
            return trf("{} at startup", &[&name]);
        }
        match (&self.app, crate::app_apply::is_look(&self.source)) {
            (Some(app), Some(true)) => trf("Icon of {} for every user", &[app]),
            (Some(app), _) => trf("Icon of {}", &[app]),
            _ => self
                .name
                .map_or(self.source.as_str(), |(n, _)| tr(n))
                .to_owned(),
        }
    }

    fn kind(&self) -> Option<&'static str> {
        self.name.map(|(_, k)| tr(k))
    }
}

/// 0.1.0's looks, by the field it kept them under (`ledger::migrate`), as
/// its "What VANTA changed" named them.
const LOOKS: [(&str, &str); 14] = [
    ("align", "Taskbar alignment"),
    ("combine", "Taskbar buttons"),
    ("search", "Search on the taskbar"),
    ("taskView", "Task view button"),
    ("autoHide", "Hide the taskbar by itself"),
    ("smallIcons", "Small taskbar icons"),
    ("arrows", "Shortcut arrows"),
    ("iconNames", "Names under the icons"),
    ("desktopIcons", "Icons on the desktop"),
    ("darkApps", "Light or dark apps"),
    ("darkSystem", "Light or dark taskbar and Start"),
    ("transparency", "Transparency effects"),
    ("accentTitles", "Accent colour on title bars"),
    ("seconds", "Seconds on the clock"),
];

/// The name and kind of what `source` changed.
pub fn name(source: &str) -> Option<(&'static str, &'static str)> {
    if let Some(id) = source.strip_prefix("tweak:") {
        return catalog::find(id).map(|t| (t.title, "Tweak"));
    }
    if let Some(field) = source.strip_prefix("look:") {
        return LOOKS
            .iter()
            .find(|(f, _)| *f == field)
            .map(|&(_, title)| (title, "Look"));
    }
    if crate::app_apply::is_look(source).is_some() {
        return Some(("App icons", "Look"));
    }
    if source.starts_with("startup:") {
        return Some(("Startup", "Device health"));
    }
    match source {
        "accent" => Some(("Accent colour", "Look")),
        crate::elevated::TRIM => Some(("TRIM for SSDs", "Device health")),
        "app-icons" => Some(("App icons", "Look")),
        vanta_core::ledger::migrate::WALLPAPER => Some(("Desktop background", "Look")),
        vanta_core::ledger::migrate::TRAY_ICONS => Some(("Hidden tray icons", "Look")),
        super::desktop::QUALITY => Some(("Picture quality on the desktop", "Look")),
        vanta_shell::taskbar::SOURCE => Some(("VANTA bar", "Look")),
        vanta_shell::taskbar::ICONS => Some(("Every tray icon on the bar", "Look")),
        crate::microphone::SOURCE => Some((super::microphone_page::SWITCH, "Microphone")),
        vanta_shell::taskbar::FILLED => Some((Extra::HideFilled.title(), "Tweak")),
        _ => None,
    }
}

/// What the ledger in `dir` holds, a change a source, in the order they
/// were first made. Reads Windows the first time (0.1.0's records): call
/// it off the UI thread.
pub fn read(dir: &Path) -> Result<Vec<Item>, String> {
    let ledger = Ledger::open(dir, &Windows)?;
    let _com = crate::desktop_icons::Com::new();
    Ok(ledger
        .sources()
        .into_iter()
        .map(|source| Item {
            source: source.to_owned(),
            name: name(source),
            app: crate::app_apply::is_look(source).and_then(|_| {
                ledger
                    .entries()
                    .iter()
                    .filter(|e| e.source == source)
                    .find_map(|e| crate::app_apply::app_name(&e.target))
            }),
        })
        .collect())
}

/// What `job` takes back of apps' looks, read before it runs.
fn looks_in(dir: &Path, job: &Job) -> Vec<vanta_core::ledger::Target> {
    let Ok(ledger) = Ledger::open(dir, &Windows) else {
        return Vec::new();
    };
    ledger
        .entries()
        .iter()
        .filter(|e| crate::app_apply::is_look(&e.source).is_some())
        .filter(|e| match job {
            Job::Undo(source) => e.source == *source,
            Job::Reset => true,
            Job::Read => false,
        })
        .map(|e| e.target.clone())
        .collect()
}

/// The list as this run knows it.
#[derive(Default)]
struct State {
    /// What the ledger holds; none until read.
    list: Option<Result<Vec<Item>, String>>,
    /// The ledger's file as the list was read from it.
    file: Stamp,
    /// A read, an undo or the reset runs.
    busy: bool,
    /// Something else changed Windows meanwhile ([`elsewhere`]): read once
    /// more after it.
    old: bool,
    /// The last undo or reset did not put everything back.
    failed: bool,
    /// The whole list shows.
    all: bool,
    /// The Undo buttons as last built, in order.
    undos: Vec<NodeId>,
    /// The buttons in the list as last built: greyed while a job runs (as
    /// 0.1.0's), until the window is built again with what it found. The
    /// window keeps them.
    buttons: Weak<Vec<Button>>,
    /// Builds the window holding the list again, then focuses the Undo of
    /// a row (none: the focus stays).
    rebuild: Option<Rc<dyn Fn(Option<usize>)>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// What a thread is asked to do.
enum Job {
    Read,
    Undo(String),
    Reset,
}

/// A new settings window, before it builds its pages: the ledger is read
/// afresh, the list folded again.
pub fn fresh() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.list = None;
        s.failed = false;
        s.all = false;
    });
}

/// When the ledger's file was last written, and its length; none without
/// one.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(dir: &Path) -> Stamp {
    let file = std::fs::metadata(dir.join(vanta_core::ledger::FILE)).ok()?;
    Some((file.modified().ok()?, file.len()))
}

/// A page is shown, or the settings window again (a closed one is kept a
/// while with its pages): a list older than the ledger's file is read
/// again, whoever wrote there (the bar's thread, a drive's repair).
pub fn look() {
    let read = STATE.with(|s| {
        let s = s.borrow();
        s.list.is_some().then_some(s.file)
    });
    let now = vanta_core::paths::data_dir().map(|dir| stamp(&dir));
    if read.zip(now).is_some_and(|(read, now)| read != now) {
        elsewhere();
    }
}

/// Something else (a tweak, a startup switch, an icon) was changed or
/// taken back through the ledger: a list that was read is read again, and
/// shown as it was until then.
pub fn elsewhere() {
    let read = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.busy {
            s.old = true;
            return false;
        }
        s.list.is_some()
    });
    if let Some(ui) = Ui::current().filter(|_| read) {
        start(&Rc::downgrade(&ui), Job::Read, None);
    }
}

/// The settings window gives what builds it again with the list as it
/// is, then puts the focus on the Undo of row `focus` ([`undo_button`]).
pub fn on_rebuild(f: impl Fn(Option<usize>) + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

/// Row `i`'s Undo as last built, or the last one's when there are fewer.
pub fn undo_button(i: usize) -> Option<NodeId> {
    STATE.with(|s| {
        let undos = &s.borrow().undos;
        undos.get(i.min(undos.len().saturating_sub(1))).copied()
    })
}

/// Starts `job` on a thread; once done, the list is read again and the
/// window built again with it, the focus on the Undo of row `focus` (or
/// the last one, when there are fewer).
fn start(ui: &Weak<Ui>, job: Job, focus: Option<usize>) {
    if STATE.with(|s| s.borrow().busy) {
        return;
    }
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    // The VANTA bar's change undone is the bar off (and saved so): its
    // thread gives Windows' taskbar back.
    let bar = matches!(&job, Job::Reset)
        || matches!(&job, Job::Undo(source) if source == vanta_shell::taskbar::SOURCE);
    if bar && super::bar::on() {
        let off = super::App::running().map_or(Ok(()), |app| app.set_bar(false));
        if let Err(e) = off {
            crate::log::error("what VANTA changed", &e);
        }
    }
    // So are the icons put out for the bar: they stay behind its arrow.
    if matches!(&job, Job::Undo(source) if source == vanta_shell::taskbar::ICONS) {
        super::aesthetics::tray_behind_an_arrow(true);
    }
    // So is Windows' taskbar hidden for a full window: its option off.
    let filled = matches!(&job, Job::Undo(source) if source == vanta_shell::taskbar::FILLED);
    if filled || matches!(&job, Job::Reset) && extras::doing().hide_filled {
        extras::set(Extra::HideFilled, false);
    }
    // And the picture's full quality: with its option on, the next picture
    // would bring it back.
    if matches!(&job, Job::Reset)
        || matches!(&job, Job::Undo(source) if source == super::desktop::QUALITY)
    {
        let mut s = vanta_core::settings::load_settings(&dir);
        if s.wallpaper_full_quality {
            s.wallpaper_full_quality = false;
            if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
                super::toasts::unsaved("what VANTA changed", &e);
            }
        }
    }
    if matches!(&job, Job::Reset) {
        // The windows left see-through or on top, too.
        extras::restore_windows();
    }
    let buttons = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = true;
        s.buttons.upgrade()
    });
    for b in buttons.iter().flat_map(|all| all.iter()) {
        // A greyed button takes no input: the window's map is new with
        // the window built again.
        if let Err(e) = b.set_enabled(false) {
            crate::log::error("what VANTA changed", &e);
        }
    }
    let started = std::thread::Builder::new()
        .name("what VANTA changed".into())
        .spawn(move || {
            let ledger = vanta_core::ledger::lock();
            let looks = looks_in(&dir, &job);
            let failed = match job {
                Job::Read => Vec::new(),
                Job::Undo(source) => crate::elevated::undo(&dir, &source)
                    .err()
                    .map(|why| vec![format!("{source}: {why}")])
                    .unwrap_or_default(),
                Job::Reset => crate::elevated::reset(&dir),
            };
            crate::app_apply::taken_back(&dir, &looks);
            let list = read(&dir);
            let file = stamp(&dir);
            drop(ledger);
            poster.post(move || deliver(list, file, failed, focus));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("what VANTA changed", &e);
    }
}

/// A thread's findings reach the page.
fn deliver(
    list: Result<Vec<Item>, String>,
    file: Stamp,
    failed: Vec<String>,
    focus: Option<usize>,
) {
    for f in &failed {
        crate::log::error("not put back", f);
    }
    if let Err(e) = &list {
        crate::log::error("what VANTA changed", e);
    }
    let old = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = false;
        s.failed = !failed.is_empty();
        s.list = Some(list);
        s.file = file;
        std::mem::take(&mut s.old)
    });
    rebuild(focus);
    if old {
        elsewhere();
    }
}

/// The window holding the list built again, and the focus on the Undo of
/// row `focus`.
fn rebuild(focus: Option<usize>) {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f(focus);
    }
}

/// The window built again once the input it is handling is done.
fn rebuild_later(ui: &Weak<Ui>, focus: Option<usize>) {
    if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
        poster.post(move || rebuild(focus));
    }
}

/// Makes the section into the General page's `frame` (page `page`), under
/// a title as Overview's group is, and adds it to the palette's `index`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    index: &mut Index<Spot>,
) -> WinResult<()> {
    let (list, failed, all) = STATE.with(|s| {
        let s = s.borrow();
        (s.list.clone(), s.failed, s.all)
    });
    let cx = Rc::clone(b.cx());
    // Weak: the handlers live in the window, which the UI holds.
    let ui = Rc::downgrade(&cx.ui);
    if list.is_none() {
        start(&ui, Job::Read, None);
    }
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    // The title and what the list is, together.
    let head = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[1])),
        Props::default(),
    );
    b.tree().append(column, head);
    let title = Label::new(
        &cx,
        b.tree(),
        tr("What VANTA changed"),
        Style::TITLE,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(head, title.node());
    b.still(title);
    let about = Label::new(&cx, b.tree(), tr(ABOUT), Style::BODY, TEXT_SECONDARY);
    b.tree().append(head, about.node());
    b.still(about);
    if failed {
        let banner = Banner::new(
            &cx,
            b.tree(),
            Tone::Danger,
            tr("Some changes could not be put back. They are still listed below."),
            None,
        )?;
        b.tree().append(column, banner.node());
        b.still(banner);
    }

    let mut rows = Vec::new();
    let mut undos = Vec::new();
    // The buttons at the rows' ends, shown after the group (over it).
    let mut buttons = Vec::new();
    let mut first_undo = None;
    let items = match &list {
        None => {
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Reading…"),
                None,
                Trailing::Nothing,
            )?);
            Vec::new()
        }
        Some(Err(_)) => {
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("What VANTA changed could not be read."),
                None,
                Trailing::Nothing,
            )?);
            Vec::new()
        }
        Some(Ok(items)) if items.is_empty() => {
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                None,
                tr("Nothing: Windows is as VANTA found it"),
                None,
                Trailing::Nothing,
            )?);
            Vec::new()
        }
        Some(Ok(items)) => items.clone(),
    };
    let whole = all || items.len() <= FIRST + 1;
    let shown = if whole { items.len() } else { FIRST };
    for (i, item) in items.iter().take(shown).enumerate() {
        let undo =
            Button::new(&cx, b.tree(), tr("Undo"), Variant::Secondary)?.describe(&item.title());
        let source = item.source.clone();
        let ui = ui.clone();
        let run = move || start(&ui, Job::Undo(source.clone()), Some(i));
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            &item.title(),
            item.kind(),
            Trailing::Control(undo.node()),
        )?;
        undo.on_invoke(run.clone());
        row.on_invoke(run);
        undos.push(undo.node());
        first_undo.get_or_insert((row.node(), undo.node()));
        buttons.push(undo);
        rows.push(row);
    }
    if !whole {
        let rest = items.len() - shown;
        let more = trn("{} more changes", rest as u64, &[&rest]);
        // As the row says it.
        let show = Button::new(&cx, b.tree(), tr("Show all"), Variant::Secondary)?.describe(&more);
        let ui = ui.clone();
        let open = move || {
            STATE.with(|s| s.borrow_mut().all = true);
            rebuild_later(&ui, Some(shown));
        };
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            &more,
            None,
            Trailing::Control(show.node()),
        )?;
        show.on_invoke(open.clone());
        row.on_invoke(open);
        buttons.push(show);
        rows.push(row);
    }
    let first_row = rows.first().map(|r| r.node());
    let group = SettingGroup::new(&cx, b.tree(), tr("What VANTA changed"), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    let buttons = Rc::new(buttons);
    for button in buttons.iter() {
        b.live(button.clone());
    }
    b.keep(Rc::clone(&buttons) as Rc<dyn std::any::Any>);
    if let Some(row) = first_row {
        index.add(
            "What VANTA changed",
            arabic("What VANTA changed"),
            ("General", arabic("General")),
            Spot {
                page,
                row: first_undo.map_or(row, |(r, _)| r),
                scroll: Some(frame.scroll().clone()),
                control: first_undo.map(|(_, u)| u),
            },
        );
    }

    if !items.is_empty() {
        let slide = SlideConfirm::new(
            &cx,
            b.tree(),
            tr("Reset everything"),
            tr("Slide to reset"),
            tr("Confirmed"),
        )?
        .describe(tr(RESET));
        // The focus then on the first change not put back, if any.
        slide.on_confirm(move || start(&ui, Job::Reset, Some(0)));
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reset everything"),
            Some(tr(RESET)),
            Trailing::Control(slide.node()),
        )?;
        // A press on the row beside the slide is refused as a click on it
        // is (02 §7: the whole row is the pointer's target).
        let shaken = slide.clone();
        row.on_invoke(move || {
            if let Err(e) = shaken.refuse() {
                crate::log::error("what VANTA changed", &e);
            }
        });
        let (row_node, slide_node) = (row.node(), slide.node());
        let group = SettingGroup::new(&cx, b.tree(), tr("Reset everything"), vec![row])?;
        b.tree().append(column, group.node());
        b.live(group);
        b.live(slide);
        index.add(
            "Reset everything",
            arabic("Reset everything"),
            ("General", arabic("General")),
            Spot {
                page,
                row: row_node,
                scroll: Some(frame.scroll().clone()),
                control: Some(slide_node),
            },
        );
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.undos = undos;
        s.buttons = Rc::downgrade(&buttons);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_the_ledger_knows_has_a_name() {
        for t in catalog::all() {
            let source = vanta_core::ledger::tweak_source(t.id);
            assert_eq!(name(&source), Some((t.title, "Tweak")));
        }
        for (field, title) in LOOKS {
            assert_eq!(name(&format!("look:{field}")), Some((title, "Look")));
        }
        assert_eq!(name("accent"), Some(("Accent colour", "Look")));
        assert_eq!(name("app-icons"), Some(("App icons", "Look")));
        assert_eq!(
            name(crate::elevated::TRIM),
            Some(("TRIM for SSDs", "Device health"))
        );
        assert_eq!(
            name(vanta_core::ledger::migrate::TRAY_ICONS),
            Some(("Hidden tray icons", "Look"))
        );
        assert_eq!(
            name(vanta_shell::taskbar::FILLED),
            Some(("Taskbar hides for full windows", "Tweak"))
        );
        assert_eq!(name("look:nothing"), None);
        assert_eq!(name("something"), None);
    }

    #[test]
    fn an_apps_look_is_named_by_its_app() {
        let item = |source: &str| Item {
            source: source.to_owned(),
            name: name(source),
            app: Some("Notepad".to_owned()),
        };
        assert_eq!(
            name(r"app-icon:c:\windows\notepad.exe"),
            Some(("App icons", "Look"))
        );
        assert_eq!(
            item(r"app-icon:c:\windows\notepad.exe").title(),
            "Icon of Notepad"
        );
        assert_eq!(
            item(r"app-icon-shared:c:\windows\notepad.exe").title(),
            "Icon of Notepad for every user"
        );
        assert_eq!(item(r"app-icon:x").kind(), Some("Look"));
    }
}
