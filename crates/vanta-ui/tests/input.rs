//! Input without a window: hover, press, click, drag, double click, the
//! focus order and its ring, Enter and Space, access keys, shortcuts,
//! text and the IME, the wheel, scrolling into view, a new layout under
//! the pointer, cursors and the context menu.

use std::collections::HashMap;

use vanta_ui::input::{
    access_keys, By, Chord, Cursor, Event, Input, Interactive, Key, Map, Mods, Settings, Tip,
};
use vanta_ui::layout::{
    Align, Direction, Kind, Leaf, NodeId, Props, Rect, ScrollAxis, Size, Stack, Tree,
};

const WINDOW: Size = Size::new(200.0, 200.0);

/// A tree, which of its nodes take input, and the input over them; every
/// scroll the input asks for is laid out and mapped again at once, as an
/// app does.
struct Page {
    tree: Tree,
    what: HashMap<NodeId, Interactive>,
    input: Input,
    direction: Direction,
}

impl Page {
    fn new(tree: Tree, what: &[(NodeId, Interactive)], direction: Direction) -> Self {
        let mut page = Self {
            tree,
            what: what.iter().copied().collect(),
            input: Input::new(Settings::default()),
            direction,
        };
        page.relayout();
        page.input.activate(true);
        page
    }

    fn relayout(&mut self) -> Vec<Event> {
        self.tree.layout(WINDOW, 1.0, self.direction);
        self.input.set_map(Map::new(&self.tree, &self.what))
    }

    /// `events`, and what laying out their scrolls adds.
    fn apply(&mut self, mut events: Vec<Event>) -> Vec<Event> {
        let mut scrolled = false;
        for e in &events {
            if let Event::Scroll(node, offset) = e {
                self.tree.scroll_to(*node, *offset);
                scrolled = true;
            }
        }
        if scrolled {
            let more = self.relayout();
            events.extend(more);
        }
        events
    }

    fn centre(&self, node: NodeId) -> (f32, f32) {
        let r = self.tree.absolute(node);
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    fn down(&mut self, at: (f32, f32), time: u32) -> Vec<Event> {
        self.input.pointer_down(at.0, at.1, time)
    }

    fn up(&mut self, at: (f32, f32)) -> Vec<Event> {
        self.input.pointer_up(at.0, at.1)
    }

    fn to(&mut self, at: (f32, f32)) -> Vec<Event> {
        self.input.pointer_move(at.0, at.1)
    }

    fn press(&mut self, mods: Mods, key: Key) -> (Vec<Event>, bool) {
        let (events, used) = self.input.key_down(Chord::new(mods, key), false);
        (self.apply(events), used)
    }

    fn release(&mut self, key: Key) -> (Vec<Event>, bool) {
        self.input.key_up(key)
    }

    fn tab(&mut self) -> Vec<Event> {
        let (events, used) = self.press(Mods::NONE, Key::TAB);
        assert!(used);
        events
    }

    fn wheel(&mut self, at: (f32, f32), notches: (f32, f32), shift: bool) -> (Vec<Event>, bool) {
        let (events, used) = self.input.wheel(at.0, at.1, notches, shift);
        (self.apply(events), used)
    }

    fn alt_alone(&mut self) -> (Vec<Event>, bool) {
        let (down, used) = self.press(Mods::ALT, Key::ALT);
        assert!(down.is_empty() && !used);
        self.release(Key::ALT)
    }
}

/// `n` nodes 100 × 20 in a column from the top-left corner.
fn column(n: usize) -> (Tree, Vec<NodeId>) {
    let mut tree = Tree::new();
    let root = tree.add(
        Kind::Stack(Stack::column().align(Align::Start)),
        Props::default(),
    );
    let nodes = (0..n)
        .map(|_| {
            let id = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(100.0, 20.0))),
                Props::default(),
            );
            tree.append(root, id);
            id
        })
        .collect();
    tree.set_root(root);
    (tree, nodes)
}

fn button() -> Interactive {
    Interactive::default()
}

/// A page of `n` buttons in a column.
fn buttons(n: usize) -> (Page, Vec<NodeId>) {
    let (tree, nodes) = column(n);
    let what: Vec<_> = nodes.iter().map(|&n| (n, button())).collect();
    (Page::new(tree, &what, Direction::Ltr), nodes)
}

