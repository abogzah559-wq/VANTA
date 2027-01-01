//! Glass on the real compositor: each material over known colours (blur,
//! saturation, tint, grain, edges), the shadows around a plate and not
//! through it, Liquid's lens rim, the shared brushes, and what glass
//! becomes without a backdrop or in high contrast; and `02` §3's numbers
//! as the materials give them. The windows open off
//! every screen and never take the focus; their pixels are read back with
//! PrintWindow.
#![allow(unsafe_code)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use vanta_ui::glass::{windows_state, Backdrop, Kind, Material, Plate, State};
use vanta_ui::surface::ui_color;
use vanta_ui::tokens::glass::{FALLBACK_OPACITY, FROSTED, LENS_BAND, LENS_LIGHT};
use vanta_ui::tokens::{self, radius, Color, System, Theme, BG_OVERLAY, TEXT_PRIMARY};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Interface;
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_WINDOW};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SendMessageW, WM_DPICHANGED, WM_SYSCOLORCHANGE,
};
use windows::UI::Composition::SpriteVisual;
use windows_numerics::{Vector2, Vector3};

/// A window whose content is colour blocks, with plates over them.
struct Stage {
    ui: Rc<Ui>,
    window: Window,
}

const WHITE: Color = Color::rgb(0xFFFFFF);
const RED: Color = Color::rgb(0xC83C3C);
const GREY: Color = Color::rgb(0x808080);
const DARK: Color = Color::rgb(0x0A0A0B);

impl Stage {
    /// Glass is drawn as glass whatever Windows allows now (its
    /// transparency effects may be off): these tests are of the materials.
    fn new(size: (f32, f32)) -> Self {
        let ui = Ui::new().unwrap();
        ui.glass().unwrap().force(&ui, Some(State::Glass));
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta-ui glass test",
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
        Self { ui, window }
    }

    /// A block of `colour` at (x, y), w × h DIP, under what is added later.
    fn block(&self, colour: Color, x: f32, y: f32, w: f32, h: f32) -> SpriteVisual {
        let c = self.ui.compositor();
        let s = c.CreateSpriteVisual().unwrap();
        s.SetBrush(&c.CreateColorBrushWithColor(ui_color(colour)).unwrap())
            .unwrap();
        s.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 }).unwrap();
        s.SetSize(Vector2 { X: w, Y: h }).unwrap();
        self.window
            .root()
            .Children()
            .unwrap()
            .InsertAtTop(&s)
            .unwrap();
        s
    }

    fn plate(&self, kind: Kind, x: f32, y: f32, w: f32, h: f32) -> Plate {
        self.plate_of(Material::new(kind), x, y, w, h)
    }

    fn plate_of(&self, material: Material, x: f32, y: f32, w: f32, h: f32) -> Plate {
        let p = Plate::new(
            &self.ui,
            material,
            Backdrop::Window,
            radius::LG,
            Theme::Dark,
            self.window.scale(),
        )
        .unwrap();
        p.set_size(&self.ui, w, h).unwrap();
        p.visual()
            .SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })
            .unwrap();
        self.window
            .root()
            .Children()
            .unwrap()
            .InsertAtTop(p.visual())
            .unwrap();
        p
    }

    /// 200 %: the window hears it is on a monitor of 192 DPI, its size the
    /// same in DIPs; `plate` follows.
    fn twice_as_dense(&self, plate: &Plate) {
        let hwnd = self.window.hwnd().unwrap();
        let k = 2.0 / self.window.scale();
        let mut r = RECT::default();
        // SAFETY: a live window of this thread; the rectangle outlives the
        // calls.
        unsafe {
            GetWindowRect(hwnd, &mut r).unwrap();
            r.right = r.left + ((r.right - r.left) as f32 * k).round() as i32;
            r.bottom = r.top + ((r.bottom - r.top) as f32 * k).round() as i32;
            SendMessageW(
                hwnd,
                WM_DPICHANGED,
                Some(WPARAM((192 << 16) | 192)),
                Some(LPARAM((&raw const r) as isize)),
            );
        }
        plate.set_scale(&self.ui, self.window.scale()).unwrap();
    }

    /// Lets the compositor draw, then reads the window.
    fn shot(&self) -> Shot {
        self.ui
            .run_until(|| false, Duration::from_millis(250))
            .unwrap();
        let motion = Rc::clone(self.ui.motion());
        self.ui
            .run_until(move || motion.running() == 0, Duration::from_secs(2))
            .unwrap();
        self.ui
            .run_until(|| false, Duration::from_millis(150))
            .unwrap();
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
    /// The mean colour (0–255) of the 5 × 5 physical pixels about (x, y)
    /// DIP: the grain averages out.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (cx, cy) = ((x * self.scale) as i32, (y * self.scale) as i32);
        let mut sum = [0.0; 3];
        for dy in -2..=2 {
            for dx in -2..=2 {
                let p = self.image.rgb(cx + dx, cy + dy);
                for i in 0..3 {
                    sum[i] += f32::from(p[i]) / 25.0;
                }
            }
        }
        sum
    }

    /// The mean colour (0–255) of physical pixels x0..x1 on row y.
    fn row_mean(&self, y: i32, x0: i32, x1: i32) -> [f32; 3] {
        let mut sum = [0.0; 3];
        for x in x0..x1 {
            let p = self.image.rgb(x, y);
            for i in 0..3 {
                sum[i] += f32::from(p[i]);
            }
        }
        sum.map(|v| v / (x1 - x0) as f32)
    }

    /// One physical pixel.
    fn px(&self, x: i32, y: i32) -> [u8; 3] {
        self.image.rgb(x, y)
    }

    /// Keeps the picture, to look at when a test fails, in Cargo's folder
    /// for what tests write.
    fn save(&self, name: &str) {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("glass");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("{name}.bmp")), self.image.bmp());
    }
}

