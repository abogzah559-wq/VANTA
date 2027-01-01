//! Layout: each container, constraints, right-to-left mirroring, pixel
//! snapping and laying out only what changed; property tests for the
//! mirror, the snapping and incremental layout over random trees.

use std::rc::Rc;

use proptest::prelude::*;
use vanta_ui::layout::{
    snap, Align, Axis, Columns, Direction, Grid, GridCell, Insets, Justify, Kind, Leaf, NodeId,
    Props, Rect, ScrollAxis, Size, Stack, Track, Tree,
};

fn leaf(t: &mut Tree, w: f32, h: f32) -> NodeId {
    t.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), Props::default())
}

fn leaf_with(t: &mut Tree, w: f32, h: f32, props: Props) -> NodeId {
    t.add(Kind::Leaf(Leaf::Fixed(Size::new(w, h))), props)
}

/// Text-like: `natural` wide on one line of `line` height, wrapped to the
/// width it gets.
fn text(t: &mut Tree, natural: f32, line: f32) -> NodeId {
    let measure = Rc::new(move |space: Size| {
        let w = natural.min(space.w).max(1.0);
        Size::new(w, line * (natural / w).ceil())
    });
    t.add(Kind::Leaf(Leaf::Measured(measure)), Props::default())
}

fn node(t: &mut Tree, kind: Kind, children: &[NodeId]) -> NodeId {
    let n = t.add(kind, Props::default());
    for &c in children {
        t.append(n, c);
    }
    n
}

fn ltr(t: &mut Tree, w: f32, h: f32) {
    t.layout(Size::new(w, h), 1.0, Direction::Ltr);
}

#[test]
fn a_column_stacks_children_with_its_gap() {
    let mut t = Tree::new();
    let (a, b) = (leaf(&mut t, 50.0, 20.0), leaf(&mut t, 80.0, 30.0));
    let col = node(&mut t, Kind::Stack(Stack::column().gap(8.0)), &[a, b]);
    t.set_root(col);
    ltr(&mut t, 200.0, 100.0);
    // Stretched across by default.
    assert_eq!(t.frame(a), Rect::new(0.0, 0.0, 200.0, 20.0));
    assert_eq!(t.frame(b), Rect::new(0.0, 28.0, 200.0, 30.0));
}

#[test]
fn a_spacer_pushes_what_follows_to_the_end_edge() {
    let mut t = Tree::new();
    let a = leaf(&mut t, 40.0, 20.0);
    let gap = t.spacer();
    let b = leaf(&mut t, 30.0, 20.0);
    let row = node(
        &mut t,
        Kind::Stack(Stack::row().align(Align::Start)),
        &[a, gap, b],
    );
    t.set_root(row);
    ltr(&mut t, 300.0, 50.0);
    assert_eq!(t.frame(a), Rect::new(0.0, 0.0, 40.0, 20.0));
    assert_eq!(t.frame(b), Rect::new(270.0, 0.0, 30.0, 20.0));
    // Right to left: the first child is at the right edge.
    t.layout(Size::new(300.0, 50.0), 1.0, Direction::Rtl);
    assert_eq!(t.frame(a), Rect::new(260.0, 0.0, 40.0, 20.0));
    assert_eq!(t.frame(b), Rect::new(0.0, 0.0, 30.0, 20.0));
}

/// A settings page on a large screen: its groups beside each other, in
/// their order, no column much longer than the others.
#[test]
fn columns_are_as_many_as_there_is_room_for() {
    let mut t = Tree::new();
    let heights = [100.0, 300.0, 200.0, 50.0, 150.0, 100.0];
    let all: Vec<NodeId> = heights.iter().map(|h| leaf(&mut t, 80.0, *h)).collect();
    let columns = Columns {
        least: 400.0,
        largest: f32::INFINITY,
        most: 3,
        column_gap: 20.0,
        row_gap: 10.0,
    };
    let n = node(&mut t, Kind::Columns(columns), &all);
    let page = node(&mut t, Kind::Scroll(ScrollAxis::Vertical), &[n]);
    t.set_root(page);
    let at = |t: &Tree| -> Vec<(f32, f32)> {
        all.iter().map(|&n| (t.frame(n).x, t.frame(n).y)).collect()
    };
    // Room for one and a half.
    ltr(&mut t, 500.0, 400.0);
    let one = [0.0, 110.0, 420.0, 630.0, 690.0, 850.0];
    assert_eq!(at(&t), one.map(|y| (0.0, y)));
    assert!(all.iter().all(|&n| t.frame(n).w == 500.0));
    // Two, 490 wide: 410 and 530 high; the other ways are higher.
    ltr(&mut t, 1000.0, 400.0);
    let two = [
        (0.0, 0.0),
        (0.0, 110.0),
        (510.0, 0.0),
        (510.0, 210.0),
        (510.0, 270.0),
        (510.0, 430.0),
    ];
    assert_eq!(at(&t), two);
    assert!(all.iter().all(|&n| t.frame(n).w == 490.0));
    assert_eq!(t.frame(n).h, 530.0);
    // No more than three, however wide.
    ltr(&mut t, 3040.0, 400.0);
    let three = [
        (0.0, 0.0),
        (0.0, 110.0),
        (1020.0, 0.0),
        (1020.0, 210.0),
        (2040.0, 0.0),
        (2040.0, 160.0),
    ];
    assert_eq!(at(&t), three);
    // Right to left the first is at the right.
    t.layout(Size::new(1000.0, 400.0), 1.0, Direction::Rtl);
    assert_eq!(t.frame(all[0]).x, 510.0);
    assert_eq!(t.frame(all[5]).x, 0.0);
}

