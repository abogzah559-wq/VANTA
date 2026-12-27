//! "Suggest for all apps" (`07` P1.8, 0.1.0's): a shape of the icon
//! library is picked for every app whose icon can change
//! ([`crate::icon_suggest`]: its own mark by its name, then its product's,
//! its publisher's, a drawing for its kind), and the matches are laid out in
//! a sheet to go through, the surest first, each with how sure it is. The
//! sure ones are ticked, unless the app has a look of its own. Nothing
//! changes until "Use {} shapes"; the shapes then go on in one batch, and
//! one Undo takes the whole batch back.
//!
//! The picking asks nothing of the library; the shapes picked are then
//! asked for together, one request per collection, and kept on this PC.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style as Type;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Checkbox;
use vanta_ui::widgets::dialog::Sheet;
use vanta_ui::widgets::frame::{EmptyState, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::progress::ProgressBar;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::{Checked, Widget};
use vanta_ui::window::Window;
use vanta_ui::Ui;
use windows::core::Result;

use crate::app_choice::{self, Choice, Choices, Shape, Source, Styled};
use crate::app_list::App;
use crate::i18n::{tr, trn};
use crate::icon_art::Canvas;
use crate::icon_suggest::{self, About, How};
use crate::iconify::{self, Failed};

/// A row's picture, DIP (the list's).
const PICTURE: f32 = 32.0;

/// How sure each way of finding a shape is, in words (0.1.0's).
fn how_words(how: How) -> &'static str {
    match how {
        How::Name => "The app's own mark",
        How::Close => "A close match",
        How::Part => "Matches part of its name",
        How::Maker => "Its publisher's mark",
        How::Kind => "A shape for its kind",
    }
}

/// A shape found for an app.
struct Row {
    app: App,
    styled: Styled,
    picture: Rc<Pixels>,
    how: How,
    /// The user wants it.
    on: bool,
    /// The app wears a look of its own.
    own: bool,
}

/// The sheet's state while it is open.
struct Suggest {
    /// Apps looked up, of how many.
    done: usize,
    total: usize,
    finished: bool,
    /// The library could not be reached and nothing was found.
    failed: bool,
    rows: Vec<Row>,
    /// Tells the lookup to stop (the sheet was closed).
    stop: Arc<AtomicBool>,
    /// Which lookup this is: what an older one posts is dropped.
    run: u64,
    /// Shown once already: it is built in place, not slid in.
    opened: bool,
    ui: Weak<Ui>,
}

/// The last batch put on: each app, what it wore before and what it was
/// given.
struct Batch {
    before: Vec<(App, Option<Choice>, Choice)>,
}

struct Shown {
    sheet: Sheet,
    close: NodeId,
    progress: Option<(ProgressBar, Value)>,
    take: Button,
    scroll: ScrollView,
}

