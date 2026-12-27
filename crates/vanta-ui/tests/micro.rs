//! Icons and micro-interactions on the real compositor: an icon's stroke
//! and box, mirroring right to left, geometries made once and again after
//! a lost device; a morph point by point and as a cross-fade, the shake,
//! the hold ring, the slide, the magnetic pull, the glare, the pulse rings
//! and the slide arrow. The windows open off every screen and never take
//! the focus; their pixels are read back with PrintWindow.
#![cfg(windows)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta_ui::icon::{self, Icon, LUCIDE_BOX};
use vanta_ui::layout::Direction;
use vanta_ui::micro::{self, Glare, Hold, Magnetic, Morph, PulseRing, Slide, SlideArrow};
use vanta_ui::surface::{ui_color, Surface};
use vanta_ui::tokens::icon::STROKE;
use vanta_ui::tokens::micro::{ARROW_STEP, MAGNETIC, SHAKE_DISTANCE};
use vanta_ui::tokens::{radius, Color, Theme};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Interface;
use windows::Foundation::Size;
use windows::UI::Composition::{SpriteVisual, Visual};
use windows_numerics::{Vector2, Vector3};

const WHITE: Color = Color::rgb(0xFFFFFF);
const BLACK: Color = Color::rgb(0x000000);

struct Stage {
    ui: Rc<Ui>,
    window: Window,
    kept: Vec<Surface>,
}

impl Stage {
    /// A black window, its content in DIPs.
    fn new(size: (f32, f32)) -> Self {
        let ui = Ui::new().unwrap();
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta-ui micro test",
                size,
                position: Some(common::offscreen()),
                quiet: true,
                theme: Theme::Dark,
                title_bar: None,
                scale: None,
                ..WindowOptions::default()
            },
        )
        .unwrap();
        let stage = Self {
            ui,
            window,
            kept: Vec::new(),
        };
        stage.block(BLACK, 0.0, 0.0, size.0, size.1);
        stage
    }

    fn add(&self, v: &Visual) {
        self.window
            .root()
            .Children()
            .unwrap()
            .InsertAtTop(v)
            .unwrap();
    }

    fn block(&self, colour: Color, x: f32, y: f32, w: f32, h: f32) -> SpriteVisual {
        let c = self.ui.compositor();
        let s = c.CreateSpriteVisual().unwrap();
        s.SetBrush(&c.CreateColorBrushWithColor(ui_color(colour)).unwrap())
            .unwrap();
        s.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).unwrap();
        s.SetSize(Vector2 { X: w, Y: h }).unwrap();
        self.add(&s.cast().unwrap());
        s
    }

    /// `icon` drawn in white in a box of `size` DIPs at (x, y).
    fn icon(&mut self, icon: Icon, x: f32, y: f32, size: f32, direction: Direction) {
        let surface = self
            .ui
            .surfaces()
            .create(
                Size {
                    Width: size,
                    Height: size,
                },
                self.window.scale(),
                Box::new(move |dc, _| icon::draw(dc, icon, (0.0, 0.0), size, WHITE, direction)),
            )
            .unwrap();
        let s = self.ui.compositor().CreateSpriteVisual().unwrap();
        s.SetBrush(surface.brush()).unwrap();
        s.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).unwrap();
        s.SetSize(Vector2 { X: size, Y: size }).unwrap();
        self.add(&s.cast().unwrap());
        self.kept.push(surface);
    }

    fn run(&self, ms: u64) {
        self.ui
            .run_until(|| false, Duration::from_millis(ms))
            .unwrap();
    }

    /// Until nothing moves, then a little more for the compositor.
    fn settle(&self) {
        let motion = Rc::clone(self.ui.motion());
        assert!(self
            .ui
            .run_until(move || motion.running() == 0, Duration::from_secs(3))
            .unwrap());
        self.run(150);
    }

    fn shot(&self) -> Shot {
        Shot {
            image: common::capture(self.window.hwnd().unwrap(), true).unwrap(),
            scale: self.window.scale(),
        }
    }
}

struct Shot {
    image: common::Image,
    scale: f32,
}

impl Shot {
    /// The brightest channel (0–255) of the physical pixel at (x, y) DIP.
    fn at(&self, x: f32, y: f32) -> u8 {
        let p = self
            .image
            .rgb((x * self.scale) as i32, (y * self.scale) as i32);
        p[0].max(p[1]).max(p[2])
    }