/// The Island page: its last group is higher than the rest together, and
/// the rest still uses the other two columns.
#[test]
fn no_column_is_left_empty_by_a_high_group() {
    let mut t = Tree::new();
    let heights = [30.0, 50.0, 80.0, 400.0];
    let all: Vec<NodeId> = heights.iter().map(|h| leaf(&mut t, 80.0, *h)).collect();
    let columns = Columns {
        least: 300.0,
        largest: f32::INFINITY,
        most: 3,
        column_gap: 20.0,
        row_gap: 10.0,
    };
    let n = node(&mut t, Kind::Columns(columns), &all);
    let page = node(&mut t, Kind::Scroll(ScrollAxis::Vertical), &[n]);
    t.set_root(page);
    ltr(&mut t, 940.0, 400.0);
    let at: Vec<(f32, f32)> = all.iter().map(|&n| (t.frame(n).x, t.frame(n).y)).collect();
    assert_eq!(at, [(0.0, 0.0), (0.0, 40.0), (320.0, 0.0), (640.0, 0.0)]);
}

#[test]
fn one_over_all_columns_has_the_others_begin_anew_under_it() {
    let mut t = Tree::new();
    let heights = [40.0, 100.0, 60.0, 30.0, 100.0];
    let all: Vec<NodeId> = heights.iter().map(|h| leaf(&mut t, 80.0, *h)).collect();
    for i in [0, 3] {
        let cell = GridCell::default().span(1, 9);
        t.set_props(
            all[i],
            Props {
                cell,
                ..Props::default()
            },
        );
    }
    let columns = Columns {
        least: 300.0,
        largest: f32::INFINITY,
        most: 3,
        column_gap: 20.0,
        row_gap: 10.0,
    };
    let n = node(&mut t, Kind::Columns(columns), &all);
    let page = node(&mut t, Kind::Scroll(ScrollAxis::Vertical), &[n]);
    t.set_root(page);
    ltr(&mut t, 620.0, 400.0);
    let frames: Vec<Rect> = all.iter().map(|&n| t.frame(n)).collect();
    assert_eq!(frames[0], Rect::new(0.0, 0.0, 620.0, 40.0));
    assert_eq!(frames[1], Rect::new(0.0, 50.0, 300.0, 100.0));
    assert_eq!(frames[2], Rect::new(320.0, 50.0, 300.0, 60.0));
    assert_eq!(frames[3], Rect::new(0.0, 160.0, 620.0, 30.0));
    assert_eq!(frames[4], Rect::new(0.0, 200.0, 300.0, 100.0));
}

#[test]
fn flexible_children_share_the_free_space_by_their_factor() {
    let mut t = Tree::new();
    let fixed = leaf(&mut t, 100.0, 10.0);
    let one = leaf_with(&mut t, 0.0, 10.0, Props::flex(1.0));
    let two = leaf_with(&mut t, 0.0, 10.0, Props::flex(2.0));
    let row = node(
        &mut t,
        Kind::Stack(Stack::row().gap(10.0)),
        &[fixed, one, two],
    );
    t.set_root(row);
    ltr(&mut t, 400.0, 10.0);
    // 400 - 100 - 2 gaps = 280, split 1:2.
    assert_eq!(t.frame(one).w.round(), 93.0);
    assert_eq!(t.frame(two).w.round(), 187.0);
    assert_eq!(t.frame(two).x + t.frame(two).w, 400.0);
}