#[test]
fn the_node_under_the_pointer_is_hovered_until_the_pointer_leaves_it() {
    let (mut p, b) = buttons(3);
    let (c0, c1, c2) = (p.centre(b[0]), p.centre(b[1]), p.centre(b[2]));
    assert_eq!(p.to(c0), [Event::Hover(b[0], true)]);
    assert_eq!(p.to((c0.0 + 5.0, c0.1)), []);
    assert_eq!(
        p.to(c1),
        [Event::Hover(b[0], false), Event::Hover(b[1], true)]
    );
    assert_eq!(p.to((150.0, 150.0)), [Event::Hover(b[1], false)]);
    assert_eq!(p.to(c2), [Event::Hover(b[2], true)]);
    assert_eq!(p.input.pointer_leave(), [Event::Hover(b[2], false)]);
    assert_eq!(p.input.hovered(), None);
}

#[test]
fn a_node_that_follows_the_pointer_is_told_where_it_is() {
    let (tree, b) = column(2);
    let follows = Interactive {
        follows_pointer: true,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], follows), (b[1], button())], Direction::Ltr);
    let (c0, c1) = (p.centre(b[0]), p.centre(b[1]));
    assert_eq!(
        p.to(c0),
        [Event::Hover(b[0], true), Event::Pointer(b[0], c0)]
    );
    let near = (c0.0 + 5.0, c0.1);
    assert_eq!(p.to(near), [Event::Pointer(b[0], near)]);
    // Held down and dragged off it, it is no longer told.
    p.down(near, 0);
    assert_eq!(
        p.to(c1),
        [Event::Press(b[0], false), Event::Hover(b[0], false)]
    );
    p.up(c1);
    // The other node does not follow the pointer.
    assert_eq!(p.to((c1.0 + 5.0, c1.1)), []);
}

#[test]
fn a_disabled_node_on_top_is_not_hit_and_hides_the_one_under_it() {
    let mut tree = Tree::new();
    let root = tree.add(Kind::Overlay, Props::default());
    let at_start = Props {
        align: Some((Align::Start, Align::Start)),
        ..Props::fixed(100.0, 20.0)
    };
    let under = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(100.0, 20.0))), at_start);
    let over = tree.add(Kind::Leaf(Leaf::Fixed(Size::new(100.0, 20.0))), at_start);
    tree.append(root, under);
    tree.append(root, over);
    tree.set_root(root);
    let disabled = Interactive {
        enabled: false,
        ..button()
    };
    let mut p = Page::new(tree, &[(under, button()), (over, disabled)], Direction::Ltr);
    assert_eq!(p.input.hit(50.0, 10.0), None);
    assert_eq!(p.to((50.0, 10.0)), []);
    assert_eq!(p.down((50.0, 10.0), 0), []);
    assert!(!p.input.capturing());

    p.what.insert(over, button());
    p.relayout();
    assert_eq!(p.input.hit(50.0, 10.0), Some(over));
}

#[test]
fn a_click_invokes_only_when_the_button_comes_up_over_the_same_node() {
    let (mut p, b) = buttons(2);
    let (c0, c1) = (p.centre(b[0]), p.centre(b[1]));
    assert_eq!(
        p.down(c0, 0),
        [
            Event::Hover(b[0], true),
            Event::Focus(b[0], true),
            Event::Press(b[0], true),
            Event::Down(b[0], c0, 1),
        ]
    );
    assert!(p.input.capturing());
    assert_eq!(p.input.pressed(), Some(b[0]));
    assert_eq!(
        p.up(c0),
        [Event::Press(b[0], false), Event::Invoke(b[0], By::Pointer)]
    );
    assert!(!p.input.capturing());

    // Pressed on one, let go over the other: nothing is invoked.
    p.down(c0, 5000);
    assert_eq!(
        p.to(c1),
        [Event::Press(b[0], false), Event::Hover(b[0], false)]
    );
    assert_eq!(p.up(c1), [Event::Hover(b[1], true)]);
}

#[test]
fn a_pressed_node_shows_unpressed_while_the_pointer_is_off_it() {
    let (mut p, b) = buttons(2);
    let (c0, c1) = (p.centre(b[0]), p.centre(b[1]));
    p.down(c0, 0);
    assert_eq!(
        p.to(c1),
        [Event::Press(b[0], false), Event::Hover(b[0], false)]
    );
    assert_eq!(p.input.pressed(), None);
    assert_eq!(
        p.to(c0),
        [Event::Press(b[0], true), Event::Hover(b[0], true)]
    );
    assert_eq!(
        p.up(c0),
        [Event::Press(b[0], false), Event::Invoke(b[0], By::Pointer)]
    );
}