    /// The brightest pixel within a DIP of (x, y).
    fn near(&self, x: f32, y: f32) -> u8 {
        let mut best = 0;
        for dy in [-1.0, 0.0, 1.0] {
            for dx in [-1.0, 0.0, 1.0] {
                best = best.max(self.at(x + dx, y + dy));
            }
        }
        best
    }

    /// How many pixels of brightness a column holds between y0 and y1 DIP,
    /// in physical pixels fully lit.
    fn column(&self, x: f32, y0: f32, y1: f32) -> f32 {
        let px = (x * self.scale) as i32;
        ((y0 * self.scale) as i32..(y1 * self.scale) as i32)
            .map(|y| {
                let p = self.image.rgb(px, y);
                f32::from(p[0].max(p[1]).max(p[2])) / 255.0
            })
            .sum()
    }
}

/// Where a point of Lucide's box lands in a box of `size` at (x, y).
fn lucide(at: (f32, f32), size: f32, p: (f32, f32)) -> (f32, f32) {
    let s = size / LUCIDE_BOX;
    (at.0 + p.0 * s, at.1 + p.1 * s)
}

#[test]
fn an_icon_is_drawn_in_its_box_with_a_stroke_of_one_and_a_half_dips() {
    let _only = common::exclusive();
    let mut stage = Stage::new((200.0, 120.0));
    stage.icon(Icon::Minus, 20.0, 20.0, 20.0, Direction::Ltr);
    stage.icon(Icon::Minus, 80.0, 20.0, 40.0, Direction::Ltr);
    stage.settle();
    let shot = stage.shot();
    for (at, size) in [((20.0, 20.0), 20.0), ((80.0, 20.0), 40.0)] {
        // Lucide's minus: 5 to 19 across at 12 down.
        let (x, y) = lucide(at, size, (12.0, 12.0));
        // Lucide's lines fall on pixel edges here: two rows three quarters
        // lit.
        assert!(shot.near(x, y) > 150, "{size}: the line");
        let lit = shot.column(x, y - 6.0, y + 6.0);
        let want = STROKE * shot.scale;
        assert!((lit - want).abs() < 0.5, "{size}: {lit} pixels, not {want}");
        // The round caps end three quarters of a DIP past its ends.
        let (left, _) = lucide(at, size, (5.0, 12.0));
        let (right, _) = lucide(at, size, (19.0, 12.0));
        assert!(
            shot.at(left - 2.0, y) < 40 && shot.at(right + 2.0, y) < 40,
            "{size}: ends"
        );
        assert!(
            shot.at(left + 1.0, y) > 150 && shot.at(right - 1.0, y) > 150,
            "{size}"
        );
    }
}

#[test]
fn right_to_left_mirrors_only_icons_that_point_a_way() {
    let _only = common::exclusive();
    let mut stage = Stage::new((240.0, 120.0));
    let size = 40.0;
    stage.icon(Icon::ArrowRight, 20.0, 20.0, size, Direction::Ltr);
    stage.icon(Icon::ArrowRight, 80.0, 20.0, size, Direction::Rtl);
    stage.icon(Icon::Play, 140.0, 20.0, size, Direction::Rtl);
    stage.settle();
    let shot = stage.shot();
    // The arrow's head: from (12, 5) to its tip at (19, 12).
    let (hx, hy) = lucide((20.0, 20.0), size, (15.5, 8.5));
    assert!(shot.near(hx, hy) > 200, "the head points right");
    let (mx, my) = lucide((80.0, 20.0), size, (24.0 - 15.5, 8.5));
    assert!(shot.near(mx, my) > 200, "right to left it points left");
    let (nx, ny) = lucide((80.0, 20.0), size, (15.5, 8.5));
    assert!(shot.near(nx, ny) < 60, "and not right");
    // Play does not point a way: its upright side stays on the left.
    let (px, py) = lucide((140.0, 20.0), size, (5.0, 12.0));
    assert!(shot.near(px, py) > 200);
}