#[test]
fn justify_places_the_free_space() {
    for (justify, xs) in [
        (Justify::Start, [0.0, 30.0]),
        (Justify::Center, [35.0, 65.0]),
        (Justify::End, [70.0, 100.0]),
        (Justify::SpaceBetween, [0.0, 100.0]),
    ] {
        let mut t = Tree::new();
        let (a, b) = (leaf(&mut t, 30.0, 10.0), leaf(&mut t, 30.0, 10.0));
        let row = node(&mut t, Kind::Stack(Stack::row().justify(justify)), &[a, b]);
        t.set_root(row);
        ltr(&mut t, 130.0, 10.0);
        assert_eq!([t.frame(a).x, t.frame(b).x], xs, "{justify:?}");
    }
}

#[test]
fn children_align_across_the_stack_and_may_override_it() {
    let mut t = Tree::new();
    let a = leaf(&mut t, 20.0, 10.0);
    let b = leaf_with(&mut t, 20.0, 10.0, Props::aligned(Align::Start, Align::End));
    let row = node(
        &mut t,
        Kind::Stack(Stack::row().align(Align::Center)),
        &[a, b],
    );
    t.set_root(row);
    ltr(&mut t, 100.0, 50.0);
    assert_eq!(t.frame(a).y, 20.0);
    assert_eq!(t.frame(b).y, 40.0);
}

#[test]
fn a_wrapping_row_starts_a_new_line_when_full() {
    let mut t = Tree::new();
    let chips: Vec<NodeId> = (0..5).map(|_| leaf(&mut t, 40.0, 20.0)).collect();
    let row = node(
        &mut t,
        Kind::Stack(Stack::row().gap(10.0).wrap(6.0).align(Align::Start)),
        &chips,
    );
    t.set_root(row);
    ltr(&mut t, 145.0, 200.0);
    // Three fit (40+10+40+10+40 = 140), then a new line.
    let at: Vec<(f32, f32)> = chips
        .iter()
        .map(|&c| (t.frame(c).x, t.frame(c).y))
        .collect();
    assert_eq!(
        at,
        [
            (0.0, 0.0),
            (50.0, 0.0),
            (100.0, 0.0),
            (0.0, 26.0),
            (50.0, 26.0)
        ]
    );
}

#[test]
fn a_grid_sizes_fixed_auto_and_flexible_tracks() {
    let mut t = Tree::new();
    let label = leaf_with(&mut t, 70.0, 20.0, Props::in_cell(GridCell::at(0, 0)));
    let value = leaf_with(&mut t, 10.0, 30.0, Props::in_cell(GridCell::at(0, 1)));
    let icon = leaf_with(&mut t, 16.0, 16.0, Props::in_cell(GridCell::at(0, 2)));
    let wide = leaf_with(
        &mut t,
        10.0,
        12.0,
        Props::in_cell(GridCell::at(1, 0).span(1, 3)),
    );
    let grid = node(
        &mut t,
        Kind::Grid(
            Grid::new(vec![Track::Auto, Track::Flex(1.0), Track::Fixed(24.0)]).gaps(8.0, 4.0),
        ),
        &[label, value, icon, wide],
    );
    t.set_root(grid);
    ltr(&mut t, 300.0, 200.0);
    assert_eq!(t.frame(label), Rect::new(0.0, 0.0, 70.0, 30.0));
    // 300 - 70 - 24 - 2 gaps.
    assert_eq!(t.frame(value), Rect::new(78.0, 0.0, 190.0, 30.0));
    assert_eq!(t.frame(icon), Rect::new(276.0, 0.0, 24.0, 30.0));
    assert_eq!(t.frame(wide), Rect::new(0.0, 34.0, 300.0, 12.0));
    // Right to left: the first column is at the right.
    t.layout(Size::new(300.0, 200.0), 1.0, Direction::Rtl);
    assert_eq!(t.frame(label), Rect::new(230.0, 0.0, 70.0, 30.0));
    assert_eq!(t.frame(icon), Rect::new(0.0, 0.0, 24.0, 30.0));
}

#[test]
fn a_grid_row_grows_with_text_wrapped_to_its_column() {
    let mut t = Tree::new();
    let words = text(&mut t, 250.0, 20.0);
    t.set_props(words, Props::in_cell(GridCell::at(0, 0)));
    let grid = node(
        &mut t,
        Kind::Grid(Grid::new(vec![Track::Fixed(100.0)])),
        &[words],
    );
    t.set_root(grid);
    ltr(&mut t, 400.0, 400.0);
    // 250 wide in 100: three lines.
    assert_eq!(t.frame(words), Rect::new(0.0, 0.0, 100.0, 60.0));
}