#[test]
fn a_drag_starts_past_the_drag_distance_and_invokes_nothing() {
    let (tree, b) = column(2);
    let draggable = Interactive {
        draggable: true,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], draggable), (b[1], button())], Direction::Ltr);
    let (x, y) = p.centre(b[0]);
    p.down((x, y), 0);
    // Within 4 DIPs each way: still a press.
    assert_eq!(p.to((x + 4.0, y + 3.0)), []);
    assert_eq!(
        p.to((x + 5.0, y)),
        [Event::DragStart(b[0]), Event::Drag(b[0], (5.0, 0.0))]
    );
    assert_eq!(
        p.to((x + 10.0, y + 20.0)),
        [Event::Drag(b[0], (10.0, 20.0))]
    );
    assert_eq!(
        p.input.hovered(),
        Some(b[0]),
        "a dragged node stays hovered"
    );
    assert_eq!(
        p.up((x + 10.0, y + 20.0)),
        [
            Event::DragEnd(b[0], false),
            Event::Press(b[0], false),
            Event::Hover(b[0], false),
            Event::Hover(b[1], true),
        ]
    );

    // Not moved far enough: a click.
    p.down((x, y), 9000);
    p.to((x + 2.0, y));
    let up = p.up((x + 2.0, y));
    assert!(up.contains(&Event::Invoke(b[0], By::Pointer)), "{up:?}");
}

#[test]
fn esc_or_a_lost_capture_cancels_a_drag() {
    let (tree, b) = column(1);
    let draggable = Interactive {
        draggable: true,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], draggable)], Direction::Ltr);
    let (x, y) = p.centre(b[0]);
    p.down((x, y), 0);
    p.to((x + 20.0, y));
    let (esc, used) = p.press(Mods::NONE, Key::ESCAPE);
    assert!(used);
    assert_eq!(esc, [Event::DragEnd(b[0], true), Event::Press(b[0], false)]);
    assert!(!p.input.capturing());

    p.down((x, y), 5000);
    p.to((x + 20.0, y));
    assert_eq!(
        p.input.capture_lost(),
        [Event::DragEnd(b[0], true), Event::Press(b[0], false)]
    );
    assert!(!p.input.capturing());
}

#[test]
fn a_click_soon_and_near_the_one_before_counts_on() {
    let (mut p, b) = buttons(2);
    let (x, y) = p.centre(b[0]);
    let count = |events: Vec<Event>| {
        events.iter().find_map(|e| match e {
            Event::Down(_, _, n) => Some(*n),
            _ => None,
        })
    };
    assert_eq!(count(p.down((x, y), 1000)), Some(1));
    p.up((x, y));
    assert_eq!(count(p.down((x + 1.0, y + 1.0), 1300)), Some(2));
    p.up((x, y));
    assert_eq!(count(p.down((x, y), 1700)), Some(3));
    p.up((x, y));
    // Too late, too far, another node.
    assert_eq!(count(p.down((x, y), 2300)), Some(1));
    p.up((x, y));
    assert_eq!(count(p.down((x + 3.0, y), 2400)), Some(1));
    p.up((x, y));
    let c1 = p.centre(b[1]);
    assert_eq!(count(p.down(c1, 2500)), Some(1));
}

#[test]
fn tab_walks_the_focusable_nodes_in_order_round_and_round() {
    let (tree, b) = column(5);
    let not_focusable = Interactive {
        focusable: false,
        ..button()
    };
    let disabled = Interactive {
        enabled: false,
        ..button()
    };
    let mut p = Page::new(
        tree,
        &[
            (b[0], button()),
            (b[1], not_focusable),
            (b[2], disabled),
            (b[3], button()),
            (b[4], button()),
        ],
        Direction::Ltr,
    );
    assert_eq!(p.tab(), [Event::Focus(b[0], true)]);
    assert_eq!(
        p.tab(),
        [Event::Focus(b[0], false), Event::Focus(b[3], true)]
    );
    p.tab();
    assert_eq!(p.input.focused(), Some(b[4]));
    p.tab();
    assert_eq!(p.input.focused(), Some(b[0]), "round to the first");
    let (back, used) = p.press(Mods::SHIFT, Key::TAB);
    assert!(used);
    assert_eq!(back, [Event::Focus(b[0], false), Event::Focus(b[4], true)]);
    // Ctrl+Tab is for the focused node.
    let (ctrl, used) = p.press(Mods::CTRL, Key::TAB);
    assert!(!used);
    assert_eq!(
        ctrl,
        [Event::Key(Some(b[4]), Chord::new(Mods::CTRL, Key::TAB))]
    );

    // With nothing to focus, Tab is not used.
    let (tree, b) = column(1);
    let mut p = Page::new(tree, &[(b[0], not_focusable)], Direction::Ltr);
    assert!(!p.press(Mods::NONE, Key::TAB).1);
}

