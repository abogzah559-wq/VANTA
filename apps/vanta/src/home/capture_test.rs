//! "Test recording" (`05` C8): ten seconds of the screen VANTA's window is
//! on, as the settings have a recording, and what they came to: the frame
//! rate there was, who encoded it, what was dropped, and how far sound and
//! picture are apart. The recording is deleted again at once.
//!
//! What a test came to stays until the next one, or until VANTA's window is
//! closed.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_capture::codec::Codec;
use vanta_capture::protocol::{Options, Tested, TEST_SECS};
use vanta_capture::source::Source;
use vanta_capture::win::screens;
use vanta_ui::layout::{NodeId, Props, Size};
use vanta_ui::text::Style;
use vanta_ui::tokens::TEXT_PRIMARY;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::label::Value;
use vanta_ui::widgets::progress::{Spin, Spinner};
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::capture_page::{codec_words, has, saved, Spots};
use super::weather_pop::isolated;
use super::{capture_host, capture_page};
use crate::i18n::{tr, trf, trn};
use crate::recorder::State as Recorder;
use crate::recorder_host::{self, NoTest};

/// Sound and picture this far apart are not told from together (`05`,
/// done when), milliseconds.
const TOGETHER: f32 = 20.0;
/// While it runs, something moves on the screen: the spinner beside it.
const SPINNER: f32 = 20.0;

/// How far it is.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Test {
    #[default]
    Never,
    Runs,
    Done(Tested),
    Failed(NoTest),
}

/// Tests: what a recorder would say.
pub type Fake = fn(&Options) -> std::result::Result<Tested, NoTest>;

thread_local! {
    static TEST: RefCell<Test> = const { RefCell::new(Test::Never) };
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
    static FAKE: RefCell<Option<Fake>> = const { RefCell::new(None) };
}

/// Tests: no recorder is started.
pub fn use_fake(fake: Option<Fake>) {
    FAKE.with(|f| *f.borrow_mut() = fake);
    set(Test::Never);
}

/// The page shows `test`.
pub fn set(test: Test) {
    TEST.with(|t| *t.borrow_mut() = test);
    follow();
}

fn test() -> Test {
    TEST.with(|t| t.borrow().clone())
}

/// The rows, and what they say.
struct Controls {
    cx: Rc<Context>,
    group: SettingGroup,
    row: SettingRow,
    button: Button,
    spinner: Spinner,
    /// Its frame rate, its encoder, what was dropped, how far apart sound
    /// and picture are.
    facts: [(SettingRow, Value); 4],
}

/// The facts' names, in the order of [`said`].
const FACTS: [&str; 4] = [
    "Frames a second",
    "Encoder",
    "Dropped frames",
    "Sound and picture",
];

/// A fact: what is at its row's end, and what that means.
type Fact = (String, String);

/// What a test says; nothing of the sound when none is recorded.
fn said(t: &Tested) -> [Option<Fact>; 4] {
    let (made, video) = (&t.made, &t.video);
    let rate = format!("{:.1}", video.fps.min(made.fps as f32));
    let encoder = if made.software {
        "The processor made it."
    } else {
        "The graphics card made it."
    };
    let dropped = match video.missed {
        0 => tr("Every one was in time.").to_owned(),
        n => trn(
            "{} came too late. A lower preset, resolution or frame rate helps.",
            n.into(),
            &[&n],
        ),
    };
    let apart = t.off.map(|off| {
        let off = off.abs();
        let says = if off <= TOGETHER {
            "This far apart they sound together."
        } else {
            "They may not sound together."
        };
        let far = trf("{} ms", &[&format!("{off:.0}")]);
        (isolated(&far), tr(says).to_owned())
    });
    [
        Some((
            isolated(&rate),
            trf("{} were asked for.", &[&isolated(&made.fps.to_string())]),
        )),
        Some((codec_words(made.codec).0.to_owned(), tr(encoder).to_owned())),
        Some((isolated(&video.missed.to_string()), dropped)),
        apart,
    ]
}

/// A recording runs, or is about to: another would get in its way.
fn busy() -> bool {
    let status = recorder_host::status();
    matches!(status.state, Recorder::Recording | Recorder::Held) || status.counts.is_some()
}