#[test]
fn an_overlay_aligns_each_child_in_the_whole_box() {
    let mut t = Tree::new();
    let card = leaf(&mut t, 200.0, 100.0);
    let badge = leaf_with(&mut t, 16.0, 16.0, Props::aligned(Align::End, Align::Start));
    let o = node(&mut t, Kind::Overlay, &[card, badge]);
    t.set_props(o, Props::aligned(Align::Start, Align::Start));
    let root = node(&mut t, Kind::Overlay, &[o]);
    t.set_root(root);
    ltr(&mut t, 500.0, 500.0);
    assert_eq!(t.frame(o), Rect::new(0.0, 0.0, 200.0, 100.0));
    assert_eq!(t.frame(badge), Rect::new(184.0, 0.0, 16.0, 16.0));
    // The end edge is the left one right to left.
    t.layout(Size::new(500.0, 500.0), 1.0, Direction::Rtl);
    assert_eq!(t.frame(o).x, 300.0);
    assert_eq!(t.frame(badge).x, 0.0);
}

#[test]
fn padding_start_and_end_follow_the_direction() {
    let mut t = Tree::new();
    let a = leaf(&mut t, 10.0, 10.0);
    let p = node(
        &mut t,
        Kind::Padding(Insets {
            start: 30.0,
            top: 5.0,
            end: 10.0,
            bottom: 0.0,
        }),
        &[a],
    );
    t.set_root(p);
    ltr(&mut t, 100.0, 50.0);
    assert_eq!(t.frame(a), Rect::new(30.0, 5.0, 60.0, 45.0));
    t.layout(Size::new(100.0, 50.0), 1.0, Direction::Rtl);
    assert_eq!(t.frame(a), Rect::new(10.0, 5.0, 60.0, 45.0));
}

#[test]
fn a_scroll_shows_its_content_from_the_offset_and_clamps_it() {
    let mut t = Tree::new();
    let rows: Vec<NodeId> = (0..10).map(|_| leaf(&mut t, 50.0, 40.0)).collect();
    let list = node(&mut t, Kind::Stack(Stack::column()), &rows);
    let scroll = node(&mut t, Kind::Scroll(ScrollAxis::Vertical), &[list]);
    t.set_root(scroll);
    ltr(&mut t, 120.0, 100.0);
    let s = t.scroll(scroll);
    assert_eq!(
        (s.extent, s.viewport),
        (Size::new(120.0, 400.0), Size::new(120.0, 100.0))
    );
    t.scroll_to(scroll, (0.0, 150.0));
    ltr(&mut t, 120.0, 100.0);
    assert_eq!(t.frame(list), Rect::new(0.0, -150.0, 120.0, 400.0));
    assert_eq!(t.absolute(rows[4]).y, 10.0);
    t.scroll_to(scroll, (0.0, 1000.0));
    ltr(&mut t, 120.0, 100.0);
    assert_eq!(t.scroll(scroll).offset, (0.0, 300.0));
}

#[test]
fn a_horizontal_scroll_starts_at_the_start_edge_right_to_left() {
    let mut t = Tree::new();
    let wide = leaf(&mut t, 500.0, 20.0);
    let scroll = node(&mut t, Kind::Scroll(ScrollAxis::Horizontal), &[wide]);
    t.set_root(scroll);
    t.layout(Size::new(200.0, 20.0), 1.0, Direction::Rtl);
    // Offset 0 shows the start of the content, which is its right end.
    assert_eq!(t.absolute(wide), Rect::new(-300.0, 0.0, 500.0, 20.0));
    t.scroll_to(scroll, (300.0, 0.0));
    t.layout(Size::new(200.0, 20.0), 1.0, Direction::Rtl);
    assert_eq!(t.absolute(wide).x, 0.0);
}

#[test]
fn minimum_and_maximum_sizes_hold() {
    let mut t = Tree::new();
    let small = leaf_with(
        &mut t,
        5.0,
        5.0,
        Props {
            min: Size::new(44.0, 24.0),
            ..Props::default()
        },
    );
    let big = leaf_with(
        &mut t,
        10.0,
        10.0,
        Props {
            max: Size::new(80.0, 30.0),
            ..Props::default()
        },
    );
    let col = node(&mut t, Kind::Stack(Stack::column()), &[small, big]);
    t.set_root(col);
    ltr(&mut t, 200.0, 200.0);
    assert_eq!(t.frame(small).h, 24.0);
    assert_eq!(t.frame(small).w, 200.0);
    // Stretched only up to its maximum, from the start edge.
    assert_eq!(t.frame(big), Rect::new(0.0, 24.0, 80.0, 10.0));
}