#[test]
fn the_ring_shows_once_the_keyboard_moves_the_focus_not_the_pointer() {
    let (tree, b) = column(2);
    let rounded = Interactive {
        radius: 10.0,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], rounded), (b[1], rounded)], Direction::Ltr);
    assert_eq!(p.input.ring(), None);
    p.tab();
    let ring = p.input.ring().expect("a ring after Tab");
    assert_eq!(ring.rect, p.tree.absolute(b[0]));
    assert_eq!(ring.radius, 10.0);

    let c1 = p.centre(b[1]);
    p.down(c1, 0);
    p.up(c1);
    assert_eq!(p.input.focused(), Some(b[1]), "a click focuses");
    assert_eq!(p.input.ring(), None, "but shows no ring");

    p.tab();
    assert!(p.input.ring().is_some());
    p.input.activate(false);
    assert_eq!(p.input.ring(), None, "none while the window is inactive");
    p.input.activate(true);
    assert_eq!(p.input.ring().map(|r| r.rect), Some(p.tree.absolute(b[0])));
}

#[test]
fn enter_invokes_and_space_invokes_when_it_comes_up() {
    let (mut p, b) = buttons(2);
    p.tab();
    assert_eq!(
        p.press(Mods::NONE, Key::ENTER),
        (vec![Event::Invoke(b[0], By::Keyboard)], true)
    );
    let (held, used) = p.input.key_down(Chord::new(Mods::NONE, Key::ENTER), true);
    assert!(held.is_empty() && used, "held Enter does not repeat");

    assert_eq!(
        p.press(Mods::NONE, Key::SPACE),
        (vec![Event::Press(b[0], true)], true)
    );
    assert_eq!(p.input.pressed(), Some(b[0]));
    assert_eq!(
        p.release(Key::SPACE),
        (
            vec![Event::Press(b[0], false), Event::Invoke(b[0], By::Keyboard)],
            true
        )
    );

    // Tab while Space is held: the press goes with the focus, uninvoked.
    p.press(Mods::NONE, Key::SPACE);
    assert_eq!(
        p.tab(),
        [
            Event::Press(b[0], false),
            Event::Focus(b[0], false),
            Event::Focus(b[1], true),
        ]
    );
    assert_eq!(p.release(Key::SPACE), (vec![], false));

    // Nothing focused: Enter is the window's.
    let (mut p, _) = buttons(1);
    assert_eq!(
        p.press(Mods::NONE, Key::ENTER),
        (
            vec![Event::Key(None, Chord::new(Mods::NONE, Key::ENTER))],
            false
        )
    );
}

/// F1.8: check boxes, switches and radio buttons take Space alone
/// (WAI-ARIA); Enter on them is a key for the window, as on nothing.
#[test]
fn enter_passes_over_a_node_that_space_alone_sets() {
    let (tree, b) = column(1);
    let check = Interactive {
        enter: false,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], check)], Direction::Ltr);
    p.tab();
    assert_eq!(
        p.press(Mods::NONE, Key::ENTER),
        (
            vec![Event::Key(Some(b[0]), Chord::new(Mods::NONE, Key::ENTER))],
            false
        )
    );
    assert_eq!(
        p.press(Mods::NONE, Key::SPACE),
        (vec![Event::Press(b[0], true)], true)
    );
    assert_eq!(
        p.release(Key::SPACE),
        (
            vec![Event::Press(b[0], false), Event::Invoke(b[0], By::Keyboard)],
            true
        )
    );
}

/// F1.8: a node that draws its own ring round a part of it (a slider's
/// thumb) gets none from the window, and asks `focus_shown` when to draw
/// its own: only once the keyboard moved the focus, in an active window.
#[test]
fn a_node_that_draws_its_own_ring_gets_none_and_is_told_when_to_draw_it() {
    let (tree, b) = column(2);
    let own = Interactive {
        ring: false,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], own), (b[1], button())], Direction::Ltr);
    assert!(!p.input.focus_shown(), "nothing focused");

    let c0 = p.centre(b[0]);
    p.down(c0, 0);
    p.up(c0);
    assert_eq!(p.input.focused(), Some(b[0]));
    assert!(!p.input.focus_shown(), "focused by the pointer");

    p.tab();
    p.press(Mods::SHIFT, Key::TAB);
    assert_eq!(p.input.focused(), Some(b[0]));
    assert!(p.input.focus_shown(), "focused by the keyboard");
    assert_eq!(p.input.ring(), None, "it draws its own");

    p.input.activate(false);
    assert!(!p.input.focus_shown(), "not while the window is inactive");
    p.input.activate(true);
    assert!(p.input.focus_shown());

    p.tab();
    assert_eq!(
        p.input.ring().map(|r| r.rect),
        Some(p.tree.absolute(b[1])),
        "the next node's ring is the window's"
    );
}