#[test]
fn geometries_are_made_once_and_again_for_a_new_device() {
    let _only = common::exclusive();
    let mut stage = Stage::new((200.0, 120.0));
    let made = icon::geometries_made();
    stage.icon(Icon::Search, 20.0, 20.0, 40.0, Direction::Ltr);
    stage.icon(Icon::Search, 80.0, 20.0, 40.0, Direction::Ltr);
    assert_eq!(icon::geometries_made(), made + 1, "one geometry for both");
    // A new device brings a new factory: the icon is drawn again with a
    // geometry of its own.
    stage.ui.device().replace().unwrap();
    stage.ui.surfaces().redraw_all().unwrap();
    stage.settle();
    assert!(icon::geometries_made() > made);
    let shot = stage.shot();
    // The lens: a circle of radius 8 about (11, 11).
    let (x, y) = lucide((80.0, 20.0), 40.0, (3.0, 11.0));
    assert!(shot.near(x, y) > 200, "drawn after the new device");
}

/// A morph of play and pause, white, 48 DIP, at (20, 20).
fn play_pause(stage: &Stage) -> Morph {
    let m = Morph::new(
        &stage.ui,
        (Icon::Play, Icon::Pause),
        Icon::Play,
        48.0,
        WHITE,
        Direction::Ltr,
    )
    .unwrap();
    m.visual()
        .SetOffset(Vector3 {
            X: 20.0,
            Y: 20.0,
            Z: 0.0,
        })
        .unwrap();
    stage.add(&m.visual().cast().unwrap());
    m
}

/// Points that tell play from pause: on pause's bars' inner edges, and on
/// play's upper side where pause has nothing.
fn pause_points() -> [(f32, f32); 2] {
    [
        lucide((20.0, 20.0), 48.0, (10.0, 12.0)),
        lucide((20.0, 20.0), 48.0, (14.0, 12.0)),
    ]
}

fn play_point() -> (f32, f32) {
    lucide((20.0, 20.0), 48.0, (17.0, 8.52))
}

#[test]
fn a_morph_turns_one_icon_into_the_other_on_the_compositor() {
    let _only = common::exclusive();
    let stage = Stage::new((120.0, 100.0));
    stage.ui.motion().force_reduced(Some(false));
    let m = play_pause(&stage);
    stage.settle();
    let shot = stage.shot();
    let (px, py) = play_point();
    assert!(shot.near(px, py) > 150, "play");
    for (x, y) in pause_points() {
        assert!(shot.near(x, y) < 60, "not pause");
    }
    let started = stage.ui.motion().started();
    m.toggle().unwrap();
    assert_eq!(m.shown(), Icon::Pause);
    assert!(m.moving() && stage.ui.motion().running() > 0);
    assert_eq!(stage.ui.motion().started(), started + 1);
    let begun = Instant::now();
    stage.settle();
    let took = begun.elapsed();
    assert!(!m.moving());
    assert!(took < Duration::from_millis(900), "{took:?}");
    let shot = stage.shot();
    for (x, y) in pause_points() {
        assert!(shot.near(x, y) > 150, "pause");
    }
    assert!(shot.near(px, py) < 60, "no longer play");
    // Called back mid-way, it turns back from where it is.
    m.toggle().unwrap();
    stage.run(60);
    m.toggle().unwrap();
    assert_eq!(m.shown(), Icon::Pause);
    stage.settle();
    let shot = stage.shot();
    for (x, y) in pause_points() {
        assert!(shot.near(x, y) > 150, "pause again");
    }
    stage.ui.motion().force_reduced(None);
}

#[test]
fn with_reduced_motion_a_morph_is_a_cross_fade() {
    let _only = common::exclusive();
    let stage = Stage::new((120.0, 100.0));
    stage.ui.motion().force_reduced(Some(true));
    let m = play_pause(&stage);
    stage.settle();
    m.toggle().unwrap();
    assert!(stage.ui.motion().running() > 0);
    stage.settle();
    let shot = stage.shot();
    for (x, y) in pause_points() {
        assert!(shot.near(x, y) > 150, "pause");
    }
    let (px, py) = play_point();
    assert!(shot.near(px, py) < 60, "play faded out");
    stage.ui.motion().force_reduced(None);
}