#[test]
fn edges_land_on_pixels_and_neighbours_share_them() {
    let mut t = Tree::new();
    let parts: Vec<NodeId> = (0..7).map(|_| leaf(&mut t, 10.3, 10.0)).collect();
    let row = node(&mut t, Kind::Stack(Stack::row()), &parts);
    t.set_root(row);
    let scale = 1.5;
    t.layout(Size::new(300.0, 40.0), scale, Direction::Ltr);
    for pair in parts.windows(2) {
        let (a, b) = (t.absolute(pair[0]), t.absolute(pair[1]));
        assert!((a.x + a.w - b.x).abs() < 1e-4, "{a:?} then {b:?}");
    }
    for &p in &parts {
        let r = t.absolute(p);
        for edge in [r.x, r.x + r.w] {
            let px = edge * scale;
            assert!((px - px.round()).abs() < 1e-3, "{edge} DIPs is {px} px");
        }
    }
}

#[test]
fn snapping_never_leaves_text_less_room_than_it_measured() {
    // A sentence 462.56 DIPs wide, centred in a column (as an empty
    // state's): snapped edges must not wrap it, whatever the scale.
    for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25] {
        let mut t = Tree::new();
        let words = text(&mut t, 462.56, 20.0);
        let button = leaf(&mut t, 110.0, 32.0);
        let middle = t.add(
            Kind::Stack(Stack::column().gap(16.0).align(Align::Center)),
            Props::aligned(Align::Center, Align::Start),
        );
        t.append(middle, words);
        t.append(middle, button);
        let card = node(&mut t, Kind::Padding(Insets::all(20.3)), &[middle]);
        t.set_root(card);
        t.layout(Size::new(1056.0, 400.0), scale, Direction::Ltr);
        let w = t.absolute(words);
        assert_eq!(w.h, 20.0, "wrapped at {scale}: {w:?}");
        assert!(w.w >= 462.56, "{scale}: {w:?}");
        // The button follows the one line, inside the column.
        let b = t.absolute(button);
        assert!(b.y + b.h <= t.absolute(middle).y + t.absolute(middle).h + 1e-3);
        for edge in [w.x, w.x + w.w, w.y, w.y + w.h] {
            let px = edge * scale;
            assert!((px - px.round()).abs() < 1e-3, "{edge} DIPs is {px} px");
        }
    }
}

/// Three columns of 30 rows.
fn big_tree(t: &mut Tree) -> Vec<Vec<NodeId>> {
    let mut columns = Vec::new();
    let mut nodes = Vec::new();
    for _ in 0..3 {
        let rows: Vec<NodeId> = (0..30).map(|_| leaf(t, 100.0, 20.0)).collect();
        nodes.push(node(t, Kind::Stack(Stack::column().gap(4.0)), &rows));
        columns.push(rows);
    }
    let root = node(t, Kind::Stack(Stack::row().gap(16.0)), &nodes);
    t.set_root(root);
    columns
}

#[test]
fn only_what_changed_is_laid_out_again() {
    let mut t = Tree::new();
    let columns = big_tree(&mut t);
    ltr(&mut t, 1000.0, 1000.0);
    // The first time: every node, and each row twice (unbounded, for the
    // row of columns' natural size, then at its column's width).
    assert_eq!(t.measured(), 94 + 90);
    t.take_changed();

    ltr(&mut t, 1000.0, 1000.0);
    assert_eq!(t.measured(), 0, "nothing changed");
    assert!(t.take_changed().is_empty());

    // One row grows: its two ancestors are measured, and the row itself
    // twice (unbounded, then at its width); it and the rows below it in its
    // column move.
    t.set_kind(
        columns[1][27],
        Kind::Leaf(Leaf::Fixed(Size::new(100.0, 50.0))),
    );
    ltr(&mut t, 1000.0, 1000.0);
    assert_eq!(t.measured(), 4);
    let changed = t.take_changed();
    assert_eq!(changed.len(), 3, "{changed:?}");
    assert!(changed.contains(&columns[1][28]) && changed.contains(&columns[1][29]));
}

#[test]
fn a_node_comes_before_what_it_holds_and_what_follows_it() {
    let mut t = Tree::new();
    let (a, b, c) = (
        leaf(&mut t, 1.0, 1.0),
        leaf(&mut t, 1.0, 1.0),
        leaf(&mut t, 1.0, 1.0),
    );
    let left = node(&mut t, Kind::Overlay, &[a, b]);
    let right = node(&mut t, Kind::Overlay, &[c]);
    let root = node(&mut t, Kind::Overlay, &[left, right]);
    t.set_root(root);
    let order = [root, left, a, b, right, c];
    for (i, &x) in order.iter().enumerate() {
        for (k, &y) in order.iter().enumerate() {
            assert_eq!(t.is_before(x, y), i < k, "{i} and {k}");
        }
    }
    // Out of the tree: before nothing in it, and nothing before it.
    let out = leaf(&mut t, 1.0, 1.0);
    assert!(!t.is_before(out, a) && !t.is_before(a, out));
}