#[test]
fn alt_on_its_own_shows_the_access_keys_and_a_key_invokes_its_node() {
    let (tree, b) = column(3);
    let key = |c| Interactive {
        access_key: Some(c),
        ..button()
    };
    let mut p = Page::new(
        tree,
        &[(b[0], key('m')), (b[1], key('d')), (b[2], button())],
        Direction::Ltr,
    );
    assert_eq!(p.alt_alone(), (vec![Event::AccessKeys(true)], true));
    assert_eq!(
        p.input.tips(),
        [
            Tip {
                key: 'M',
                rect: p.tree.absolute(b[0]),
                clip: Rect::new(0.0, 0.0, 200.0, 200.0),
            },
            Tip {
                key: 'D',
                rect: p.tree.absolute(b[1]),
                clip: Rect::new(0.0, 0.0, 200.0, 200.0),
            },
        ]
    );
    // A letter's key waits for its character; the character picks.
    assert_eq!(p.press(Mods::NONE, Key::of('D')), (vec![], true));
    assert_eq!(
        p.input.char('D'),
        (
            vec![
                Event::AccessKeys(false),
                Event::Focus(b[1], true),
                Event::Invoke(b[1], By::AccessKey),
            ],
            true
        )
    );
    assert!(p.input.ring().is_some(), "the keyboard moved the focus");

    // Esc, Alt again and a click hide them; an unknown key does not.
    p.alt_alone();
    assert_eq!(p.input.char('x'), (vec![], true));
    assert_eq!(
        p.press(Mods::NONE, Key::ESCAPE),
        (vec![Event::AccessKeys(false)], true)
    );
    p.alt_alone();
    assert_eq!(p.alt_alone(), (vec![Event::AccessKeys(false)], true));
    p.alt_alone();
    let c2 = p.centre(b[2]);
    assert_eq!(p.down(c2, 0)[0], Event::AccessKeys(false));
    p.up(c2);

    // Alt with another key is a chord, not Alt on its own.
    p.press(Mods::ALT, Key::ALT);
    p.press(Mods::ALT, Key::of('Q'));
    assert_eq!(p.release(Key::ALT), (vec![], false));
    assert!(p.input.tips().is_empty());
    // Alt with Shift is Windows' own, for the keyboard's language.
    p.press(Mods::ALT, Key::ALT);
    p.press(Mods::ALT, Key::SHIFT);
    assert_eq!(p.release(Key::ALT), (vec![], false));
    assert!(p.input.tips().is_empty());

    // Alt held with the key invokes at once.
    assert_eq!(
        p.input.alt_char('m'),
        (
            vec![
                Event::Focus(b[2], false),
                Event::Focus(b[0], true),
                Event::Invoke(b[0], By::AccessKey),
            ],
            true
        )
    );
    assert_eq!(p.input.alt_char('z'), (vec![], false));

    // No access keys: Alt shows nothing.
    let (mut p, _) = buttons(2);
    assert_eq!(p.alt_alone(), (vec![], true));
}

#[test]
fn access_keys_are_first_letters_of_words_then_other_letters() {
    assert_eq!(
        access_keys(&[
            "Motion as in Windows",
            "Dark",
            "English",
            "The four springs of the design",
            "Implicit animations",
            "Interrupted mid-flight",
            "Enter and leave",
        ]),
        [
            Some('M'),
            Some('D'),
            Some('E'),
            Some('T'),
            Some('I'),
            Some('n'),
            Some('l'),
        ]
    );
    // Arabic words: past the article (ال, وال) first.
    assert_eq!(
        access_keys(&["الحركة كما في Windows", "داكن", "العربية"]),
        [Some('ح'), Some('د'), Some('ع')]
    );
    assert_eq!(
        access_keys(&["الحركة التلقائية", "الدخول والخروج", "داكن", "ال", "الا"]),
        [Some('ح'), Some('د'), Some('ا'), Some('ل'), None]
    );
    assert_eq!(
        access_keys(&["ab", "ba", "ab", "1 2"]),
        [Some('a'), Some('b'), None, None]
    );
}