/// 0–255 from 0–1.
fn bytes(c: Color) -> [f32; 3] {
    [c.r * 255.0, c.g * 255.0, c.b * 255.0]
}

/// The saturate matrix Direct2D uses (SVG's `feColorMatrix`).
fn saturate(c: Color, s: f32) -> Color {
    let (r, g, b) = (c.r, c.g, c.b);
    let clamp = |v: f32| v.clamp(0.0, 1.0);
    Color {
        r: clamp((0.213 + 0.787 * s) * r + (0.715 - 0.715 * s) * g + (0.072 - 0.072 * s) * b),
        g: clamp((0.213 - 0.213 * s) * r + (0.715 + 0.285 * s) * g + (0.072 - 0.072 * s) * b),
        b: clamp((0.213 - 0.213 * s) * r + (0.715 - 0.715 * s) * g + (0.072 + 0.928 * s) * b),
        a: 1.0,
    }
}

fn over(top: Color, bottom: Color) -> Color {
    let mix = |t: f32, b: f32| t * top.a + b * (1.0 - top.a);
    Color {
        r: mix(top.r, bottom.r),
        g: mix(top.g, bottom.g),
        b: mix(top.b, bottom.b),
        a: 1.0,
    }
}

fn near(got: [f32; 3], want: [f32; 3], tolerance: f32) -> bool {
    got.iter()
        .zip(want)
        .all(|(g, w)| (g - w).abs() <= tolerance)
}

#[test]
fn each_material_saturates_and_tints_what_is_behind_it() {
    let stage = Stage::new((900.0, 360.0));
    // Red under the plates' middles, wide enough that no blur reaches the
    // window's background.
    stage.block(RED, 0.0, 0.0, 900.0, 360.0);
    let kinds = [
        Kind::Clear,
        Kind::Frosted,
        Kind::Liquid,
        Kind::Satin,
        Kind::Smoked,
        Kind::Solid,
    ];
    let _plates: Vec<Plate> = kinds
        .iter()
        .enumerate()
        .map(|(i, &k)| stage.plate(k, 20.0 + 145.0 * i as f32, 100.0, 130.0, 160.0))
        .collect();
    let shot = stage.shot();
    shot.save("materials-over-red");
    for (i, &k) in kinds.iter().enumerate() {
        let got = shot.at(85.0 + 145.0 * i as f32, 180.0);
        let want = match Material::new(k).params(Theme::Dark) {
            Some(p) => bytes(over(p.tint, saturate(RED, p.saturation))),
            None => bytes(vanta_ui::tokens::BG_OVERLAY.dark),
        };
        assert!(near(got, want, 3.0), "{k:?}: {got:?}, expected {want:?}");
    }
}