#[test]
fn a_refused_action_shakes_six_dips_either_way_and_comes_back() {
    let _only = common::exclusive();
    let stage = Stage::new((200.0, 80.0));
    stage.ui.motion().force_reduced(Some(false));
    let block = stage.block(WHITE, 100.0, 20.0, 40.0, 40.0);
    let visual: Visual = block.cast().unwrap();
    micro::shake(stage.ui.motion(), &visual).unwrap();
    let mut furthest: f32 = 0.0;
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(330) {
        let shot = stage.shot();
        // The block's left edge: the first lit pixel on its middle row.
        let edge = (80..130)
            .map(|x| x as f32)
            .find(|&x| shot.at(x, 40.0) > 128)
            .unwrap_or(100.0);
        furthest = furthest.max((edge - 100.0).abs());
        stage.run(1);
    }
    assert!(furthest >= 2.0, "it moved: {furthest}");
    assert!(
        furthest <= SHAKE_DISTANCE + 1.0,
        "no further than 6 DIP: {furthest}"
    );
    stage.settle();
    assert_eq!(visual.Offset().unwrap().X, 100.0);
    let shot = stage.shot();
    assert!(
        shot.at(100.5, 40.0) > 200 && shot.at(98.5, 40.0) < 40,
        "back in place"
    );
    stage.ui.motion().force_reduced(None);
}

#[test]
fn a_hold_confirms_after_700_ms_and_letting_go_sooner_empties_it() {
    let _only = common::exclusive();
    let stage = Stage::new((200.0, 100.0));
    let hold = Hold::new(
        &stage.ui,
        Vector2 { X: 120.0, Y: 40.0 },
        radius::SM,
        WHITE,
        Direction::Ltr,
    )
    .unwrap();
    hold.visual()
        .SetOffset(Vector3 {
            X: 20.0,
            Y: 20.0,
            Z: 0.0,
        })
        .unwrap();
    stage.add(&hold.visual().cast().unwrap());
    let confirmed = Rc::new(Cell::new(0));
    let count = |c: &Rc<Cell<u32>>| {
        let c = Rc::clone(c);
        move || c.set(c.get() + 1)
    };
    // Let go after 300 ms: nothing is confirmed and the ring empties.
    hold.press(true, count(&confirmed)).unwrap();
    stage.run(300);
    hold.press(false, || {}).unwrap();
    stage.settle();
    stage.run(600);
    assert_eq!(confirmed.get(), 0);
    assert!(!hold.confirmed());
    let shot = stage.shot();
    assert!(shot.near(80.0, 21.0) < 60, "empty");
    // Held on: confirmed once, about 700 ms later, and the ring is full.
    let begun = Instant::now();
    hold.press(true, count(&confirmed)).unwrap();
    let c = Rc::clone(&confirmed);
    assert!(stage
        .ui
        .run_until(move || c.get() == 1, Duration::from_secs(3))
        .unwrap());
    let took = begun.elapsed();
    assert!(took >= Duration::from_millis(650), "{took:?}");
    assert!(hold.confirmed());
    hold.press(false, || {}).unwrap();
    stage.settle();
    let shot = stage.shot();
    for (x, y) in [(80.0, 21.0), (139.0, 40.0), (80.0, 59.0), (21.0, 40.0)] {
        assert!(shot.near(x, y) > 200, "full at ({x}, {y})");
    }
    assert_eq!(confirmed.get(), 1);
    hold.reset().unwrap();
    stage.settle();
    assert!(stage.shot().near(80.0, 21.0) < 60, "reset");
}

#[test]
fn a_slide_confirms_only_at_the_end_of_its_track() {
    let _only = common::exclusive();
    let stage = Stage::new((300.0, 80.0));
    let thumb = stage.block(WHITE, 0.0, 0.0, 40.0, 40.0);
    let rest = Vector3 {
        X: 20.0,
        Y: 20.0,
        Z: 0.0,
    };
    let slide = Slide::new(
        stage.ui.motion(),
        &thumb.cast().unwrap(),
        rest,
        200.0,
        Direction::Ltr,
    )
    .unwrap();
    slide.grab();
    assert_eq!(slide.drag(100.0).unwrap(), 0.5);
    assert_eq!(thumb.Offset().unwrap().X, 120.0);
    assert!(!slide.release().unwrap(), "short of the end");
    stage.settle();
    assert_eq!(slide.progress(), 0.0);
    slide.grab();
    assert_eq!(slide.drag(260.0).unwrap(), 1.0, "no further than the end");
    assert!(slide.release().unwrap());
    assert!(slide.confirmed());
    slide.reset().unwrap();
    stage.settle();
    assert!(!slide.confirmed() && slide.progress() == 0.0);
    // The keys: a quarter at a time.
    for i in 1..=4 {
        assert_eq!(slide.step(true).unwrap(), i == 4);
    }
    stage.settle();
    assert_eq!(thumb.Offset().unwrap().X, 220.0);

    // Right to left it travels left.
    let back = stage.block(WHITE, 0.0, 0.0, 40.0, 40.0);
    let rtl = Slide::new(
        stage.ui.motion(),
        &back.cast().unwrap(),
        Vector3 { X: 240.0, ..rest },
        200.0,
        Direction::Rtl,
    )
    .unwrap();
    rtl.grab();
    assert_eq!(rtl.drag(50.0).unwrap(), 0.0);
    assert_eq!(rtl.drag(-100.0).unwrap(), 0.5);
    assert_eq!(back.Offset().unwrap().X, 140.0);
}