#[test]
fn shortcuts_answer_anywhere_but_plain_keys_leave_text_alone() {
    let (tree, b) = column(2);
    let text = Interactive {
        text: true,
        cursor: Cursor::Text,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], button()), (b[1], text)], Direction::Ltr);
    let ctrl_k = Chord::new(Mods::CTRL, Key::of('K'));
    let f1 = Chord::new(Mods::NONE, Key::f(1));
    let s = Chord::new(Mods::NONE, Key::of('S'));
    p.input.add_shortcut(ctrl_k, 7);
    p.input.add_shortcut(f1, 8);
    p.input.add_shortcut(s, 9);

    assert_eq!(
        p.press(Mods::CTRL, Key::of('K')),
        (vec![Event::Shortcut(7)], true)
    );
    assert_eq!(
        p.press(Mods::NONE, Key::of('S')),
        (vec![Event::Shortcut(9)], true)
    );
    p.tab();
    p.tab();
    assert!(p.input.focused_text());
    assert_eq!(
        p.press(Mods::NONE, Key::of('S')),
        (vec![Event::Key(Some(b[1]), s)], false),
        "typed, not a shortcut"
    );
    assert_eq!(
        p.press(Mods::CTRL, Key::of('K')),
        (vec![Event::Shortcut(7)], true)
    );
    assert_eq!(
        p.press(Mods::NONE, Key::f(1)),
        (vec![Event::Shortcut(8)], true)
    );
    p.input.remove_shortcut(7);
    assert!(!p.press(Mods::CTRL, Key::of('K')).1);
}

#[test]
fn text_and_the_ime_go_to_the_focused_node_that_takes_text() {
    let (tree, b) = column(2);
    let text = Interactive {
        text: true,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], button()), (b[1], text)], Direction::Ltr);
    p.tab();
    assert_eq!(
        p.input.char('a'),
        (vec![Event::Char(Some(b[0]), 'a')], false),
        "a node that takes no text hears it as a character (a list's type-ahead)"
    );
    assert_eq!(p.input.compose("ni".into(), 2), []);
    p.tab();
    assert_eq!(
        p.input.char('a'),
        (vec![Event::Text(b[1], "a".into())], true)
    );
    assert_eq!(p.input.char('\u{8}'), (vec![], false), "Backspace is a key");
    assert_eq!(
        p.input.compose("ni".into(), 2),
        [Event::Compose(b[1], "ni".into(), 2)]
    );
    assert_eq!(
        p.input.commit("你".into()),
        [Event::Text(b[1], "你".into())]
    );
    assert_eq!(
        p.input.compose(String::new(), 0),
        [Event::Compose(b[1], String::new(), 0)]
    );
    // Enter and Space are typing here, not invoking.
    assert_eq!(
        p.press(Mods::NONE, Key::ENTER),
        (
            vec![Event::Key(Some(b[1]), Chord::new(Mods::NONE, Key::ENTER))],
            false
        )
    );
    assert_eq!(
        p.input.char(' '),
        (vec![Event::Text(b[1], " ".into())], true)
    );
}

/// An outer scroll node 200 × 100 holding an inner one 100 × 50 (five
/// buttons, 100 DIPs of them) above 200 DIPs of nothing.
fn nested(direction: Direction) -> (Page, NodeId, NodeId, Vec<NodeId>) {
    let mut tree = Tree::new();
    let outer = tree.add(
        Kind::Scroll(ScrollAxis::Vertical),
        Props::fixed(200.0, 100.0),
    );
    let content = tree.add(
        Kind::Stack(Stack::column().align(Align::Start)),
        Props::default(),
    );
    let inner = tree.add(
        Kind::Scroll(ScrollAxis::Vertical),
        Props::fixed(100.0, 50.0),
    );
    let list = tree.add(
        Kind::Stack(Stack::column().align(Align::Start)),
        Props::default(),
    );
    let items: Vec<_> = (0..5)
        .map(|_| {
            let id = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(100.0, 20.0))),
                Props::default(),
            );
            tree.append(list, id);
            id
        })
        .collect();
    let filler = tree.add(
        Kind::Leaf(Leaf::Fixed(Size::new(200.0, 200.0))),
        Props::default(),
    );
    tree.append(inner, list);
    tree.append(content, inner);
    tree.append(content, filler);
    tree.append(outer, content);
    tree.set_root(outer);
    let what: Vec<_> = items.iter().map(|&n| (n, button())).collect();
    (Page::new(tree, &what, direction), outer, inner, items)
}