#[test]
fn a_removed_node_s_id_is_not_reused_by_mistake() {
    let mut t = Tree::new();
    let a = leaf(&mut t, 1.0, 1.0);
    t.remove(a);
    let b = leaf(&mut t, 1.0, 1.0);
    assert!(!t.contains(a));
    assert!(t.contains(b));
    assert_ne!(a, b);
}

#[test]
fn a_node_is_attached_while_it_is_under_the_root() {
    let mut t = Tree::new();
    let a = leaf(&mut t, 1.0, 1.0);
    let panel = node(&mut t, Kind::Stack(Stack::column()), &[a]);
    let root = node(&mut t, Kind::Stack(Stack::column()), &[]);
    t.set_root(root);
    assert!(t.attached(root));
    assert!(!t.attached(panel) && !t.attached(a));
    t.append(root, panel);
    assert!(t.attached(panel) && t.attached(a));
    t.detach(panel);
    assert!(!t.attached(a) && t.contains(a));
}

/// A bar 1000 wide, 48 high, with parts these wide: where they stand.
fn sides(widths: [f32; 3], direction: Direction) -> [Rect; 3] {
    let mut t = Tree::new();
    let parts = widths.map(|w| leaf(&mut t, w, 20.0));
    let bar = node(&mut t, Kind::Sides(12.0), &parts);
    t.set_root(bar);
    t.layout(Size::new(1000.0, 48.0), 1.0, direction);
    parts.map(|p| t.frame(p))
}

#[test]
fn a_bars_middle_moves_only_as_far_as_its_sides_push_it() {
    let at = |x: f32, w: f32| Rect::new(x, 0.0, w, 48.0);
    // In the middle of the whole bar, however wide the sides are.
    assert_eq!(
        sides([100.0, 200.0, 300.0], Direction::Ltr),
        [at(0.0, 100.0), at(400.0, 200.0), at(700.0, 300.0)]
    );
    // Too wide for the middle: kept its distance from the end.
    assert_eq!(
        sides([100.0, 500.0, 300.0], Direction::Ltr),
        [at(0.0, 100.0), at(188.0, 500.0), at(700.0, 300.0)]
    );
    // Pushed by the start.
    assert_eq!(
        sides([400.0, 300.0, 100.0], Direction::Ltr)[1],
        at(412.0, 300.0)
    );
    // A side that shows nothing keeps it from nothing.
    assert_eq!(
        sides([0.0, 900.0, 100.0], Direction::Ltr)[1],
        at(0.0, 900.0)
    );
    // No room for all: it starts after the first.
    assert_eq!(
        sides([200.0, 900.0, 100.0], Direction::Ltr)[1],
        at(212.0, 900.0)
    );
    // The mirror in a right-to-left bar.
    assert_eq!(
        sides([100.0, 500.0, 300.0], Direction::Rtl),
        [at(900.0, 100.0), at(312.0, 500.0), at(0.0, 300.0)]
    );
}

// ---- property tests over random trees ----

#[derive(Clone, Debug)]
enum Spec {
    Leaf {
        size: (f32, f32),
        props: Props,
        wraps: bool,
    },
    Stack(Stack, Props, Vec<Spec>),
    Grid(Grid, Vec<Spec>),
    Columns(Columns, Vec<Spec>),
    Overlay(Vec<Spec>),
    Sides(f32, Vec<Spec>),
    Padding(Insets, Vec<Spec>),
    Scroll(ScrollAxis, (f32, f32), Box<Spec>),
}

fn align() -> impl Strategy<Value = Align> {
    prop_oneof![
        Just(Align::Start),
        Just(Align::Center),
        Just(Align::End),
        Just(Align::Stretch)
    ]
}

fn props() -> impl Strategy<Value = Props> {
    (
        prop_oneof![3 => Just(0.0_f32), 1 => 0.5_f32..3.0],
        proptest::option::of((align(), align())),
        proptest::option::of((0.0_f32..60.0, 0.0_f32..60.0)),
        proptest::option::of((40.0_f32..400.0, 40.0_f32..400.0)),
        (0_usize..3, 0_usize..4, 1_usize..3, 1_usize..3),
    )
        .prop_map(|(flex, align, min, max, (row, column, rs, cs))| Props {
            min: min.map_or(Size::ZERO, |(w, h)| Size::new(w, h)),
            max: max.map_or(Size::INFINITE, |(w, h)| Size::new(w, h)),
            flex,
            align,
            cell: GridCell::at(row, column).span(rs, cs),
        })
}

