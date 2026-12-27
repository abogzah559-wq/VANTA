//! The Capture page's "Extras" group (`05` C6): what a recording waits for,
//! whose begin by themselves, what else happens while one runs, and what is
//! told of it.

use std::rc::Rc;

use vanta_core::settings::Settings;
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::capture_apps::Of;
use super::capture_choice::{Choice, Rows};
use super::capture_page::{save, Spots};
use super::{capture_quiet, capture_signs};
use crate::i18n::{tr, trn};

/// The seconds counted down; 0: none.
const COUNTS: [u32; 4] = [0, 3, 5, 10];

/// The apps that are recorded without being asked for.
static APPS: Choice = Choice {
    of: Of::Windows,
    asked: |s| s.capture_record_auto,
    kept: |s| &mut s.capture_record_apps,
    on_is_kept: true,
    says: ["Recorded by itself", "Recorded when you ask"],
    other: "Another app",
    another: "Another app to record",
    caption: "One that isn't open now.",
    title: "Choose an app to record",
    may: |_| true,
    first: None,
};

/// The apps a recording begins with by itself.
pub fn apps(s: &Settings) -> &[String] {
    if s.capture_record_auto {
        &s.capture_record_apps
    } else {
        &[]
    }
}

/// The app whose program is `path` is recorded by itself too.
pub fn add_app(path: &str) {
    APPS.add(path);
}

/// The one of `all` nearest to `n`: a backup may have another.
pub(super) fn nearest(all: &[u32], n: u32) -> usize {
    let far = |i: &usize| all[*i].abs_diff(n);
    (0..all.len()).min_by_key(far).unwrap_or_default()
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    cx: Rc<Context>,
    group: SettingGroup,
    count: (SettingRow, Select),
    auto: Toggle,
    apps: Rows,
    dot: Toggle,
    quiet: (SettingRow, Toggle),
    notices: Toggle,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let (row, select) = &self.count;
        let i = nearest(&COUNTS, s.capture_countdown);
        select.set_chosen(Some(i))?;
        let says = if i == 0 {
            "A recording begins as soon as you ask for it."
        } else {
            "On the screen, never in the video. Ask again to call it off."
        };
        row.set_text(tr("Countdown"), Some(tr(says)))?;
        self.auto.set_on(s.capture_record_auto)?;
        self.apps.show(s)?;
        self.dot.set_on(s.capture_dot)?;
        let (row, quiet) = &self.quiet;
        quiet.set_on(s.capture_quiet)?;
        let silent = capture_quiet::is_silent();
        quiet.set_enabled(!silent)?;
        row.set_text(tr(QUIET), Some(tr(quiet_words(silent))))?;
        self.notices.set_on(s.capture_notices)?;

        let mut shown = vec![true; 2];
        shown.extend(self.apps.shown(s));
        shown.extend([true; 3]);
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &shown) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

const QUIET: &str = "Do not disturb while recording";

fn quiet_words(silent: bool) -> &'static str {
    if silent {
        "Windows doesn't answer about its do not disturb, so VANTA can't turn it on. Turn it on in Windows before you record."
    } else {
        "Windows' own is on until the recording ends."
    }
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();

    let names = COUNTS.map(|n| match n {
        0 => tr("Off").to_owned(),
        n => trn("{} seconds", n.into(), &[&n]),
    });
    let count = Select::new(&cx, &layer, b.tree(), tr("Countdown"), &names, None)?;
    count.on_change(|i| save(|s| s.capture_countdown = COUNTS[i]));
    let count = (spots.row(b, "Countdown", count.node())?, count);

    let auto = spots.switch(
        b,
        "Record by itself",
        tr("A recording begins when a chosen app opens, and ends when it closes."),
    )?;
    auto.1.on_change(|on| {
        save(|s| s.capture_record_auto = on);
        APPS.asked_again();
    });
    let apps = APPS.build(b, spots)?;

    let dot = spots.switch(
        b,
        "Dot on the screen",
        tr("Red, in a corner, while you record. It is never in the video."),
    )?;
    dot.1.on_change(|on| {
        save(|s| s.capture_dot = on);
        capture_signs::again();
    });
    let quiet = spots.switch(b, QUIET, tr(quiet_words(false)))?;
    capture_quiet::ask(&cx.ui);
    quiet.1.on_change(|on| {
        save(|s| s.capture_quiet = on);
        capture_quiet::again();
    });
    let notices = spots.switch(
        b,
        "Capture notices",
        tr("What was saved, with a button to open it. Problems are always told."),
    )?;
    notices.1.on_change(|on| save(|s| s.capture_notices = on));

    let mut rows = vec![count.0.clone(), auto.0];
    rows.extend(apps.all());
    rows.extend([dot.0, quiet.0.clone(), notices.0]);
    let group = SettingGroup::new(&cx, b.tree(), tr("Extras"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(count.1.clone());
    apps.live(b);
    Ok(Controls {
        cx,
        group,
        count,
        auto: auto.1,
        apps,
        dot: dot.1,
        quiet,
        notices: notices.1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_that_is_no_choice_is_the_nearest() {
        assert_eq!(nearest(&COUNTS, 4), 1);
        assert_eq!(nearest(&COUNTS, 99), 3);
        assert_eq!(nearest(&COUNTS, 0), 0);
    }

    #[test]
    fn an_app_is_chosen_wherever_its_program_is_and_kept_while_it_is_off() {
        let mut s = Settings::default();
        APPS.keep(&mut s, r"C:\Ride\1\ride.exe", true);
        APPS.keep(&mut s, r"C:\Ride\2\RIDE.exe", true);
        assert_eq!(s.capture_record_apps, [r"C:\Ride\2\RIDE.exe"]);
        assert!(apps(&s).is_empty());
        s.capture_record_auto = true;
        assert_eq!(apps(&s).len(), 1);
        APPS.keep(&mut s, r"D:\ride.exe", false);
        assert!(apps(&s).is_empty());
    }
}
