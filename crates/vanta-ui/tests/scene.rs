//! A layout tree shown with visuals on the real compositor: the visuals sit
//! where the layout puts them, a right-to-left layout moves them to their
//! mirrored places, a layout that changed nothing writes nothing, a node put
//! in the tree is drawn under what follows it there, and a node set to
//! animate springs to its new place.

mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta_ui::layout::{Direction, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use vanta_ui::motion::MOVE;
use vanta_ui::scene::Scene;
use vanta_ui::surface::ui_color;
use vanta_ui::tokens::{Color, Theme, ACCENT_DEFAULT, BG_RAISED};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Interface;
use windows::Foundation::Size as WinSize;
use windows::UI::Composition::{ContainerVisual, Visual};

fn near(got: [u8; 3], want: Color) -> bool {
    let want = [want.r, want.g, want.b].map(|v| (v * 255.0).round() as i32);
    got.iter()
        .zip(want)
        .all(|(&g, w)| (i32::from(g) - w).abs() <= 2)
}

fn card(t: &mut Tree) -> NodeId {
    t.add(
        Kind::Leaf(Leaf::Fixed(Size::new(120.0, 80.0))),
        Props::fixed(120.0, 80.0),
    )
}

#[test]
fn visuals_follow_the_layout_and_its_mirror() {
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui scene test",
            size: (400.0, 200.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let mut tree = Tree::new();
    let (a, b) = (card(&mut tree), card(&mut tree));
    let row = tree.add(Kind::Stack(Stack::row().gap(16.0)), Props::default());
    tree.append(row, a);
    tree.append(row, b);
    let root = tree.add(Kind::Padding(Insets::all(20.0)), Props::default());
    tree.append(root, row);
    tree.set_root(root);

    let (w, h) = window.size();
    let scale = window.scale();
    tree.layout(Size::new(w, h), scale, Direction::Ltr);

    let surface = ui
        .surfaces()
        .create(
            WinSize {
                Width: 120.0,
                Height: 80.0,
            },
            scale,
            common::card(Theme::Dark),
        )
        .unwrap();
    let first = ui.compositor().CreateSpriteVisual().unwrap();
    first.SetBrush(surface.brush()).unwrap();
    let second = ui.compositor().CreateSpriteVisual().unwrap();
    second
        .SetBrush(
            &ui.compositor()
                .CreateColorBrushWithColor(ui_color(ACCENT_DEFAULT))
                .unwrap(),
        )
        .unwrap();
    let mut scene = Scene::new(window.root().clone());
    scene
        .show(&tree, a, &first.cast::<ContainerVisual>().unwrap())
        .unwrap();
    scene
        .show(&tree, b, &second.cast::<ContainerVisual>().unwrap())
        .unwrap();
    scene.apply(&mut tree).unwrap();

    let check = |tree: &Tree| {
        ui.run_until(|| false, Duration::from_millis(400)).unwrap();
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        let middle = |n: NodeId| {
            let r = tree.absolute(n);
            image.rgb(
                ((r.x + r.w / 2.0) * scale) as i32,
                ((r.y + r.h / 2.0) * scale) as i32,
            )
        };
        assert!(
            near(middle(a), BG_RAISED.get(Theme::Dark)),
            "{:?}",
            middle(a)
        );
        assert!(near(middle(b), ACCENT_DEFAULT), "{:?}", middle(b));
    };
    check(&tree);
    assert!(tree.absolute(a).x < tree.absolute(b).x);

    tree.layout(Size::new(w, h), scale, Direction::Rtl);
    assert_eq!(scene.apply(&mut tree).unwrap(), 2);
    assert!(tree.absolute(a).x > tree.absolute(b).x, "mirrored");
    check(&tree);

    tree.layout(Size::new(w, h), scale, Direction::Rtl);
    assert_eq!(scene.apply(&mut tree).unwrap(), 0, "nothing changed");
}

#[test]
fn a_node_shown_out_of_the_tree_goes_where_it_is_put_in() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui scene test",
            size: (500.0, 300.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    // A column with a card, and a panel out of the tree (a collapsed
    // disclosure's), shown before it is put in the column.
    let mut tree = Tree::new();
    let a = card(&mut tree);
    let panel = card(&mut tree);
    let column = tree.add(Kind::Stack(Stack::column().gap(16.0)), Props::default());
    tree.append(column, a);
    let root = tree.add(Kind::Padding(Insets::all(20.0)), Props::default());
    tree.append(root, column);
    tree.set_root(root);
    let (w, h) = window.size();
    let (viewport, scale) = (Size::new(w, h), window.scale());
    tree.layout(viewport, scale, Direction::Ltr);

    let c = ui.compositor();
    let held = c.CreateContainerVisual().unwrap();
    let plate = |colour: Color| {
        let s = c.CreateSpriteVisual().unwrap();
        s.SetBrush(&c.CreateColorBrushWithColor(ui_color(colour)).unwrap())
            .unwrap();
        s.cast::<ContainerVisual>().unwrap()
    };
    let (first, second) = (plate(BG_RAISED.get(Theme::Dark)), plate(ACCENT_DEFAULT));
    let mut scene = Scene::new(window.root().clone());
    scene.show(&tree, column, &held).unwrap();
    scene.show(&tree, a, &first).unwrap();
    scene.show(&tree, panel, &second).unwrap();
    scene.apply(&mut tree).unwrap();
    let accent_at = |x: f32, y: f32| {
        ui.run_until(|| false, Duration::from_millis(300)).unwrap();
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        near(
            image.rgb((x * scale) as i32, (y * scale) as i32),
            ACCENT_DEFAULT,
        )
    };
    assert!(
        second.Parent().is_err(),
        "out of the tree: out of the scene"
    );
    assert!(!accent_at(80.0, 156.0), "drawn while out of the tree");

    // Put in the column under the card: it goes in the column's visual.
    tree.append(column, panel);
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    assert!(
        second.Parent().is_ok_and(|p| p == held),
        "not in the column"
    );
    let at = second.Offset().unwrap();
    assert_eq!((at.X, at.Y), (0.0, 96.0));
    assert!(accent_at(80.0, 156.0), "not under the card");

    // The column moves (as content scrolls): the panel goes with it.
    tree.set_kind(
        root,
        Kind::Padding(Insets {
            start: 220.0,
            ..Insets::all(20.0)
        }),
    );
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    assert!(accent_at(280.0, 156.0), "left behind");

    // Taken out again: out of the scene.
    tree.detach(panel);
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    assert!(second.Parent().is_err(), "still in the scene");
    assert!(!accent_at(280.0, 156.0), "still drawn");
}

#[test]
fn a_node_put_in_the_tree_is_drawn_under_what_follows_it() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui scene test",
            size: (300.0, 200.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    // Pages under a layer (a dialog's), one page shown at a time.
    let mut tree = Tree::new();
    let (one, two, over) = (card(&mut tree), card(&mut tree), card(&mut tree));
    let pages = tree.add(Kind::Overlay, Props::default());
    tree.append(pages, one);
    let layer = tree.add(Kind::Overlay, Props::default());
    tree.append(layer, over);
    let root = tree.add(Kind::Overlay, Props::default());
    tree.append(root, pages);
    tree.append(root, layer);
    tree.set_root(root);
    let (w, h) = window.size();
    let (viewport, scale) = (Size::new(w, h), window.scale());
    tree.layout(viewport, scale, Direction::Ltr);

    let c = ui.compositor();
    let plate = || c.CreateContainerVisual().unwrap();
    let (first, second, above) = (plate(), plate(), plate());
    let mut scene = Scene::new(window.root().clone());
    scene.show(&tree, one, &first).unwrap();
    // The layer is shown before the second page is made.
    scene.show(&tree, over, &above).unwrap();
    scene.show(&tree, two, &second).unwrap();
    scene.apply(&mut tree).unwrap();
    // What is drawn, from the bottom.
    let drawn = || -> Vec<&str> {
        let children = window.root().Children().unwrap();
        children
            .into_iter()
            .filter_map(|v| {
                [("first", &first), ("second", &second), ("above", &above)]
                    .into_iter()
                    .find(|(_, x)| v == x.cast::<Visual>().unwrap())
                    .map(|(name, _)| name)
            })
            .collect()
    };
    assert_eq!(drawn(), ["first", "above"]);

    // The other page comes: under the layer, over the page that leaves.
    tree.append(pages, two);
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    assert_eq!(drawn(), ["first", "second", "above"]);

    // And back.
    tree.detach(one);
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    tree.append(pages, one);
    tree.layout(viewport, scale, Direction::Ltr);
    scene.apply(&mut tree).unwrap();
    assert_eq!(drawn(), ["second", "first", "above"]);
}

#[test]
fn a_node_set_to_animate_springs_to_its_new_place() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    // Whatever Windows' animation effects are.
    ui.motion().force_reduced(Some(false));
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui scene test",
            size: (600.0, 140.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let mut tree = Tree::new();
    let a = card(&mut tree);
    let root = tree.add(Kind::Padding(Insets::all(20.0)), Props::default());
    tree.append(root, a);
    tree.set_root(root);
    let (w, h) = window.size();
    let viewport = Size::new(w, h);
    tree.layout(viewport, window.scale(), Direction::Ltr);
    let sprite = ui.compositor().CreateSpriteVisual().unwrap();
    sprite
        .SetBrush(
            &ui.compositor()
                .CreateColorBrushWithColor(ui_color(ACCENT_DEFAULT))
                .unwrap(),
        )
        .unwrap();
    let mut scene = Scene::new(window.root().clone());
    scene
        .show(&tree, a, &sprite.cast::<ContainerVisual>().unwrap())
        .unwrap();
    scene.animate(a, ui.motion(), Some(MOVE)).unwrap();
    ui.run_until(|| false, Duration::from_millis(200)).unwrap();
    let left = |window: &Window| {
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        let scale = window.scale();
        let y = (60.0 * scale) as i32;
        (0..image.width)
            .find(|&x| near(image.rgb(x, y), ACCENT_DEFAULT))
            .map(|x| x as f32 / scale)
    };
    assert_eq!(left(&window), Some(20.0), "first place at once");

    // 300 DIP further on.
    tree.set_kind(
        root,
        Kind::Padding(Insets {
            start: 320.0,
            ..Insets::all(20.0)
        }),
    );
    tree.layout(viewport, window.scale(), Direction::Ltr);
    assert_eq!(scene.apply(&mut tree).unwrap(), 1);
    assert!(ui.motion().running() > 0);
    ui.run_until(|| false, Duration::from_millis(60)).unwrap();
    let between = left(&window).unwrap();
    assert!((25.0..315.0).contains(&between), "on its way: {between}");
    let motion = Rc::clone(ui.motion());
    assert!(ui
        .run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap());
    assert_eq!(sprite.Offset().unwrap().X, 320.0);
    ui.run_until(|| false, Duration::from_millis(100)).unwrap();
    assert_eq!(left(&window), Some(320.0));
}

#[test]
fn a_node_shown_before_its_holder_goes_into_it_when_the_scene_settles() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui scene test",
            size: (400.0, 240.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    // A column of two cards; the cards are shown before the column (as a
    // row's controls are made before the row).
    let mut tree = Tree::new();
    let (a, b) = (card(&mut tree), card(&mut tree));
    let column = tree.add(Kind::Stack(Stack::column().gap(16.0)), Props::default());
    tree.append(column, a);
    tree.append(column, b);
    let root = tree.add(Kind::Padding(Insets::all(20.0)), Props::default());
    tree.append(root, column);
    tree.set_root(root);
    let (w, h) = window.size();
    tree.layout(Size::new(w, h), window.scale(), Direction::Ltr);
    tree.take_changed();
    let c = ui.compositor();
    let visual = || c.CreateContainerVisual().unwrap();
    let (first, second, held) = (visual(), visual(), visual());
    let mut scene = Scene::new(window.root().clone());
    scene.show(&tree, a, &first).unwrap();
    scene.show(&tree, b, &second).unwrap();
    scene.show(&tree, column, &held).unwrap();
    assert!(
        first.Parent().is_ok_and(|p| p == *window.root()),
        "shown before its holder: in the root"
    );
    // Nothing moved: a layout changes nothing.
    assert_eq!(scene.apply(&mut tree).unwrap(), 0);
    scene.settle(&tree).unwrap();
    for (v, y) in [(&first, 0.0), (&second, 96.0)] {
        assert!(v.Parent().is_ok_and(|p| p == held), "not in the column");
        let at = v.Offset().unwrap();
        assert_eq!((at.X, at.Y), (0.0, y));
    }
    // In the order they were shown: the second on top.
    let order: Vec<_> = held.Children().unwrap().into_iter().collect();
    assert_eq!(order.len(), 2);
    assert!(order[0] == first.cast::<windows::UI::Composition::Visual>().unwrap());
}