impl Controls {
    fn show(&self) -> Result<()> {
        let test = test();
        let runs = test == Test::Runs;
        let busy = !runs && busy();
        let says = match &test {
            Test::Runs => tr("Recording. Leave this window open.").to_owned(),
            _ if busy => tr("Not while you record.").to_owned(),
            Test::Failed(NoTest::Drive) => {
                tr("The drive is full or too slow, so there was nothing to test.").to_owned()
            }
            Test::Failed(NoTest::Failed(_)) => tr("It didn't work. The log says why.").to_owned(),
            Test::Never | Test::Done(_) => trn(
                "{} seconds of this screen, to see how your PC does. It isn't kept.",
                TEST_SECS.into(),
                &[&TEST_SECS],
            ),
        };
        self.row.set_text(tr("Test recording"), Some(&says))?;
        self.button.set_enabled(!runs && !busy)?;
        if runs {
            self.spinner.start()?;
        } else {
            self.spinner.stop()?;
        }
        let facts = match &test {
            Test::Done(t) => said(t),
            _ => [None, None, None, None],
        };
        let mut shown = vec![true];
        for ((row, value), (fact, name)) in self.facts.iter().zip(facts.iter().zip(FACTS)) {
            shown.push(fact.is_some());
            if let Some((is, means)) = fact {
                value.set_text(is)?;
                row.set_fact(is);
                row.set_text(tr(name), Some(means))?;
            }
        }
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &shown) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

/// The rows follow the recorder, and the test.
pub(super) fn follow() {
    if let Some(Err(e)) = SHOWN.with(|s| s.borrow().upgrade()).map(|c| c.show()) {
        crate::log::error("capture page", &e);
    }
}

/// The card, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let label = trn("Record {} seconds", TEST_SECS.into(), &[&TEST_SECS]);
    let button = Button::new(&cx, b.tree(), &label, Variant::Secondary)?;
    button.on_invoke({
        let ui = Rc::downgrade(&cx.ui);
        move || {
            if let Some(ui) = ui.upgrade() {
                begin(&ui);
            }
        }
    });
    let name = tr("Recording. Leave this window open.");
    let spinner = Spinner::new(&cx, b.tree(), name, Spin::Arcs, SPINNER)?;
    let row = spots.row(b, "Test recording", button.node())?;
    let row = row.beside(b.tree(), spinner.node());
    // Room for any of them: a value is laid out once, before it is known.
    let ms = trf("{} ms", &[&"0000"]);
    let widest = Codec::ALL
        .map(|c| cx.measure(codec_words(c).0, Style::BODY_STRONG))
        .into_iter()
        .fold(cx.measure(&ms, Style::BODY_STRONG), f32::max)
        .ceil();
    let mut facts = Vec::new();
    for name in FACTS {
        let value = Value::new(&cx, b.tree(), "", Style::BODY_STRONG, TEXT_PRIMARY)
            .unread()
            .at_end();
        let props = b.tree().props(value.node());
        b.tree().set_props(
            value.node(),
            Props {
                min: Size::new(widest, 0.0),
                max: Size::new(widest, props.max.h),
                ..props
            },
        );
        let row = spots.fact(b, name, value.node())?;
        facts.push((row, value));
    }
    let mut rows = vec![row.clone()];
    rows.extend(facts.iter().map(|(row, _)| row.clone()));
    let group = SettingGroup::new(&cx, b.tree(), tr("Test recording"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(button.clone());
    b.still(spinner.clone());
    for (_, value) in &facts {
        b.still(value.clone());
    }
    let Ok(facts) = facts.try_into() else {
        return Ok(());
    };
    let controls = Rc::new(Controls {
        cx,
        group,
        row,
        button,
        spinner,
        facts,
    });
    controls.show()?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    Ok(())
}

/// Records, on a thread, with what the settings ask of a recording.
fn begin(ui: &vanta_ui::Ui) {
    let options = Options {
        source: Source::Screen(here()),
        // Nothing of it is to be mended, or on the clipboard.
        open: None,
        ..capture_host::wish(&saved(), &has()).options
    };
    let fake = FAKE.with(|f| *f.borrow());
    if let Some(fake) = fake {
        return done(fake(&options));
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    let tests = move || {
        let came = recorder_host::test(&options);
        poster.post(move || done(came));
    };
    set(Test::Runs);
    let started = std::thread::Builder::new()
        .name("capture-test".into())
        .spawn(tests);
    if let Err(e) = started {
        done(Err(NoTest::Failed(e.to_string())));
    }
}

/// The screen VANTA's window is on: the recorder's default when it cannot
/// be told.
fn here() -> String {
    let window = super::App::running().and_then(|a| a.settings());
    let handle = window.and_then(|w| w.window().hwnd());
    let screen = handle.and_then(|h| screens::of_window(h.0 as isize).ok());
    screen.map(|s| s.name).unwrap_or_default()
}

fn done(came: std::result::Result<Tested, NoTest>) {
    set(match came {
        Ok(tested) => Test::Done(tested),
        Err(e) => {
            if let NoTest::Failed(why) = &e {
                crate::log::info(&format!("the test recording failed: {why}"));
            }
            Test::Failed(e)
        }
    });
    capture_page::shown_again();
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_capture::check::Checked;
    use vanta_capture::protocol::Running;

    fn tested(missed: u32, off: Option<f32>, software: bool) -> Tested {
        Tested {
            made: Running {
                width: 1920,
                height: 1080,
                fps: 60,
                bitrate: 20_000_000,
                codec: Codec::H264,
                hdr: false,
                software,
                tracks: 1,
                memory: true,
                seconds: 0,
            },
            video: Checked { fps: 60.4, missed },
            off,
        }
    }

    #[test]
    fn a_test_says_what_it_came_to() {
        let all = said(&tested(0, Some(-3.4), false)).map(Option::unwrap);
        // Never more than was asked for: the last one may come early.
        assert!(all[0].0.contains("60.0") && all[0].1.contains("60"));
        assert_eq!(
            all[1],
            ("H.264".into(), tr("The graphics card made it.").into())
        );
        assert!(all[2].0.contains('0') && all[3].0.contains('3'));
        assert_eq!(all[3].1, tr("This far apart they sound together."));
        let [_, encoder, dropped, apart] = said(&tested(7, Some(45.0), true)).map(Option::unwrap);
        assert_eq!(encoder.1, tr("The processor made it."));
        assert!(dropped.1.contains('7'));
        assert_eq!(apart.1, tr("They may not sound together."));
        // Without the PC's sound there is nothing to compare.
        assert_eq!(said(&tested(0, None, false))[3], None);
    }
}
