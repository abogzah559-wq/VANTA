//! The Sidebar page: the app's pages in a sidebar (`02` §8), beside them
//! the page it chose, and what the app can change in it.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_ui::icon::{fill, Icon, Outline};
use vanta_ui::layout::{Align, NodeId, Props};
use vanta_ui::motion::MOVE;
use vanta_ui::surface::Paint;
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{Card, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::sidebar::{Sidebar, Words};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::{Message, Toaster};
use vanta_ui::widgets::Widget;
use windows::core::{Error, Result};
use windows::Win32::Foundation::E_INVALIDARG;

use super::charts::Figure;
use super::{pile, side_by_side, Builder, Item};
use crate::home::pages;
use crate::i18n::tr;

/// VANTA's mark, the eagle, in a square of [`EAGLE_VIEW`] units.
pub(super) const EAGLE: &str = include_str!("../../../../../assets/brand/eagle.svg");
pub(super) const EAGLE_VIEW: f32 = 512.0;

/// The diagnostics the status dot can say, and their tones.
fn states() -> [(Tone, &'static str); 3] {
    [
        (Tone::Ok, tr("All good")),
        (Tone::Warn, tr("Needs a look")),
        (Tone::Danger, tr("Something failed")),
    ]
}

pub(super) fn sidebar(b: &mut Builder, page: NodeId) -> Result<()> {
    let row = side_by_side(b, page);
    // The row takes the page's height, as the sidebar takes a window's.
    let props = b.tree.props(row);
    b.tree.set_props(row, Props { flex: 1.0, ..props });

    let eagle = Outline::from_svg(EAGLE).map_err(|e| Error::new(E_INVALIDARG, e))?;
    let colour = b.cx.colour(TEXT_PRIMARY);
    let mark: Paint = Box::new(move |dc, s| {
        fill(
            dc,
            &eagle,
            EAGLE_VIEW,
            (0.0, 0.0),
            s.Width.min(s.Height),
            colour,
        )
    });
    let groups = pages::sidebar();
    let names: Vec<String> = groups
        .iter()
        .flat_map(|g| g.pages.iter().map(|p| p.label.to_owned()))
        .collect();
    let words = Words {
        name: tr("Pages"),
        app: "VANTA",
        collapse: tr("Collapse the sidebar"),
        expand: tr("Expand the sidebar"),
        search: tr("Search"),
        keys: &["Ctrl", "K"],
        status: states()[0].1,
        // Not the app's own: the golden pictures hold it.
        version: "0.1.0",
    };
    let bar = Sidebar::new(b.cx, b.tree, &words, mark, &groups, 0)?;
    b.live(row, bar.clone());
    b.nodes
        .tips
        .push((bar.toggle().node(), tr("Collapse the sidebar").to_owned()));
    {
        let bar = bar.clone();
        b.nodes
            .tipped
            .push(Box::new(move |tips| bar.use_tips(tips)));
    }

    // The page it chose, headed as every card is.
    let right = pile(b, row, 1.0);
    let card = Card::new(b.cx, b.tree, space::SCALE[4])?;
    let card_node = card.node();
    b.tree.append(right, card_node);
    let content = card.content();
    b.nodes.items.push(Item::Widget(Rc::new(card)));
    let heading = b.column(content, space::SCALE[1]);
    let title = Figure::new(b, names[0].clone(), Style::TITLE)?;
    let node = title.node();
    b.still(heading, title.clone());
    let props = b.tree.props(node);
    b.tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
    b.caption(heading, tr("The page chosen in the sidebar shows here."));

    // What the app changes in it.
    let collapsed = Toggle::new(b.cx, b.tree, "")?;
    let options: Vec<String> = states().iter().map(|(_, s)| (*s).to_owned()).collect();
    let status = Select::new(b.cx, b.layer, b.tree, tr("Diagnostics"), &options, Some(0))?;
    let rows = vec![
        SettingRow::new(
            b.cx,
            b.tree,
            None,
            tr("Collapsed"),
            Some(tr("Only the icons, with their names in tooltips.")),
            Trailing::Toggle(collapsed.clone()),
        )?,
        SettingRow::new(
            b.cx,
            b.tree,
            None,
            tr("Diagnostics"),
            Some(tr("What the dot at the foot of the sidebar shows.")),
            Trailing::Control(status.node()),
        )?,
    ];
    let group = SettingGroup::new(b.cx, b.tree, tr("Sidebar"), rows)?;
    let group_node = group.node();
    b.live(right, group);
    b.floating(status.clone());

    // The page beside it slides as it narrows or widens.
    let slide = {
        let cx = Rc::clone(b.cx);
        move || {
            let motion = Rc::clone(cx.motion());
            cx.change_scene(move |_, scene| {
                for n in [card_node, group_node] {
                    scene.spring_once(n, &motion, MOVE)?;
                }
                Ok(())
            });
        }
    };
    let to_toggle = Rc::new(RefCell::new(Some(collapsed.clone())));
    let to_bar = Rc::new(RefCell::new(Some(bar.clone())));
    {
        let toggle = Rc::clone(&to_toggle);
        let slide = slide.clone();
        bar.on_collapse(move |on| {
            slide();
            if let Some(t) = toggle.borrow().as_ref() {
                let _ = t.set_on(on);
            }
        });
    }
    {
        let bar = Rc::clone(&to_bar);
        collapsed.on_change(move |on| {
            if let Some(s) = bar.borrow().as_ref() {
                if s.collapsed() != on {
                    slide();
                    let _ = s.set_collapsed(on);
                }
            }
        });
    }
    {
        let bar = Rc::clone(&to_bar);
        status.on_change(move |i| {
            if let (Some(s), Some(&(tone, words))) = (bar.borrow().as_ref(), states().get(i)) {
                let _ = s.set_status(tone, words);
            }
        });
    }
    b.nodes.cut.push(Box::new(move || {
        to_toggle.borrow_mut().take();
        to_bar.borrow_mut().take();
    }));
    bar.on_change(move |i| {
        if let Some(name) = names.get(i) {
            let _ = title.set(name.clone());
        }
    });
    let toaster = Toaster::new(b.cx, b.layer, b.tree)?;
    b.floating(toaster.clone());
    let t = toaster.clone();
    bar.on_search(move || {
        t.push(Message::new(
            Icon::Search,
            tr("Search"),
            tr("The app's command palette opens here."),
        ));
    });
    bar.on_status(move || {
        toaster.push(
            Message::new(
                Icon::Info,
                tr("Diagnostics"),
                tr("The app opens its diagnostics here."),
            )
            .tone(Tone::Info),
        );
    });
    Ok(())
}