#[test]
fn the_blur_is_in_dips_at_any_scale() {
    // Frosted across a white-to-dark edge: the 10–90 % rise spans
    // 2.563 σ DIPs at 100 % and at 200 %.
    let stage = Stage::new((640.0, 300.0));
    stage.block(WHITE, 0.0, 0.0, 320.0, 300.0);
    stage.block(DARK, 320.0, 0.0, 320.0, 300.0);
    let _plate = stage.plate(Kind::Frosted, 140.0, 60.0, 360.0, 180.0);
    let rise = |shot: &Shot| {
        // Positions (DIP) where the red channel crosses 90 % and 10 % of the
        // way from dark to light, along the plate's middle row.
        let row = 150.0;
        let level = |x: f32| shot.at(x, row)[0];
        let (light, dark) = (level(170.0), level(470.0));
        let find = |fraction: f32| {
            let target = dark + fraction * (light - dark);
            (1700..4700)
                .map(|t| t as f32 / 10.0)
                .find(|&x| level(x) <= target)
                .unwrap_or(f32::NAN)
        };
        find(0.1) - find(0.9)
    };
    let one = rise(&stage.shot());
    let sigma = FROSTED.blur;
    assert!(
        (one - 2.563 * sigma).abs() < 0.15 * 2.563 * sigma,
        "100 %: {one} DIP"
    );
    stage.twice_as_dense(&_plate);
    let shot = stage.shot();
    assert_eq!(shot.scale, 2.0);
    let two = rise(&shot);
    assert!(
        (two - one).abs() < 0.1 * one,
        "200 %: {two} DIP, 100 %: {one} DIP"
    );
}