#[test]
fn the_wheel_scrolls_the_innermost_scroll_node_then_the_one_around_it() {
    let (mut p, outer, inner, _) = nested(Direction::Ltr);
    let at = (50.0, 25.0);
    // Three lines of 16 DIPs a notch.
    assert_eq!(
        p.wheel(at, (0.0, 1.0), false).0[0],
        Event::Scroll(inner, (0.0, 48.0))
    );
    assert_eq!(
        p.wheel(at, (0.0, 1.0), false).0[0],
        Event::Scroll(inner, (0.0, 50.0))
    );
    assert_eq!(
        p.wheel(at, (0.0, 1.0), false).0[0],
        Event::Scroll(outer, (0.0, 48.0)),
        "at its end, the one around it"
    );
    assert_eq!(p.tree.scroll(outer).offset, (0.0, 48.0));
    // A touchpad's fraction of a notch.
    let (fine, _) = p.wheel((150.0, 90.0), (0.0, -0.25), false);
    assert_eq!(fine[0], Event::Scroll(outer, (0.0, 36.0)));
    // Sideways: nothing here scrolls that way.
    assert_eq!(p.wheel(at, (1.0, 0.0), false), (vec![], false));
    // Outside every scroll node.
    let (mut p, _) = buttons(1);
    assert_eq!(p.wheel((50.0, 10.0), (0.0, 1.0), false), (vec![], false));
}

#[test]
fn a_page_a_notch_sideways_wheels_and_right_to_left() {
    let (mut p, _, inner, _) = nested(Direction::Ltr);
    p.input.set_settings(Settings {
        wheel_lines: None,
        ..Settings::default()
    });
    assert_eq!(
        p.wheel((50.0, 25.0), (0.0, 1.0), false).0[0],
        Event::Scroll(inner, (0.0, 50.0)),
        "a page"
    );

    // A row 300 DIPs long in a viewport 100 wide that scrolls sideways.
    let row = |direction| {
        let mut tree = Tree::new();
        let scroll = tree.add(
            Kind::Scroll(ScrollAxis::Horizontal),
            Props::fixed(100.0, 20.0),
        );
        let row = tree.add(Kind::Stack(Stack::row()), Props::default());
        for _ in 0..3 {
            let id = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(100.0, 20.0))),
                Props::default(),
            );
            tree.append(row, id);
        }
        tree.append(scroll, row);
        tree.set_root(scroll);
        (Page::new(tree, &[], direction), scroll)
    };
    let (mut p, s) = row(Direction::Ltr);
    let at = p.centre(s);
    assert_eq!(
        p.wheel(at, (1.0, 0.0), false).0[0],
        Event::Scroll(s, (48.0, 0.0)),
        "tilted right"
    );
    assert_eq!(
        p.wheel(at, (0.0, 1.0), false).0[0],
        Event::Scroll(s, (96.0, 0.0)),
        "turned down: on"
    );
    assert_eq!(
        p.wheel(at, (0.0, -1.0), true).0[0],
        Event::Scroll(s, (48.0, 0.0)),
        "Shift: sideways"
    );

    let (mut p, s) = row(Direction::Rtl);
    let at = p.centre(s);
    assert_eq!(p.tree.absolute(s).x, 100.0, "on the right");
    assert_eq!(
        p.wheel(at, (1.0, 0.0), false),
        (vec![Event::Overscroll(s, (-48.0, 0.0))], true),
        "right to left, the right is the start: it pushes past it"
    );
    assert_eq!(
        p.wheel(at, (-1.0, 0.0), false).0[0],
        Event::Scroll(s, (48.0, 0.0))
    );
    assert_eq!(
        p.wheel(at, (0.0, 1.0), false).0[0],
        Event::Scroll(s, (96.0, 0.0)),
        "turned down: on"
    );
}

#[test]
fn tab_brings_a_node_out_of_view_into_view() {
    let (mut p, outer, inner, items) = nested(Direction::Ltr);
    p.tab();
    p.tab();
    assert_eq!(p.input.focused(), Some(items[1]));
    assert_eq!(p.tree.scroll(inner).offset, (0.0, 0.0), "already whole");
    // With room for its ring, 4 px out.
    let third = p.tab();
    assert_eq!(third[2], Event::Scroll(inner, (0.0, 14.0)), "{third:?}");
    assert_eq!(p.tree.scroll(inner).offset, (0.0, 14.0));
    p.tab();
    p.tab();
    assert_eq!(p.input.focused(), Some(items[4]));
    assert_eq!(
        p.tree.scroll(inner).offset,
        (0.0, 50.0),
        "as far as it goes"
    );
    let ring = p.input.ring().unwrap();
    assert_eq!(ring.rect, Rect::new(0.0, 30.0, 100.0, 20.0));
    assert_eq!(ring.clip, Rect::new(0.0, 0.0, 100.0, 50.0));
    // Round to the first: back to the top.
    let first = p.tab();
    assert!(
        first.contains(&Event::Scroll(inner, (0.0, 0.0))),
        "{first:?}"
    );
    assert_eq!(p.tree.scroll(outer).offset, (0.0, 0.0));
}