thread_local! {
    static STATE: RefCell<Option<Suggest>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
    static UNDO: RefCell<Option<Batch>> = const { RefCell::new(None) };
    static RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn shown() -> Option<Rc<Shown>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// What the app starts and what its program says of itself.
fn about(app: &App) -> About {
    let (maker, product) = app
        .program
        .as_deref()
        .map(crate::app_names::maker_and_product)
        .unwrap_or_default();
    About {
        name: app.name.clone(),
        product,
        maker,
        kind: icon_suggest::kind_of(app.program.as_deref(), app.launch.as_deref()),
    }
}

/// The shapes with these ids: those kept on this PC, the others asked for
/// together, one request per collection. What could not be had is left
/// out; whether any request failed.
fn shapes(ids: &[String], halt: &AtomicBool) -> (HashMap<String, String>, bool) {
    let mut have = HashMap::new();
    let mut missing = Vec::new();
    for id in ids {
        match iconify::kept_svg(id) {
            Some(svg) => {
                have.insert(id.clone(), svg);
            }
            None => missing.push(id.clone()),
        }
    }
    let mut failed = false;
    for (prefix, names) in crate::icon_loader::by_collection(&missing) {
        if halt.load(Ordering::Relaxed) {
            break;
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        match iconify::svgs(&prefix, &names) {
            Ok(came) => have.extend(came),
            Err(Failed::Offline | Failed::Unreadable) => failed = true,
        }
    }
    (have, failed)
}

/// A shape found, as the lookup posts it.
struct Found {
    at: usize,
    styled: Styled,
    picture: Pixels,
    how: How,
}

/// Picks and draws a shape for each app (`side` pixels), off the UI
/// thread; the surest first, each kind in the apps' own order.
fn look_up(
    apps: &[(App, Option<Canvas>)],
    side: u32,
    halt: &AtomicBool,
    step: &dyn Fn(),
) -> (Vec<Found>, bool) {
    let mut picks = Vec::new();
    {
        let index = crate::icon_index::bundled();
        let names = icon_suggest::Names::new(&index);
        for (at, (app, _)) in apps.iter().enumerate() {
            if halt.load(Ordering::Relaxed) {
                return (Vec::new(), false);
            }
            if let Some(pick) = icon_suggest::pick(&names, &about(app)) {
                picks.push((at, pick));
            }
            step();
        }
    }
    picks.sort_by_key(|(_, pick)| pick.how);
    let mut ids: Vec<String> = picks.iter().map(|(_, p)| p.hit.id.clone()).collect();
    ids.sort();
    ids.dedup();
    let (have, failed) = shapes(&ids, halt);
    let mut found = Vec::new();
    for (at, pick) in picks {
        let Some(svg) = have.get(&pick.hit.id) else {
            continue;
        };
        let palette = pick.hit.palette;
        let Some(drawn) = app_choice::shape(svg, palette, super::apps_editor::READ) else {
            continue;
        };
        let styled = Styled {
            source: Source::Library(Shape {
                id: pick.hit.id.clone(),
                palette,
                credit: pick.hit.credit.clone().map(Box::new),
            }),
            style: super::apps_editor::first_shape_style(apps[at].1.as_ref(), palette),
            ..Styled::default()
        };
        let Some(glyph) = app_choice::glyph(&styled, None, Some(&drawn)) else {
            continue;
        };
        let c = app_choice::draw(&glyph, &styled, side);
        found.push(Found {
            at,
            styled,
            picture: Pixels {
                width: c.width,
                height: c.height,
                bgra: c.to_bgra8_premultiplied(),
            },
            how: pick.how,
        });
    }
    let failed = failed && found.is_empty();
    (found, failed)
}

/// Opens the sheet over the Apps page of `ui` (`scale` DIP to pixels)
/// and starts looking.
fn open(ui: &Weak<Ui>, scale: f32) {
    let Some(strong) = ui.upgrade() else {
        return;
    };
    let Ok(poster) = strong.poster() else {
        return;
    };
    let apps = super::apps::listed();
    let kept = super::apps_editor::data()
        .map(|d| Choices::load(&d))
        .unwrap_or_default();
    let own: Vec<bool> = apps
        .iter()
        .map(|(a, _)| kept.get(&a.id).is_some())
        .collect();
    // The shape each app wears from the library, if any: it is not
    // offered again.
    let worn: Vec<Option<String>> = apps
        .iter()
        .map(|(a, _)| match kept.get(&a.id) {
            Some(Choice::Styled(s)) => match &s.source {
                Source::Library(shape) => Some(shape.id.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let run = RUNS.with(|r| {
        r.set(r.get() + 1);
        r.get()
    });
    let stop = Arc::new(AtomicBool::new(false));
    let side = (PICTURE * scale).round() as u32;
    STATE.with(|s| {
        *s.borrow_mut() = Some(Suggest {
            done: 0,
            total: apps.len(),
            finished: false,
            failed: false,
            rows: Vec::new(),
            stop: Arc::clone(&stop),
            run,
            opened: false,
            ui: ui.clone(),
        });
    });
    OWN.with(|o| *o.borrow_mut() = own);
    LISTED.with(|l| *l.borrow_mut() = apps.iter().map(|(a, _)| a.clone()).collect());
    let work: Vec<(App, Option<Canvas>)> = apps
        .into_iter()
        .map(|(app, icon)| {
            let own =
                icon.and_then(|p| Canvas::from_bgra8_premultiplied(p.width, p.height, &p.bgra));
            (app, own)
        })
        .collect();
    let started = std::thread::Builder::new()
        .name("vanta-icon-suggest".into())
        .spawn(move || {
            // A program's properties are read with COM.
            let _com = crate::desktop_icons::Com::new();
            let step = {
                let poster = poster.clone();
                move || {
                    poster.post(move || stepped(run));
                }
            };
            let (mut found, failed) = look_up(&work, side, &stop, &step);
            found.retain(|f| {
                let Source::Library(shape) = &f.styled.source else {
                    return true;
                };
                worn.get(f.at).and_then(Option::as_ref) != Some(&shape.id)
            });
            poster.post(move || finished(run, found, failed));
        });
    if let Err(e) = started {
        crate::log::error("suggest", &e);
        STATE.with(|s| *s.borrow_mut() = None);
        return;
    }
    super::apps::rebuild();
}

thread_local! {
    /// Whether each app looked up has a look of its own, by its place in
    /// the list.
    static OWN: RefCell<Vec<bool>> = RefCell::default();
    /// The apps looked up, in the list's order.
    static LISTED: RefCell<Vec<App>> = RefCell::default();
}

/// One more app looked up.
fn stepped(run: u64) {
    let now = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut().filter(|s| s.run == run)?;
        s.done += 1;
        Some((s.done, s.total))
    });
    let (Some((done, total)), Some(shown)) = (now, shown()) else {
        return;
    };
    if let Some((bar, words)) = &shown.progress {
        let _ = bar.set_value(Some(done as f64 / total.max(1) as f64));
        let _ = words.set_text(&looking(done, total));
    }
}

fn looking(done: usize, total: usize) -> String {
    trn("Looking: {} of {} apps", total as u64, &[&done, &total])
}

/// The lookup ended: the shapes found are listed.
fn finished(run: u64, found: Vec<Found>, failed: bool) {
    let apps = LISTED.with(|l| std::mem::take(&mut *l.borrow_mut()));
    let own = OWN.with(|o| std::mem::take(&mut *o.borrow_mut()));
    let took = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let s = s.as_mut().filter(|s| s.run == run)?;
        s.finished = true;
        s.failed = failed;
        s.done = s.total;
        s.rows = found
            .into_iter()
            .filter_map(|f| {
                let app = apps.get(f.at)?.clone();
                let own = own.get(f.at).copied().unwrap_or(false);
                Some(Row {
                    app,
                    styled: f.styled,
                    picture: Rc::new(f.picture),
                    // The less sure ones, and any app with a look of its
                    // own, wait for the user to tick them.
                    on: f.how.sure() && !own,
                    how: f.how,
                    own,
                })
            })
            .collect();
        Some(())
    });
    if took.is_some() {
        super::apps::rebuild();
    }
}

/// The row of the Apps page that opens the sheet, and takes the last
/// batch back while it can (`07` P1.8), at the end of `column`.
pub(super) fn row(b: &mut Builder) -> Result<SettingRow> {
    let cx = Rc::clone(b.cx());
    let ui = Rc::downgrade(&cx.ui);
    let batch = UNDO.with(|u| u.borrow().as_ref().map(|b| b.before.len()));
    let caption = match batch {
        Some(n) => trn("{} apps were given a suggested shape.", n as u64, &[&n]),
        None => tr("Let VANTA find a shape for each app by its name. You go through them before anything changes.").to_owned(),
    };
    let buttons = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    if batch.is_some() {
        let undo = Button::new(&cx, b.tree(), tr("Undo"), Variant::Secondary)?.describe(&caption);
        // Not while the batch is still going on.
        undo.set_enabled(!super::apps_editor::busy())?;
        b.tree().append(buttons, undo.node());
        let ui = ui.clone();
        undo.on_invoke(move || undo_batch(&ui));
        b.live(undo);
    }
    let suggest = Button::new(
        &cx,
        b.tree(),
        tr("Suggest for all apps"),
        Variant::Secondary,
    )?
    .describe(&caption);
    b.tree().append(buttons, suggest.node());
    let scale = cx.scale;
    suggest.on_invoke(move || open(&ui, scale));
    let busy = super::apps_editor::busy() || STATE.with(|s| s.borrow().is_some());
    suggest.set_enabled(!busy)?;
    b.live(suggest);
    SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Suggestions"),
        Some(&caption),
        Trailing::Control(buttons),
    )
}

/// The last batch is no longer the one to undo: the apps were changed
/// all together since (an icon pack, Restore all originals).
pub(super) fn forget_batch() {
    UNDO.with(|u| *u.borrow_mut() = None);
}

/// The sheet, while it is open.
pub(super) fn build(b: &mut Builder) -> Result<()> {
    let Some((done, total, finished, failed)) = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| (s.done, s.total, s.finished, s.failed))
    }) else {
        SHOWN.with(|s| *s.borrow_mut() = Weak::new());
        return Ok(());
    };
    let cx = Rc::clone(b.cx());
    let content = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            flex: 1.0,
            align: Some((Align::Stretch, Align::Stretch)),
            ..Props::default()
        },
    );
    // Its name and the way out.
    let head = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    b.tree().append(content, head);
    let title = Label::new(&cx, b.tree(), tr("Suggestions"), Type::TITLE, TEXT_PRIMARY).heading();
    b.tree().set_props(
        title.node(),
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(head, title.node());
    b.still(title);
    let close = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
    b.tree().append(head, close.node());

    // How far it is, then what it found.
    let mut progress = None;
    let rows = STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map(|s| {
                s.rows
                    .iter()
                    .map(|r| {
                        (
                            r.app.name.clone(),
                            Rc::clone(&r.picture),
                            r.how,
                            r.on,
                            r.own,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    let mut empty = None;
    if finished && rows.is_empty() {
        // Nothing to go through: what happened, and one way on (`02`'s
        // EmptyState).
        let (icon, text, action) = if failed && !iconify::on() {
            (
                Icon::GlobeOff,
                "The icon library is turned off, so VANTA does not look for shapes.",
                "Turn it on",
            )
        } else if failed {
            (
                Icon::GlobeOff,
                "The icon library can't be reached right now. Try again when you are online.",
                "Try again",
            )
        } else {
            (
                Icon::Search,
                "No shape in the library matches your apps' names. You can still search for each app yourself.",
                "Close",
            )
        };
        let state = EmptyState::new(&cx, b.tree(), icon, tr(text), tr(action))?;
        // In the middle of the room the list would have.
        let room = b.tree().add(Kind::Overlay, Props::flex(1.0));
        b.tree().set_props(
            state.node(),
            Props {
                align: Some((Align::Center, Align::Center)),
                ..Props::default()
            },
        );
        b.tree().append(room, state.node());
        b.tree().append(content, room);
        b.live(state.clone());
        empty = Some((state, failed));
    } else if finished {
        let note = Label::new(
            &cx,
            b.tree(),
            tr("A shape was found for these apps. The surer ones are ticked; tick or untick any. The other apps keep their icons."),
            Type::BODY,
            TEXT_SECONDARY,
        );
        b.tree().append(content, note.node());
        b.still(note);
    } else {
        let line = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[2])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(content, line);
        // The bar says how far it is; the words are not read out at each
        // app.
        let words = Value::new(
            &cx,
            b.tree(),
            looking(done, total),
            Type::CAPTION,
            TEXT_SECONDARY,
        );
        b.tree().append(line, words.node());
        let bar = ProgressBar::new(
            &cx,
            b.tree(),
            tr("Looking for shapes"),
            Some(done as f64 / total.max(1) as f64),
        )?;
        b.tree().set_props(
            bar.node(),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(line, bar.node());
        b.live(words.clone());
        b.live(bar.clone());
        progress = Some((bar, words));
    }

    // The shapes found, the surest first.
    let body = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    let scroll = ScrollView::new(&cx, b.tree(), body, tr("Suggestions"))?;
    b.tree().set_props(
        scroll.node(),
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    if empty.is_none() {
        b.tree().append(content, scroll.node());
    }
    // In two groups: the sure ones, ticked, and the others (`07` P1.8).
    let section = |how: How| {
        if how.sure() {
            "Sure matches"
        } else {
            "Less sure"
        }
    };
    let mut sections: Vec<(&'static str, Vec<SettingRow>)> = Vec::new();
    for (i, (name, picture, how, on, own)) in rows.into_iter().enumerate() {
        let lead = Picture::new(&cx, b.tree(), PICTURE);
        lead.set_pixels(Some(picture))?;
        let caption = if own {
            format!(
                "{} · {}",
                tr(how_words(how)),
                tr("It has a look of its own")
            )
        } else {
            tr(how_words(how)).to_owned()
        };
        let tick = Checkbox::new(&cx, b.tree(), "")?
            .named(&name)
            .describe(&caption)
            .checked(if on { Checked::On } else { Checked::Off });
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            &name,
            Some(&caption),
            Trailing::Control(tick.node()),
        )?
        .lead(b.tree(), &lead);
        tick.on_change(move |c| ticked(i, c == Checked::On));
        let t = tick.clone();
        row.on_invoke(move || {
            let _ = t.toggle();
        });
        b.still(lead);
        b.live(tick);
        let title = section(how);
        match sections.iter_mut().find(|(t, _)| *t == title) {
            Some((_, cards)) => cards.push(row),
            None => sections.push((title, vec![row])),
        }
    }
    for (title, cards) in sections {
        let heading =
            Label::new(&cx, b.tree(), tr(title), Type::BODY_STRONG, TEXT_PRIMARY).heading();
        b.tree().append(body, heading.node());
        b.still(heading);
        let group = SettingGroup::new(&cx, b.tree(), tr(title), cards)?;
        b.tree().append(body, group.node());
        b.live(group);
    }

    // Use them, or not.
    let foot = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::End, Align::Start)),
            ..Props::default()
        },
    );
    // Nothing to use: the empty state's action is the way on.
    if empty.is_none() {
        b.tree().append(content, foot);
    }
    let cancel = Button::new(&cx, b.tree(), tr("Cancel"), Variant::Secondary)?;
    b.tree().append(foot, cancel.node());
    let wanted = wanted();
    let take = Button::new(&cx, b.tree(), &take_words(wanted), Variant::Primary)?;
    take.set_enabled(wanted > 0)?;
    b.tree().append(foot, take.node());

    let layer = b.layer().clone();
    let sheet = Sheet::new(&cx, &layer, b.tree(), content, tr("Suggestions"))?;
    b.floating(sheet.clone());
    let s = sheet.clone();
    cancel.on_invoke(move || {
        let _ = s.close();
    });
    let s = sheet.clone();
    close.on_invoke(move || {
        let _ = s.close();
    });
    let empty_shown = empty.is_some();
    if let Some((state, failed)) = empty {
        let s = sheet.clone();
        let ui = Rc::downgrade(&cx.ui);
        let scale = cx.scale;
        state.action().on_invoke(move || {
            if failed {
                iconify::turn(true);
                super::general_about::follow();
                // Asked again, from the start.
                STATE.with(|st| {
                    if let Some(g) = st.borrow_mut().take() {
                        g.stop.store(true, Ordering::Relaxed);
                    }
                });
                open(&ui, scale);
            } else {
                let _ = s.close();
            }
        });
    }
    let s = sheet.clone();
    take.on_invoke(move || {
        use_them();
        let _ = s.close();
    });
    sheet.on_close(closed);
    let close_node = close.node();
    b.live(close);
    if !empty_shown {
        b.live(cancel);
        b.live(take.clone());
        b.live(scroll.clone());
    }
    let shown = Rc::new(Shown {
        sheet,
        close: close_node,
        progress,
        take,
        scroll,
    });
    b.keep(Rc::clone(&shown) as Rc<dyn std::any::Any>);
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    Ok(())
}

fn take_words(n: usize) -> String {
    if n == 0 {
        return tr("Nothing ticked").to_owned();
    }
    trn("Use {} ticked shapes", n as u64, &[&n])
}

/// The shapes ticked.
fn wanted() -> usize {
    STATE.with(|s| {
        s.borrow()
            .as_ref()
            .map_or(0, |s| s.rows.iter().filter(|r| r.on).count())
    })
}

/// Row `i` was ticked or not.
fn ticked(i: usize, on: bool) {
    STATE.with(|s| {
        if let Some(row) = s.borrow_mut().as_mut().and_then(|s| s.rows.get_mut(i)) {
            row.on = on;
        }
    });
    if let Some(s) = shown() {
        let n = wanted();
        let _ = s.take.set_label(&take_words(n));
        let _ = s.take.set_enabled(n > 0);
    }
}

/// The window was built: the sheet opens in it, at once when it was open.
pub(super) fn wire(window: &Window) {
    let Some(s) = shown() else {
        return;
    };
    let opened = STATE.with(|st| {
        st.borrow_mut()
            .as_mut()
            .map(|st| std::mem::replace(&mut st.opened, true))
    });
    if opened == Some(true) {
        s.sheet.open_still(window, None);
    } else {
        s.sheet.open(window, Some(s.close), false);
    }
}

/// The sheet went away: the lookup stops.
fn closed() {
    let gone = STATE.with(|s| s.borrow_mut().take());
    SHOWN.with(|s| *s.borrow_mut() = Weak::new());
    if let Some(g) = gone {
        g.stop.store(true, Ordering::Relaxed);
    }
    super::apps::rebuild();
}

/// The shapes ticked go on their apps, kept as their choices, in one
/// batch; what each wore before is kept for Undo.
fn use_them() {
    let Some((ui, chosen)) = STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref()?;
        let chosen: Vec<(App, Choice)> = s
            .rows
            .iter()
            .filter(|r| r.on)
            .map(|r| (r.app.clone(), Choice::Styled(r.styled.clone())))
            .collect();
        Some((s.ui.clone(), chosen))
    }) else {
        return;
    };
    let Some(data) = super::apps_editor::data() else {
        return;
    };
    if chosen.is_empty() {
        return;
    }
    let mut all = Choices::load(&data);
    let before: Vec<(App, Option<Choice>, Choice)> = chosen
        .iter()
        .map(|(a, c)| (a.clone(), all.0.get(&a.id).cloned(), c.clone()))
        .collect();
    for (app, choice) in &chosen {
        all.0.insert(app.id.clone(), choice.clone());
    }
    if let Err(e) = all.save(&data) {
        crate::log::error("suggest", &e);
        return;
    }
    UNDO.with(|u| *u.borrow_mut() = Some(Batch { before }));
    super::apps_editor::put_on_all(
        &ui,
        chosen
            .into_iter()
            .map(|(a, c)| (a, Some(c), None))
            .collect(),
    );
}