#[test]
fn grain_is_there_only_where_the_material_has_it() {
    let stage = Stage::new((420.0, 260.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 260.0);
    let _frosted = stage.plate(Kind::Frosted, 20.0, 40.0, 180.0, 180.0);
    let _clear = stage.plate(Kind::Clear, 220.0, 40.0, 180.0, 180.0);
    let shot = stage.shot();
    let spread = |x0: f32| {
        let s = shot.scale;
        let values: Vec<i32> = (0..40)
            .flat_map(|dy| (0..40).map(move |dx| (dx, dy)))
            .map(|(dx, dy)| i32::from(shot.px((x0 * s) as i32 + dx, (110.0 * s) as i32 + dy)[1]))
            .collect();
        let (lo, hi) = (values.iter().min().unwrap(), values.iter().max().unwrap());
        hi - lo
    };
    let (frosted, clear) = (spread(90.0), spread(290.0));
    assert!(
        (2..=12).contains(&frosted),
        "Frosted's grain spans {frosted} levels"
    );
    assert!(clear <= 1, "Clear has no grain, yet spans {clear} levels");
}

/// The same in DIPs at the window's scale and at 200 %: the cut that keeps
/// the shadows from under the plate is the plate's size at any scale.
#[test]
fn shadows_fall_around_a_plate_and_not_through_it() {
    let stage = Stage::new((420.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 320.0);
    let plate = stage.plate(Kind::Clear, 110.0, 60.0, 200.0, 160.0);
    let p = Material::new(Kind::Clear).params(Theme::Dark).unwrap();
    let check = |shot: &Shot| {
        let at = shot.scale;
        let background = shot.at(20.0, 20.0);
        assert!(near(background, bytes(GREY), 1.0), "{at}: {background:?}");
        // Under the plate: the backdrop, the tint over it, no shadow.
        let middle = shot.at(210.0, 140.0);
        assert!(
            near(middle, bytes(over(p.tint, GREY)), 2.0),
            "{at}: {middle:?}"
        );
        // Below its bottom edge (220): darker; further down, the ambient
        // layer fades out.
        // The ambient layer's edge (8 down) is 2 DIP further: about half
        // its 28 % there.
        let below = shot.at(210.0, 226.0);
        assert!(
            below[0] < background[0] - 12.0,
            "{at}: {below:?} under {background:?}"
        );
        let far = shot.at(210.0, 300.0);
        assert!(far[0] > background[0] - 3.0, "{at}: {far:?}");
        // Beside its end edge (310): darker too.
        let beside = shot.at(314.0, 140.0);
        assert!(
            beside[0] < background[0] - 6.0,
            "{at}: {beside:?} beside {background:?}"
        );
        // Nothing above the top edge but the ambient layer's faint edge.
        let above = shot.at(210.0, 54.0);
        assert!(above[0] > below[0], "{at}: {above:?}");
    };
    let shot = stage.shot();
    shot.save("shadow-clear");
    check(&shot);
    stage.twice_as_dense(&plate);
    let shot = stage.shot();
    assert_eq!(shot.scale, 2.0);
    check(&shot);
}

/// A plate asked for no shadow (the overlay's, the clock's) casts none,
/// also once it is drawn again: a new size, a new scale.
#[test]
fn a_plate_without_shadows_keeps_them_off() {
    let stage = Stage::new((420.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 320.0);
    let plate = stage.plate(Kind::Clear, 110.0, 60.0, 200.0, 160.0);
    plate.show_shadow(false).unwrap();
    plate.set_size(&stage.ui, 190.0, 160.0).unwrap();
    let check = |shot: &Shot| {
        let at = shot.scale;
        let background = shot.at(20.0, 20.0);
        // Below its bottom edge (220) and beside its end (300): the grey.
        for (x, y) in [(210.0, 226.0), (304.0, 140.0)] {
            let px = shot.at(x, y);
            assert!(near(px, background, 1.0), "{at}: ({x}, {y}) {px:?}");
        }
    };
    let shot = stage.shot();
    shot.save("no-shadow");
    check(&shot);
    stage.twice_as_dense(&plate);
    check(&stage.shot());
    // Asked for again: it falls round the plate.
    plate.show_shadow(true).unwrap();
    let shot = stage.shot();
    let below = shot.at(210.0, 226.0);
    assert!(below[0] < shot.at(20.0, 20.0)[0] - 12.0, "{below:?}");
}

#[test]
fn edges_and_highlights_are_the_materials() {
    let stage = Stage::new((640.0, 260.0));
    stage.block(DARK, 0.0, 0.0, 640.0, 260.0);
    let clear = stage.plate(Kind::Clear, 20.0, 40.0, 180.0, 180.0);
    let liquid = stage.plate(Kind::Liquid, 230.0, 40.0, 180.0, 180.0);
    let _frosted = stage.plate(Kind::Frosted, 440.0, 40.0, 180.0, 180.0);
    let shot = stage.shot();
    shot.save("edges");
    let s = shot.scale;
    let px = |x: f32, y: f32| shot.px((x * s) as i32, (y * s) as i32);
    let _ = (&clear, &liquid);
    // Clear: its one-pixel edge is brighter at the top than at the bottom.
    let (top, bottom) = (px(110.0, 40.0)[0], px(110.0, 220.0 - 1.0 / s)[0]);
    assert!(
        top > bottom + 15,
        "Clear's edge: top {top}, bottom {bottom}"
    );
    // Liquid: the outer stroke is light, the one inside it darker than the
    // glass inside.
    let (outer, inner, glass) = (
        px(320.0, 40.0)[0],
        px(320.0, 40.0 + 1.0 / s)[0],
        px(320.0, 40.0 + 12.0)[0],
    );
    assert!(
        outer > glass + 30 && inner <= glass,
        "Liquid: {outer} {inner} {glass}"
    );
    // Frosted: a glow at the top fading by the corner radius.
    let (high, low) = (shot.at(530.0, 44.0)[0], shot.at(530.0, 40.0 + 30.0)[0]);
    assert!(high > low + 2.0, "Frosted's glow: {high} over {low}");
}

/// A plate with square corners (the VANTA bar's): its edge along its
/// border, the same glass all across inside it.
#[test]
fn a_square_plate_is_even_inside_its_edge() {
    let stage = Stage::new((640.0, 200.0));
    stage.block(DARK, 0.0, 0.0, 640.0, 200.0);
    let plates: Vec<Plate> = [Kind::Frosted, Kind::Solid]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let p = Plate::new(
                &stage.ui,
                Material::new(kind),
                Backdrop::Window,
                0.0,
                Theme::Dark,
                stage.window.scale(),
            )
            .unwrap();
            p.set_size(&stage.ui, 600.0, 48.0).unwrap();
            p.visual()
                .SetOffset(Vector3 {
                    X: 20.0,
                    Y: 20.0 + 100.0 * i as f32,
                    Z: 0.0,
                })
                .unwrap();
            stage
                .window
                .root()
                .Children()
                .unwrap()
                .InsertAtTop(p.visual())
                .unwrap();
            p
        })
        .collect();
    let shot = stage.shot();
    shot.save("square");
    for (i, kind) in ["Frosted", "Solid"].iter().enumerate() {
        let top = 20.0 + 100.0 * i as f32;
        let middle = shot.at(320.0, top + 24.0);
        for (x, y) in [(40.0, top + 8.0), (320.0, top + 8.0), (600.0, top + 40.0)] {
            assert!(
                near(shot.at(x, y), middle, 3.0),
                "{kind}: {:?} at ({x}, {y}), {middle:?} in the middle",
                shot.at(x, y)
            );
        }
    }
    drop(plates);
}

#[test]
fn liquid_lets_more_light_through_its_rim() {
    let stage = Stage::new((520.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 520.0, 320.0);
    let _plate = stage.plate(Kind::Liquid, 100.0, 60.0, 320.0, 200.0);
    let shot = stage.shot();
    shot.save("liquid");
    let p = Material::new(Kind::Liquid).params(Theme::Dark).unwrap();
    let glass = bytes(over(p.tint, saturate(GREY, p.saturation)));
    // Inside: the glass. In the band along the top border, below its two
    // strokes: the glass 8 % brighter. Just below the band: the glass.
    let s = shot.scale;
    let row = |y: f32| shot.row_mean((y * s) as i32, (200.0 * s) as i32, (320.0 * s) as i32);
    let inside = shot.at(260.0, 160.0);
    assert!(
        near(inside, glass, 3.0),
        "inside {inside:?}, glass {glass:?}"
    );
    let band = row(60.0 + 4.0);
    let want = glass.map(|v| (v * (1.0 + LENS_LIGHT)).min(255.0));
    assert!(near(band, want, 3.0), "band {band:?}, expected {want:?}");
    let below = row(60.0 + LENS_BAND + 3.0);
    assert!(
        near(below, glass, 3.0),
        "below the band {below:?}, glass {glass:?}"
    );
    // The left band too, mid-height.
    let left = shot.at(100.0 + 4.0, 160.0);
    assert!(
        near(left, want, 4.0),
        "left band {left:?}, expected {want:?}"
    );
}

#[test]
fn plates_share_one_brush_per_material_and_parameters() {
    let stage = Stage::new((400.0, 300.0));
    stage.block(GREY, 0.0, 0.0, 400.0, 300.0);
    let glass = stage.ui.glass().unwrap();
    let before = glass.brushes_made();
    let _a = stage.plate(Kind::Frosted, 10.0, 10.0, 100.0, 100.0);
    let _b = stage.plate(Kind::Frosted, 150.0, 10.0, 100.0, 100.0);
    let _c = stage.plate(Kind::Clear, 10.0, 150.0, 100.0, 100.0);
    assert_eq!(glass.brushes_made() - before, 2);
    let mut softer = Material::new(Kind::Frosted);
    softer.overrides.blur = Some(30.0);
    let _d = stage.plate_of(softer, 150.0, 150.0, 100.0, 100.0);
    assert_eq!(glass.brushes_made() - before, 3);
    // Each still shows what is behind it.
    let shot = stage.shot();
    assert!(near(shot.at(60.0, 60.0), shot.at(200.0, 60.0), 1.0));
}

/// A slider drawn along its range left a brush and four drawings behind at
/// every step, for as long as the program ran.
#[test]
fn what_no_plate_is_drawn_with_is_let_go() {
    let stage = Stage::new((400.0, 300.0));
    let (ui, glass) = (&stage.ui, stage.ui.glass().unwrap());
    let still = stage.plate(Kind::Satin, 10.0, 10.0, 100.0, 100.0);
    let moved = stage.plate(Kind::Frosted, 150.0, 10.0, 200.0, 200.0);
    let surfaces = ui.surfaces().live();
    for step in 0..200 {
        let mut m = Material::new(Kind::Frosted);
        m.overrides.blur = Some(20.0 + step as f32 * 0.1);
        moved.set_material(ui, m).unwrap();
        moved.set_radius(ui, step as f32 * 0.25).unwrap();
    }
    assert!(glass.held() < 100, "{} kept", glass.held());
    let more = ui.surfaces().live() - surfaces;
    assert!(more < 60, "{more} more drawings");
    // Nor is the rest kept once memory is given back.
    glass.forget();
    let now = ui.surfaces().live();
    assert!(now <= surfaces, "{now} drawings after {surfaces}");
    // What a plate is drawn with stayed.
    let made = glass.brushes_made();
    still.show_frame(ui, false).unwrap();
    still.show_frame(ui, true).unwrap();
    moved.show_frame(ui, false).unwrap();
    assert_eq!(glass.brushes_made(), made);
}

/// Every plate and every window with glass was listed for good, each keeping
/// its place in memory: a settings window opened again and again left some.
#[test]
fn plates_and_windows_that_went_are_not_listed() {
    let stage = Stage::new((200.0, 120.0));
    let glass = stage.ui.glass().unwrap();
    let before = glass.listed();
    for _ in 0..40 {
        drop(stage.plate(Kind::Frosted, 10.0, 10.0, 80.0, 40.0));
        let of = Rc::new(());
        glass.watch_for(&of, |_| {});
    }
    let after = glass.listed();
    assert!(after.0 <= before.0 + 1, "plates: {before:?} {after:?}");
    assert!(after.1 <= before.1 + 1, "watchers: {before:?} {after:?}");
    // One that is there is told; one that went is not.
    let told = Rc::new(Cell::new(0));
    glass.watch_for(&told, |t| t.set(t.get() + 1));
    let gone = Rc::new(Cell::new(0));
    let heard = Rc::clone(&told);
    glass.watch_for(&gone, move |_| heard.set(100));
    drop(gone);
    glass.force(&stage.ui, Some(State::Fallback));
    assert_eq!(told.get(), 1);
}

#[test]
fn without_a_backdrop_glass_is_its_tint_and_in_high_contrast_the_window_colour() {
    let stage = Stage::new((640.0, 300.0));
    stage.block(WHITE, 0.0, 0.0, 640.0, 300.0);
    let frosted = stage.plate(Kind::Frosted, 20.0, 60.0, 180.0, 160.0);
    let liquid = stage.plate(Kind::Liquid, 230.0, 60.0, 180.0, 160.0);
    let _solid = stage.plate(Kind::Solid, 440.0, 60.0, 180.0, 160.0);
    let glass = stage.ui.glass().unwrap();
    glass.force(&stage.ui, Some(State::Fallback));
    let shot = stage.shot();
    shot.save("fallback");
    for (plate, x) in [(&frosted, 110.0), (&liquid, 320.0)] {
        let want = bytes(over(plate.material().fallback(Theme::Dark), WHITE));
        let got = shot.at(x, 140.0);
        assert!(
            near(got, want, 2.0),
            "{:?}: {got:?}, expected {want:?}",
            plate.material().kind
        );
        // No lens: the band is the same as the inside.
        let band = shot.at(x, 60.0 + LENS_BAND / 2.0);
        assert!(near(band, got, 2.0) || plate.material().kind != Kind::Liquid);
    }
    assert_eq!(
        Material::new(Kind::Frosted).fallback(Theme::Dark).a,
        FALLBACK_OPACITY
    );
    glass.force(&stage.ui, Some(State::HighContrast));
    let shot = stage.shot();
    // SAFETY: a plain query.
    let window = unsafe { GetSysColor(COLOR_WINDOW) };
    let want = [window & 0xFF, (window >> 8) & 0xFF, (window >> 16) & 0xFF].map(|v| v as f32);
    for x in [110.0, 320.0, 530.0] {
        assert!(
            near(shot.at(x, 140.0), want, 1.0),
            "{x}: {:?}",
            shot.at(x, 140.0)
        );
    }
    // No shadow.
    assert!(near(shot.at(110.0, 226.0), bytes(WHITE), 1.0));
    // The tokens are the system's too. Windows says that a contrast theme
    // is on before its colours are there: they are read again when they are.
    let real = tokens::system().unwrap();
    let told = Rc::new(Cell::new(0));
    glass.watch({
        let told = Rc::clone(&told);
        move || told.set(told.get() + 1)
    });
    tokens::set_system(Some(System {
        window: TEXT_PRIMARY.dark,
        ..real
    }));
    // SAFETY: a message to the test's own window.
    unsafe { SendMessageW(stage.window.hwnd().unwrap(), WM_SYSCOLORCHANGE, None, None) };
    assert_eq!((tokens::system(), told.get()), (Some(real), 1));
    // Then as Windows allows now.
    glass.force(&stage.ui, None);
    assert_eq!(
        tokens::system().is_some(),
        windows_state(None, None) == State::HighContrast
    );
    let shot = stage.shot();
    let p = Material::new(Kind::Frosted).params(Theme::Dark).unwrap();
    let now = match windows_state(None, None) {
        State::Glass => bytes(over(p.tint, saturate(WHITE, p.saturation))),
        State::Fallback => bytes(over(
            Material::new(Kind::Frosted).fallback(Theme::Dark),
            WHITE,
        )),
        State::HighContrast => want,
    };
    let got = shot.at(110.0, 140.0);
    assert!(near(got, now, 3.0), "{got:?}, expected {now:?}");
}

#[test]
fn glass_at_rest_paints_nothing_and_runs_nothing() {
    let stage = Stage::new((900.0, 300.0));
    stage.block(GREY, 0.0, 0.0, 900.0, 300.0);
    let _plates: Vec<Plate> = Kind::ALL
        .iter()
        .enumerate()
        .map(|(i, &k)| stage.plate(k, 10.0 + 148.0 * i as f32, 60.0, 130.0, 160.0))
        .collect();
    let _ = stage.shot();
    let painted = stage.ui.surfaces().redraws();
    let started = stage.ui.motion().started();
    stage
        .ui
        .run_until(|| false, Duration::from_secs(1))
        .unwrap();
    assert_eq!(stage.ui.surfaces().redraws(), painted);
    assert_eq!(stage.ui.motion().started(), started);
    assert_eq!(stage.ui.motion().running(), 0);
}

/// `02` §3's numbers, as the materials give them.
#[test]
fn materials_are_the_design_systems() {
    let p = |k: Kind, t: Theme| Material::new(k).params(t).unwrap();
    assert_eq!(
        p(Kind::Frosted, Theme::Dark).tint,
        Color::rgb(0x1A1A1E).with_alpha(0.38)
    );
    assert_eq!(p(Kind::Frosted, Theme::Light).tint.a, 0.10);
    assert_eq!(p(Kind::Satin, Theme::Dark).blur, 48.0);
    // Smoked stays dark in the light theme.
    assert_eq!(
        p(Kind::Smoked, Theme::Light).tint,
        p(Kind::Smoked, Theme::Dark).tint
    );
    assert_eq!(p(Kind::Liquid, Theme::Dark).saturation, 1.6);
}

#[test]
fn without_a_backdrop_glass_is_its_tint_at_92_percent() {
    let frosted = Material::new(Kind::Frosted).fallback(Theme::Dark);
    assert_eq!(frosted, Color::rgb(0x1A1A1E).with_alpha(0.92));
    assert_eq!(Material::new(Kind::Smoked).fallback(Theme::Light).a, 0.92);
    assert_eq!(Material::new(Kind::Satin).fallback(Theme::Light).r, 1.0);
    // Clear's white tint in the dark theme, as it shows over the window's
    // background: dark, under light text.
    let clear = Material::new(Kind::Clear).fallback(Theme::Dark);
    assert!(
        clear.r.max(clear.g).max(clear.b) < 0.1 && clear.a == 0.92,
        "{clear:?}"
    );
    assert_eq!(
        Material::new(Kind::Solid).fallback(Theme::Dark),
        BG_OVERLAY.dark
    );
}

/// A plate that follows its visual's size as it grows keeps following it
/// when its glass is hidden (a theme over it, `04` S6) or its material
/// changes: neither sets its size back to the one at rest.
#[test]
fn a_plate_growing_with_its_visual_keeps_its_size_when_restyled() {
    let stage = Stage::new((420.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 320.0);
    let plate = stage.plate(Kind::Frosted, 20.0, 20.0, 120.0, 60.0);
    plate.show_shadow(false).unwrap();
    plate.follow_size(&stage.ui).unwrap();
    // What its visual follows: a size of 360 × 260.
    let c = stage.ui.compositor();
    let target = c.CreateContainerVisual().unwrap();
    target.SetSize(Vector2 { X: 360.0, Y: 260.0 }).unwrap();
    let follow = stage
        .ui
        .motion()
        .expression(
            "t.Size",
            &[(
                "t",
                &target
                    .cast::<windows::UI::Composition::CompositionObject>()
                    .unwrap(),
            )],
        )
        .unwrap();
    plate
        .visual()
        .StartAnimation(&windows::core::HSTRING::from("Size"), &follow)
        .unwrap();
    let red = c.CreateColorBrushWithColor(ui_color(RED)).unwrap();
    plate
        .set_layers(
            &stage.ui,
            &[red
                .cast::<windows::UI::Composition::CompositionBrush>()
                .unwrap()],
        )
        .unwrap();
    // Far past its size at rest: the layer, before and after.
    let far = |shot: &Shot| shot.at(320.0, 240.0);
    let before = far(&stage.shot());
    assert!(near(before, bytes(RED), 12.0), "{before:?}");
    plate.show_glass(&stage.ui, false).unwrap();
    plate
        .set_material(&stage.ui, Material::new(Kind::Smoked))
        .unwrap();
    let shot = stage.shot();
    shot.save("growing-restyled");
    let after = far(&shot);
    assert!(near(after, bytes(RED), 12.0), "{after:?}");
}

/// The island hangs from the screen's edge: a curve of its own glass leads
/// from the edge into each side, and its corners open with its height.
#[test]
fn a_plate_hanging_from_an_edge_curves_into_it() {
    let stage = Stage::new((420.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 320.0);
    let (run, ear) = (40.0, 24.0);
    // Its first 40 DIPs are past the window's top.
    let plate = stage.plate(Kind::Solid, 110.0, -run, 200.0, 60.0 + run);
    plate.show_shadow(false).unwrap();
    plate.show_frame(&stage.ui, false).unwrap();
    plate.follow_size(&stage.ui).unwrap();
    let corners = [(60.0 + run, 8.0), (200.0 + run, 60.0)];
    plate.follow_radius(&stage.ui, Some(corners)).unwrap();
    plate.set_ears(&stage.ui, Some((ear, run))).unwrap();
    let grey = bytes(GREY);
    let shot = stage.shot();
    shot.save("hanging");
    let own = shot.at(210.0, 20.0);
    assert!(!near(own, grey, 12.0), "the plate is not the ground");
    for (name, side, out) in [("left", 110.0, -1.0), ("right", 310.0, 1.0)] {
        // Beside it, at the edge: its glass; further down: the ground.
        let in_ear = shot.at(side + out * 4.0, 4.0);
        assert!(near(in_ear, own, 4.0), "{name}: {in_ear:?} {own:?}");
        let under = shot.at(side + out * 18.0, 18.0);
        assert!(near(under, grey, 4.0), "{name}: {under:?}");
        // No line between it and the plate.
        let y = (3.0 * shot.scale) as i32;
        for x in -2..=2 {
            let p = shot.px((side * shot.scale).round() as i32 + x, y);
            assert!(near(p.map(f32::from), own, 6.0), "{name} at {x}: {p:?}");
        }
    }
    // Small, its corner is small; grown, large.
    let corner = |shot: &Shot, foot: f32| shot.at(110.0 + 8.0, foot - 8.0);
    assert!(near(corner(&shot, 60.0), own, 4.0));
    plate
        .visual()
        .SetSize(Vector2 {
            X: 200.0,
            Y: 200.0 + run,
        })
        .unwrap();
    // Drawn anew for another reason: both stay.
    plate
        .set_material(&stage.ui, Material::new(Kind::Smoked))
        .unwrap();
    plate
        .set_material(&stage.ui, Material::new(Kind::Solid))
        .unwrap();
    let shot = stage.shot();
    shot.save("hanging-grown");
    let cut = corner(&shot, 200.0);
    assert!(near(cut, grey, 4.0), "{cut:?}");
    assert!(near(shot.at(110.0 - 4.0, 4.0), own, 4.0));
    // Without them, nothing is beside it.
    plate.set_ears(&stage.ui, None).unwrap();
    let shot = stage.shot();
    assert!(near(shot.at(110.0 - 4.0, 4.0), grey, 4.0));
}

/// The light line at the ends of the bar's plates (0.2.4) shows only when it
/// is asked for; the glass is the same without it.
#[test]
fn a_plate_s_edge_shows_only_when_asked() {
    let stage = Stage::new((420.0, 320.0));
    stage.block(GREY, 0.0, 0.0, 420.0, 320.0);
    let plate = stage.plate(Kind::Frosted, 40.0, 40.0, 200.0, 120.0);
    plate.show_shadow(false).unwrap();
    // How much lighter the plate's end is than the glass beside it.
    let end = |shot: &Shot| {
        let (x, y) = ((40.0 * shot.scale) as i32, (100.0 * shot.scale) as i32);
        let line = (0..2).map(|dx| shot.image.rgb(x + dx, y)[1] as f32);
        line.fold(0.0, f32::max) - shot.at(46.0, 100.0)[1]
    };
    let inside = |shot: &Shot| shot.at(140.0, 100.0);
    let with = stage.shot();
    plate.show_edge(&stage.ui, false).unwrap();
    let without = stage.shot();
    without.save("plate-without-edge");
    assert!(end(&with) > 10.0, "{}", end(&with));
    assert!(end(&without).abs() < 6.0, "{}", end(&without));
    let (a, b) = (inside(&with), inside(&without));
    assert!(near(a, b, 6.0), "{a:?} {b:?}");
    // Its highlight and its glass stay when it comes back.
    plate.show_edge(&stage.ui, true).unwrap();
    assert!(end(&stage.shot()) > 10.0);
}
