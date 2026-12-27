//! The Wizard page (F1.9): the stepper wizard (`02` §7) as the display's
//! calibration will use it (`07` P4): a quick check in three steps, and a
//! fuller one on its last step, where Finish waits for a box to be ticked.
//! Finish starts either again from its first step.

use vanta_ui::layout::{Align, NodeId, Props};
use vanta_ui::text::Style;
use vanta_ui::tokens::TEXT_SECONDARY;
use vanta_ui::widgets::choice::Checkbox;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::wizard::{Wizard, WizardWords};
use vanta_ui::widgets::{Checked, Widget};
use windows::core::Result;

use super::{range, side_by_side, Builder, SLIDER_LIVE};
use crate::i18n::tr;

pub(super) fn wizard(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);

    let quick = b.card(
        row,
        tr("Quick check"),
        Some(tr("Three steps, with “Back” and “Next”.")),
        1.0,
    )?;
    let steps = [tr("Black level"), tr("White level"), tr("Gamma")];
    let w = Wizard::new(
        b.cx,
        b.tree,
        &words(tr("Quick check of this screen"), &steps),
        0,
    )?;
    put(b, quick, &w);
    checks(b, &w)?;
    let again = w.clone();
    w.on_finish(move || {
        let _ = again.go(0);
    });

    let full = b.card(
        row,
        tr("A required step"),
        Some(tr("“Finish” stays off until the box is ticked.")),
        1.0,
    )?;
    let steps = [
        tr("Black level"),
        tr("White level"),
        tr("Gamma"),
        tr("Colour"),
    ];
    let last = steps.len() - 1;
    let w = Wizard::new(b.cx, b.tree, &words(tr("Full calibration"), &steps), last)?;
    put(b, full, &w);
    // Its first steps as the quick check's: a step that says to move a
    // slider has one.
    checks(b, &w)?;
    let content = w.content(last);
    b.label(
        content,
        tr("Tick the box once white looks neither blue nor yellow."),
        Style::BODY,
        TEXT_SECONDARY,
    );
    let tick = Checkbox::new(b.cx, b.tree, tr("White looks white"))?;
    b.live(content, tick.clone());
    w.set_ready(false)?;
    let wizard = w.clone();
    tick.on_change(move |state| {
        if wizard.step() == last {
            let _ = wizard.set_ready(state == Checked::On);
        }
    });
    let (wizard, ticked) = (w.clone(), tick.clone());
    w.on_step(move |i| {
        let _ = wizard.set_ready(i < last || ticked.state() == Checked::On);
    });
    // Started again, its last step waits for the box again.
    let again = w.clone();
    w.on_finish(move || {
        let _ = tick.set_state(Checked::Off);
        let _ = again.go(0);
    });
    Ok(())
}

/// Fills `w`'s first three steps: what to do on the screen, and the
/// slider that does it.
fn checks(b: &mut Builder, w: &Wizard) -> Result<()> {
    for (i, (text, name)) in [
        (
            tr("Raise the brightness until the darkest shades on the screen just show."),
            tr("Brightness"),
        ),
        (
            tr("Lower the contrast until the lightest shades on the screen just show."),
            tr("Contrast"),
        ),
        (
            tr("Move the slider until mid-greys look neither dark nor washed out."),
            tr("Gamma"),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let content = w.content(i);
        b.label(content, text, Style::BODY, TEXT_SECONDARY);
        let s = Slider::new(b.cx, b.tree, name, range(0.0, 100.0, 50.0, 1.0))?
            .width(b.tree, SLIDER_LIVE);
        b.live(content, s);
    }
    Ok(())
}

fn words<'a>(name: &'a str, steps: &'a [&'a str]) -> WizardWords<'a> {
    WizardWords {
        name,
        steps,
        back: tr("Back"),
        next: tr("Next"),
        finish: tr("Finish"),
    }
}

/// Shows `w` across `card`, taking input.
fn put(b: &mut Builder, card: NodeId, w: &Wizard) {
    let node = w.node();
    b.live(card, w.clone());
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
}