fn spec() -> impl Strategy<Value = Spec> {
    let leaf = ((0.0_f32..240.0, 0.0_f32..120.0), props(), any::<bool>())
        .prop_map(|(size, props, wraps)| Spec::Leaf { size, props, wraps });
    leaf.prop_recursive(4, 48, 5, |inner| {
        let children = proptest::collection::vec(inner.clone(), 0..5);
        let track = prop_oneof![
            (4.0_f32..120.0).prop_map(Track::Fixed),
            Just(Track::Auto),
            (0.5_f32..3.0).prop_map(Track::Flex)
        ];
        prop_oneof![
            (
                prop_oneof![Just(Axis::Horizontal), Just(Axis::Vertical)],
                0.0_f32..24.0,
                prop_oneof![
                    Just(Justify::Start),
                    Just(Justify::Center),
                    Just(Justify::End),
                    Just(Justify::SpaceBetween)
                ],
                align(),
                proptest::option::of(0.0_f32..16.0),
                props(),
                children.clone(),
            )
                .prop_map(|(axis, gap, justify, align, wrap, props, c)| {
                    let mut s = Stack::new(axis).gap(gap).justify(justify).align(align);
                    if let Some(line_gap) = wrap {
                        s = s.wrap(line_gap);
                    }
                    Spec::Stack(s, props, c)
                }),
            (
                proptest::collection::vec(track.clone(), 1..4),
                proptest::collection::vec(track, 0..3),
                (0.0_f32..16.0, 0.0_f32..16.0),
                children.clone(),
            )
                .prop_map(|(columns, rows, (cg, rg), c)| Spec::Grid(
                    Grid::new(columns).rows(rows).gaps(cg, rg),
                    c
                )),
            (
                (20.0_f32..300.0, 1_usize..5),
                (0.0_f32..16.0, 0.0_f32..16.0),
                children.clone(),
            )
                .prop_map(|((least, most), (column_gap, row_gap), c)| {
                    let columns = Columns {
                        least,
                        largest: f32::INFINITY,
                        most,
                        column_gap,
                        row_gap,
                    };
                    Spec::Columns(columns, c)
                }),
            children.clone().prop_map(Spec::Overlay),
            (0.0_f32..24.0, children.clone()).prop_map(|(gap, c)| Spec::Sides(gap, c)),
            (
                (0.0_f32..24.0, 0.0_f32..24.0, 0.0_f32..24.0, 0.0_f32..24.0),
                children,
            )
                .prop_map(|((s, t, e, b), c)| Spec::Padding(
                    Insets {
                        start: s,
                        top: t,
                        end: e,
                        bottom: b,
                    },
                    c
                )),
            (
                prop_oneof![
                    Just(ScrollAxis::Vertical),
                    Just(ScrollAxis::Horizontal),
                    Just(ScrollAxis::Both)
                ],
                (0.0_f32..300.0, 0.0_f32..300.0),
                inner,
            )
                .prop_map(|(axis, offset, c)| Spec::Scroll(axis, offset, Box::new(c))),
        ]
    })
}

/// Builds `spec`; every node is listed in `all` (depth first), leaves also
/// in `leaves`.
fn build(t: &mut Tree, spec: &Spec, all: &mut Vec<NodeId>, leaves: &mut Vec<NodeId>) -> NodeId {
    let (id, children): (NodeId, Vec<&Spec>) = match spec {
        Spec::Leaf { size, props, wraps } => {
            let (w, h) = *size;
            let kind = if *wraps {
                let measure = Rc::new(move |space: Size| {
                    let width = w.min(space.w).max(1.0);
                    Size::new(width, h.max(1.0) * (w / width).ceil())
                });
                Kind::Leaf(Leaf::Measured(measure))
            } else {
                Kind::Leaf(Leaf::Fixed(Size::new(w, h)))
            };
            let id = t.add(kind, *props);
            leaves.push(id);
            (id, Vec::new())
        }
        Spec::Stack(s, props, c) => (t.add(Kind::Stack(*s), *props), c.iter().collect()),
        Spec::Grid(g, c) => (
            t.add(Kind::Grid(g.clone()), Props::default()),
            c.iter().collect(),
        ),
        Spec::Columns(g, c) => (
            t.add(Kind::Columns(*g), Props::default()),
            c.iter().collect(),
        ),
        Spec::Overlay(c) => (t.add(Kind::Overlay, Props::default()), c.iter().collect()),
        Spec::Sides(gap, c) => (
            t.add(Kind::Sides(*gap), Props::default()),
            c.iter().collect(),
        ),
        Spec::Padding(i, c) => (
            t.add(Kind::Padding(*i), Props::default()),
            c.iter().collect(),
        ),
        Spec::Scroll(axis, offset, c) => {
            let id = t.add(Kind::Scroll(*axis), Props::default());
            t.scroll_to(id, *offset);
            (id, vec![c.as_ref()])
        }
    };
    all.push(id);
    for c in children {
        let child = build(t, c, all, leaves);
        t.append(id, child);
    }
    id
}