#[test]
fn a_new_layout_keeps_the_focus_and_moves_the_hover_with_the_content() {
    let (mut p, _, inner, items) = nested(Direction::Ltr);
    let at = (50.0, 10.0);
    assert_eq!(p.to(at), [Event::Hover(items[0], true)]);
    p.tab();
    let (events, _) = p.wheel(at, (0.0, 1.0), false);
    assert_eq!(
        events,
        [
            Event::Scroll(inner, (0.0, 48.0)),
            Event::Hover(items[0], false),
            Event::Hover(items[2], true),
        ],
        "y 10 is now 58 in the list"
    );
    assert_eq!(p.input.focused(), Some(items[0]), "the focus stays");
    // Its node gone, the focus goes.
    p.what.remove(&items[0]);
    assert_eq!(p.relayout(), [Event::Focus(items[0], false)]);
    assert_eq!(p.input.focused(), None);
}

/// A page's rail chooses the section in sight as the page is scrolled: the
/// keyboard's focus was on the one before, and was lost.
#[test]
fn the_focus_goes_along_with_a_groups_choice() {
    let (mut p, b) = buttons(4);
    let item = |chosen: bool| Interactive {
        focusable: chosen,
        group: Some(b[0]),
        ..button()
    };
    p.what.insert(b[1], item(true));
    p.what.insert(b[2], item(false));
    p.relayout();
    p.tab();
    p.tab();
    assert_eq!(p.input.focused(), Some(b[1]));
    p.what.insert(b[1], item(false));
    p.what.insert(b[2], item(true));
    let went = [Event::Focus(b[1], false), Event::Focus(b[2], true)];
    assert_eq!(p.relayout(), went);
    p.tab();
    assert_eq!(p.input.focused(), Some(b[3]));
}

#[test]
fn tab_goes_on_from_a_control_that_was_greyed_under_the_focus() {
    let grey = Interactive {
        enabled: false,
        ..button()
    };
    for (back, next) in [(false, 3), (true, 1)] {
        let (mut p, b) = buttons(4);
        for _ in 0..3 {
            p.tab();
        }
        p.what.insert(b[2], grey);
        assert_eq!(p.relayout(), [Event::Focus(b[2], false)]);
        let mods = if back { Mods::SHIFT } else { Mods::NONE };
        p.press(mods, Key::TAB);
        assert_eq!(p.input.focused(), Some(b[next]), "back: {back}");
    }
    // The last one greyed: round to the first.
    let (mut p, b) = buttons(2);
    p.tab();
    p.tab();
    p.what.insert(b[1], grey);
    p.relayout();
    p.tab();
    assert_eq!(p.input.focused(), Some(b[0]));
}

#[test]
fn the_cursor_is_the_pressed_or_hovered_nodes() {
    let (tree, b) = column(2);
    let link = Interactive {
        cursor: Cursor::Hand,
        ..button()
    };
    let text = Interactive {
        cursor: Cursor::Text,
        ..button()
    };
    let mut p = Page::new(tree, &[(b[0], link), (b[1], text)], Direction::Ltr);
    let (c0, c1) = (p.centre(b[0]), p.centre(b[1]));
    assert_eq!(p.input.cursor(), Cursor::Arrow);
    p.to(c0);
    assert_eq!(p.input.cursor(), Cursor::Hand);
    p.down(c0, 0);
    p.to(c1);
    assert_eq!(p.input.cursor(), Cursor::Hand, "the pressed node's");
    p.up(c1);
    assert_eq!(p.input.cursor(), Cursor::Text);
    p.input.pointer_leave();
    assert_eq!(p.input.cursor(), Cursor::Arrow);
}

#[test]
fn the_context_menu_is_asked_for_at_the_pointer_or_for_the_focus() {
    let (mut p, b) = buttons(2);
    let c1 = p.centre(b[1]);
    assert_eq!(
        p.input.context_menu(Some(c1)),
        [Event::ContextMenu(Some(b[1]), Some(c1))]
    );
    assert_eq!(p.input.context_menu(None), [Event::ContextMenu(None, None)]);
    p.tab();
    assert_eq!(
        p.input.context_menu(None),
        [Event::ContextMenu(Some(b[0]), None)]
    );
}