/// The last batch is taken back: each app wears what it did before.
fn undo_batch(ui: &Weak<Ui>) {
    let Some(batch) = UNDO.with(|u| u.borrow_mut().take()) else {
        return;
    };
    let Some(data) = super::apps_editor::data() else {
        return;
    };
    let mut all = Choices::load(&data);
    // An app changed since keeps what it was given since.
    let back: Vec<(App, Option<Choice>)> = batch
        .before
        .into_iter()
        .filter(|(app, _, given)| all.get(&app.id) == Some(given))
        .map(|(app, was, _)| (app, was))
        .collect();
    for (app, was) in &back {
        match was {
            Some(c) => {
                all.0.insert(app.id.clone(), c.clone());
            }
            None => {
                all.0.remove(&app.id);
            }
        }
    }
    if let Err(e) = all.save(&data) {
        crate::log::error("suggest", &e);
        return;
    }
    if back.is_empty() {
        super::apps::rebuild();
        return;
    }
    super::apps_editor::put_on_all(
        ui,
        back.into_iter().map(|(a, was)| (a, was, None)).collect(),
    );
}

/// A new settings window: no sheet, nothing to undo.
pub fn fresh() {
    if let Some(g) = STATE.with(|s| s.borrow_mut().take()) {
        g.stop.store(true, Ordering::Relaxed);
    }
    UNDO.with(|u| *u.borrow_mut() = None);
}

/// The suggestions listed (tests): each app's name, its shape, how sure,
/// whether it is ticked; `None` while looking.
pub fn listed() -> Option<Vec<(String, String, &'static str, bool)>> {
    STATE.with(|s| {
        let s = s.borrow();
        let s = s.as_ref().filter(|s| s.finished)?;
        Some(
            s.rows
                .iter()
                .map(|r| {
                    let id = match &r.styled.source {
                        Source::Library(shape) => shape.id.clone(),
                        _ => String::new(),
                    };
                    (r.app.name.clone(), id, how_words(r.how), r.on)
                })
                .collect(),
        )
    })
}

/// The list's scroll, while the sheet is shown (tests).
pub fn scroll() -> Option<ScrollView> {
    shown().map(|s| s.scroll.clone())
}

/// Whether the sheet is open (tests).
pub fn open_now() -> bool {
    STATE.with(|s| s.borrow().is_some())
}