#[test]
fn the_pointer_pulls_a_magnetic_control_three_dips_at_most() {
    let _only = common::exclusive();
    let stage = Stage::new((200.0, 100.0));
    stage.ui.motion().force_reduced(Some(false));
    let button = stage.block(WHITE, 0.0, 0.0, 40.0, 40.0);
    let rest = Vector3 {
        X: 50.0,
        Y: 30.0,
        Z: 0.0,
    };
    let m = Magnetic::new(
        stage.ui.motion(),
        &button.cast().unwrap(),
        rest,
        Vector2 { X: 40.0, Y: 40.0 },
    )
    .unwrap();
    let near = |v: Vector2, x: f32, y: f32| (v.X - x).abs() < 1e-4 && (v.Y - y).abs() < 1e-4;
    assert!(near(m.pull_for((20.0, 20.0)), 0.0, 0.0), "the middle");
    assert!(near(m.pull_for((40.0, 20.0)), MAGNETIC, 0.0), "the edge");
    assert!(
        near(m.pull_for((30.0, 20.0)), MAGNETIC / 2.0, 0.0),
        "half way"
    );
    let corner = m.pull_for((60.0, 60.0));
    let length = (corner.X * corner.X + corner.Y * corner.Y).sqrt();
    assert!((length - MAGNETIC).abs() < 1e-4, "{length}");
    m.pull((40.0, 20.0)).unwrap();
    assert_eq!(button.Offset().unwrap().X, rest.X + MAGNETIC);
    m.release().unwrap();
    stage.settle();
    assert!(near(m.pulled(), 0.0, 0.0));
    assert_eq!(button.Offset().unwrap().X, rest.X);
    // With reduced motion it stays.
    stage.ui.motion().force_reduced(Some(true));
    m.pull((40.0, 20.0)).unwrap();
    assert!(near(m.pulled(), 0.0, 0.0));
    stage.ui.motion().force_reduced(None);
}

#[test]
fn the_glare_follows_the_pointer_and_fades_with_the_hover() {
    let _only = common::exclusive();
    let mut stage = Stage::new((260.0, 160.0));
    let glare = Glare::new(
        &stage.ui,
        Vector2 { X: 200.0, Y: 120.0 },
        radius::LG,
        stage.window.scale(),
    )
    .unwrap();
    glare
        .visual()
        .SetOffset(Vector3 {
            X: 20.0,
            Y: 20.0,
            Z: 0.0,
        })
        .unwrap();
    stage.add(&glare.visual().cast().unwrap());
    stage.settle();
    assert_eq!(stage.shot().at(70.0, 80.0), 0, "nothing before the pointer");
    glare.hover(true).unwrap();
    glare.follow((50.0, 60.0)).unwrap();
    assert_eq!(glare.centre().unwrap(), (50.0, 60.0));
    stage.settle();
    let shot = stage.shot();
    let middle = shot.at(70.0, 80.0);
    // White at 8 % over black: about 20, fading outward; nothing past its
    // edge (60 DIP away) or outside the card's rounded corner.
    assert!((12..=28).contains(&middle), "{middle}");
    assert!(shot.at(70.0 + 40.0, 80.0) < middle);
    assert_eq!(shot.at(70.0 + 75.0, 80.0), 0);
    glare.follow((10.0, 10.0)).unwrap();
    stage.settle();
    assert_eq!(
        stage.shot().at(21.0, 21.0),
        0,
        "clipped to the card's corner"
    );
    glare.hover(false).unwrap();
    glare.follow((50.0, 60.0)).unwrap();
    stage.settle();
    assert_eq!(stage.shot().at(70.0, 80.0), 0, "faded out");
    stage.kept.clear();
}