fn scale() -> impl Strategy<Value = f32> {
    prop_oneof![
        Just(1.0_f32),
        Just(1.25),
        Just(1.5),
        Just(1.75),
        Just(2.0),
        Just(0.85),
        Just(1.275),
        Just(2.25)
    ]
}

fn viewport() -> impl Strategy<Value = Size> {
    (100.0_f32..1600.0, 100.0_f32..1000.0).prop_map(|(w, h)| Size::new(w, h))
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * (1.0 + a.abs().max(b.abs()))
}

// 256 cases each by default; `PROPTEST_CASES` sets more.
proptest! {
    /// Right to left is the mirror of left to right: same sizes and rows,
    /// x reflected in the root.
    #[test]
    fn right_to_left_mirrors_left_to_right(s in spec(), vp in viewport(), scale in scale()) {
        let (mut l, mut r) = (Tree::new(), Tree::new());
        let (mut ln, mut rn) = (Vec::new(), Vec::new());
        let lroot = build(&mut l, &s, &mut ln, &mut Vec::new());
        let rroot = build(&mut r, &s, &mut rn, &mut Vec::new());
        l.set_root(lroot);
        r.set_root(rroot);
        l.layout(vp, scale, Direction::Ltr);
        r.layout(vp, scale, Direction::Rtl);
        let width = snap(vp.w, scale);
        for (&a, &b) in ln.iter().zip(&rn) {
            let (fl, fr) = (l.absolute(a), r.absolute(b));
            prop_assert!(near(fr.x, width - fl.x - fl.w), "x: {fl:?} / {fr:?}");
            prop_assert!(near(fr.y, fl.y) && near(fr.w, fl.w) && near(fr.h, fl.h), "{fl:?} / {fr:?}");
        }
    }

    /// Every edge is on a physical pixel.
    #[test]
    fn every_edge_is_on_a_pixel(s in spec(), vp in viewport(), scale in scale(), rtl in any::<bool>()) {
        let mut t = Tree::new();
        let mut nodes = Vec::new();
        let root = build(&mut t, &s, &mut nodes, &mut Vec::new());
        t.set_root(root);
        t.layout(vp, scale, if rtl { Direction::Rtl } else { Direction::Ltr });
        for &n in &nodes {
            let r = t.absolute(n);
            for edge in [r.x, r.y, r.x + r.w, r.y + r.h] {
                let px = edge * scale;
                prop_assert!((px - px.round()).abs() < 2e-3 * (1.0 + px.abs() / 1000.0), "{edge} → {px} px in {r:?}");
            }
        }
    }

    /// Laying out again after a change gives what a fresh tree gives.
    #[test]
    fn laying_out_only_what_changed_matches_a_fresh_layout(
        s in spec(),
        vp in viewport(),
        scale in scale(),
        pick in any::<prop::sample::Index>(),
        size in (0.0_f32..240.0, 0.0_f32..120.0),
        vp2 in viewport(),
    ) {
        let mut t = Tree::new();
        let (mut nodes, mut leaves) = (Vec::new(), Vec::new());
        let root = build(&mut t, &s, &mut nodes, &mut leaves);
        t.set_root(root);
        t.layout(vp, scale, Direction::Ltr);
        // Change one leaf (if there is one) and the viewport.
        if !leaves.is_empty() {
            let leaf = leaves[pick.index(leaves.len())];
            t.set_kind(leaf, Kind::Leaf(Leaf::Fixed(Size::new(size.0, size.1))));
        }
        t.layout(vp2, scale, Direction::Ltr);

        let mut fresh = Tree::new();
        let (mut fnodes, mut fleaves) = (Vec::new(), Vec::new());
        let froot = build(&mut fresh, &s, &mut fnodes, &mut fleaves);
        if !fleaves.is_empty() {
            let fleaf = fleaves[pick.index(fleaves.len())];
            fresh.set_kind(fleaf, Kind::Leaf(Leaf::Fixed(Size::new(size.0, size.1))));
        }
        fresh.set_root(froot);
        fresh.layout(vp2, scale, Direction::Ltr);
        for (&a, &b) in nodes.iter().zip(&fnodes) {
            prop_assert_eq!(t.frame(a), fresh.frame(b));
        }
    }
}