#[test]
fn pulse_rings_run_while_recording_and_stop() {
    let _only = common::exclusive();
    let stage = Stage::new((120.0, 120.0));
    stage.ui.motion().force_reduced(Some(false));
    let rings = PulseRing::new(&stage.ui, 6.0, WHITE).unwrap();
    stage.add(&rings.visual().cast().unwrap());
    // The ring's square is 2 × (6 + 8 + 1.5) DIP: its middle at 15.5.
    let (cx, cy) = (15.5, 15.5);
    let lit = |stage: &Stage| {
        let shot = stage.shot();
        (6..=14).any(|r| shot.near(cx + r as f32, cy) > 40)
    };
    stage.settle();
    assert!(!lit(&stage), "nothing before recording");
    let started = stage.ui.motion().started();
    rings.start().unwrap();
    assert!(rings.on());
    assert_eq!(stage.ui.motion().started(), started + 1);
    let (mut seen, mut unseen) = (0, 0);
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_millis(2100) {
        if lit(&stage) {
            seen += 1;
        } else {
            unseen += 1;
        }
        stage.run(1);
    }
    assert!(seen > 0 && unseen > 0, "rings come and go: {seen} {unseen}");
    rings.stop().unwrap();
    assert_eq!(
        stage.ui.motion().started(),
        started + 2,
        "the ring fades rather than vanish"
    );
    stage.settle();
    assert!(!rings.on() && !lit(&stage), "none once stopped");
    // With reduced motion there are none.
    stage.ui.motion().force_reduced(Some(true));
    rings.start().unwrap();
    stage.run(300);
    assert!(!lit(&stage), "reduced motion");
    rings.stop().unwrap();
    stage.ui.motion().force_reduced(None);
}

#[test]
fn the_slide_arrow_steps_forward_while_hovered() {
    let _only = common::exclusive();
    let stage = Stage::new((200.0, 80.0));
    stage.ui.motion().force_reduced(Some(false));
    let arrow = stage.block(WHITE, 0.0, 0.0, 20.0, 20.0);
    let rest = Vector3 {
        X: 100.0,
        Y: 30.0,
        Z: 0.0,
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        let a =
            SlideArrow::new(stage.ui.motion(), &arrow.cast().unwrap(), rest, direction).unwrap();
        a.hover(true).unwrap();
        assert_eq!(a.step(), ARROW_STEP);
        stage.settle();
        let x = arrow.Offset().unwrap().X;
        let forward = if direction == Direction::Rtl {
            -1.0
        } else {
            1.0
        };
        assert_eq!(x, rest.X + forward * ARROW_STEP);
        a.hover(false).unwrap();
        stage.settle();
        assert_eq!(arrow.Offset().unwrap().X, rest.X);
    }
    stage.ui.motion().force_reduced(Some(true));
    let a = SlideArrow::new(
        stage.ui.motion(),
        &arrow.cast().unwrap(),
        rest,
        Direction::Ltr,
    )
    .unwrap();
    a.hover(true).unwrap();
    assert_eq!(a.step(), 0.0, "reduced motion: it stays");
    stage.ui.motion().force_reduced(None);
}

#[test]
fn every_morph_pair_turns_both_ways() {
    let _only = common::exclusive();
    let stage = Stage::new((300.0, 100.0));
    stage.ui.motion().force_reduced(Some(false));
    let morphs: Vec<Morph> = micro::morphs()
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            let m = Morph::new(&stage.ui, (a, b), a, 40.0, WHITE, Direction::Ltr).unwrap();
            m.visual()
                .SetOffset(Vector3 {
                    X: 20.0 + 60.0 * i as f32,
                    Y: 20.0,
                    Z: 0.0,
                })
                .unwrap();
            stage.add(&m.visual().cast().unwrap());
            m
        })
        .collect();
    for _ in 0..2 {
        for m in &morphs {
            m.toggle().unwrap();
        }
        stage.settle();
        assert!(morphs.iter().all(|m| !m.moving()));
    }
    for (m, &(a, _)) in morphs.iter().zip(micro::morphs()) {
        assert_eq!(m.shown(), a);
    }
    stage.ui.motion().force_reduced(None);
}
