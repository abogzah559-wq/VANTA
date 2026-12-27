//! The window host on the real compositor: a window shows a card, a lost
//! device is replaced with everything painted again, a resume or a display
//! change finds a lost device, a new monitor scale paints at the new size,
//! nothing is painted at rest. The windows open off every screen and never
//! take the focus.
#![allow(unsafe_code)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use vanta_ui::surface::{pixels, Surface};
use vanta_ui::tokens::{radius, Color, Theme, BG_BASE, BG_RAISED};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::Foundation::Size;
use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, GetWindowRect, IsWindow, SendMessageW, GWL_EXSTYLE, GWL_STYLE,
    PBT_APMRESUMEAUTOMATIC, WINDOW_EX_STYLE, WINDOW_STYLE, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_POWERBROADCAST,
};
use windows_numerics::{Vector2, Vector3};

const CARD: Size = Size {
    Width: 240.0,
    Height: 160.0,
};

struct Scene {
    ui: Rc<Ui>,
    window: Window,
    card: Surface,
}

fn options() -> WindowOptions<'static> {
    WindowOptions {
        title: "vanta-ui test",
        size: (400.0, 300.0),
        position: Some(common::offscreen()),
        quiet: true,
        theme: Theme::Dark,
        title_bar: None,
        scale: None,
        ..WindowOptions::default()
    }
}

/// A window with a card in its middle, shown and settled.
fn scene(ui: Rc<Ui>) -> Scene {
    let window = Window::new(&ui, &options()).unwrap();
    let card = ui
        .surfaces()
        .create(CARD, window.scale(), common::card(Theme::Dark))
        .unwrap();
    let sprite = ui.compositor().CreateSpriteVisual().unwrap();
    sprite.SetBrush(card.brush()).unwrap();
    window
        .root()
        .Children()
        .unwrap()
        .InsertAtTop(&sprite)
        .unwrap();
    let painted = card.clone();
    window.set_layout(move |w| {
        let (width, height) = w.size();
        painted.resize(CARD, w.scale()).unwrap();
        sprite
            .SetSize(Vector2 {
                X: CARD.Width,
                Y: CARD.Height,
            })
            .unwrap();
        sprite
            .SetOffset(Vector3 {
                X: ((width - CARD.Width) / 2.0).round(),
                Y: ((height - CARD.Height) / 2.0).round(),
                Z: 0.0,
            })
            .unwrap();
    });
    settle(&ui);
    Scene { ui, window, card }
}

/// Lets the compositor show what was set.
fn settle(ui: &Ui) {
    ui.run_until(|| false, Duration::from_millis(400)).unwrap();
}

fn near(got: [u8; 3], want: Color) -> bool {
    let want = [want.r, want.g, want.b].map(|v| (v * 255.0).round() as i32);
    got.iter()
        .zip(want)
        .all(|(&g, w)| (i32::from(g) - w).abs() <= 2)
}

/// The window shows the card: its middle and the inside of its corner in
/// `bg.raised`, the corner's outside and the window in `bg.base`.
fn assert_card(s: &Scene) {
    let image = common::capture(s.window.hwnd().unwrap(), true).unwrap();
    let scale = s.window.scale();
    let (width, height) = s.window.size();
    let left = ((width - CARD.Width) / 2.0).round() * scale;
    let top = ((height - CARD.Height) / 2.0).round() * scale;
    let at = |x: f32, y: f32| image.rgb(x as i32, y as i32);
    let raised = BG_RAISED.get(Theme::Dark);
    let base = BG_BASE.get(Theme::Dark);
    let middle = at(
        left + CARD.Width * scale / 2.0,
        top + CARD.Height * scale / 2.0,
    );
    assert!(near(middle, raised), "card middle {middle:?}");
    let corner = at(left + 1.0, top + 1.0);
    assert!(near(corner, base), "outside the rounded corner {corner:?}");
    let r = radius::LG * scale;
    let inside = at(left + r, top + r);
    assert!(near(inside, raised), "inside the rounded corner {inside:?}");
    let window = at(2.0, 2.0);
    assert!(near(window, base), "window background {window:?}");
}

#[test]
fn a_window_shows_a_rounded_card() {
    let s = scene(Ui::new().unwrap());
    assert_card(&s);
}

/// Larger than any surface may be: it keeps the size it has, and takes the
/// next one it is given.
#[test]
fn a_size_a_surface_cannot_have_changes_nothing() {
    let s = scene(Ui::new().unwrap());
    let scale = s.card.scale();
    let far = Size {
        Width: 1e9,
        Height: 1e9,
    };
    assert!(s.card.resize(far, scale).is_err());
    assert_eq!(s.card.size(), CARD);
    settle(&s.ui);
    assert_card(&s);
    let half = Size {
        Width: CARD.Width / 2.0,
        ..CARD
    };
    s.card.resize(half, scale).unwrap();
    assert_eq!(s.card.size(), half);
}

/// Small surfaces are drawn by a device of their own: one that grows past
/// them, and back, shows what it is painted with all along, and so do both
/// when the devices are replaced.
#[test]
fn a_surface_that_grows_large_and_small_again_keeps_its_picture() {
    let s = scene(Ui::new().unwrap());
    let scale = s.card.scale();
    let brush = s.card.brush().clone();
    let shown = |what: &str| {
        settle(&s.ui);
        let image = common::capture(s.window.hwnd().unwrap(), true).unwrap();
        let (w, h) = s.window.size();
        let middle = image.rgb((w * scale / 2.0) as i32, (h * scale / 2.0) as i32);
        let raised = BG_RAISED.get(Theme::Dark);
        assert!(near(middle, raised), "{what}: {middle:?}");
    };
    let large = Size {
        Width: 1000.0,
        Height: 700.0,
    };
    s.card.resize(large, scale).unwrap();
    assert_eq!(s.card.size(), large);
    shown("large");
    s.ui.device().replace().unwrap();
    s.ui.surfaces().redraw_all().unwrap();
    shown("large, on a new device");
    s.card.resize(CARD, scale).unwrap();
    settle(&s.ui);
    assert_card(&s);
    s.ui.device().replace().unwrap();
    s.ui.surfaces().redraw_all().unwrap();
    settle(&s.ui);
    assert_card(&s);
    assert_eq!(&brush, s.card.brush(), "what shows it is the same");
    s.ui.device().trim().unwrap();
}

#[test]
fn a_removed_device_is_replaced_and_every_surface_painted_again() {
    let _only = common::exclusive();
    let (make, device) = common::removable();
    let s = scene(Ui::with(make).unwrap());
    let painted = s.ui.surfaces().redraws();
    common::remove(&device);
    let replaced =
        s.ui.run_until(|| s.ui.device().recoveries() == 1, Duration::from_secs(10))
            .unwrap();
    assert!(replaced, "the lost device was not noticed");
    assert!(!s.ui.device().is_lost());
    assert_eq!(s.ui.surfaces().redraws(), painted + 1);
    settle(&s.ui);
    assert_card(&s);
}

/// Removes the device and sends the window `message` before the loop sees
/// the removal: the window procedure alone must replace the device.
fn lost_then(message: u32, wparam: usize) {
    let _only = common::exclusive();
    let (make, device) = common::removable();
    let s = scene(Ui::with(make).unwrap());
    common::remove(&device);
    // SAFETY: a message to this thread's own window, handled synchronously.
    unsafe {
        SendMessageW(
            s.window.hwnd().unwrap(),
            message,
            Some(WPARAM(wparam)),
            None,
        );
    }
    assert_eq!(s.ui.device().recoveries(), 1);
    settle(&s.ui);
    assert_card(&s);
}

#[test]
fn a_resume_from_sleep_finds_a_lost_device() {
    lost_then(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize);
}

#[test]
fn a_display_change_finds_a_lost_device() {
    lost_then(WM_DISPLAYCHANGE, 0);
}

#[test]
fn a_new_monitor_scale_paints_at_the_new_size() {
    let s = scene(Ui::new().unwrap());
    let hwnd = s.window.hwnd().unwrap();
    let size = s.window.size();
    let dpi = (s.window.scale() * 96.0 * 1.5).round() as u32;
    let scale = dpi as f32 / 96.0;
    let mut r = RECT::default();
    // SAFETY: valid out slots; then a message to this thread's own window
    // with the rectangle Windows would suggest, alive through the call.
    // The frame keeps the window's real DPI (only the message is made up),
    // so the suggested rectangle is the new client size plus that frame.
    unsafe {
        GetWindowRect(hwnd, &mut r).unwrap();
        let mut outer = RECT {
            left: 0,
            top: 0,
            right: (size.0 * scale).round() as i32,
            bottom: (size.1 * scale).round() as i32,
        };
        AdjustWindowRectExForDpi(
            &mut outer,
            WINDOW_STYLE(GetWindowLongW(hwnd, GWL_STYLE) as u32),
            false,
            WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32),
            GetDpiForWindow(hwnd),
        )
        .unwrap();
        let suggested = RECT {
            left: r.left,
            top: r.top,
            right: r.left + outer.right - outer.left,
            bottom: r.top + outer.bottom - outer.top,
        };
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            Some(WPARAM((dpi | (dpi << 16)) as usize)),
            Some(LPARAM(&raw const suggested as isize)),
        );
    }
    assert_eq!(s.window.scale(), scale);
    assert_eq!(s.card.scale(), scale);
    assert_eq!(
        s.card.pixel_size(),
        (pixels(CARD.Width, scale), pixels(CARD.Height, scale))
    );
    let (w, h) = s.window.size();
    assert!(
        (w - size.0).abs() < 1.0 && (h - size.1).abs() < 1.0,
        "{size:?} became {w}×{h} DIPs"
    );
    settle(&s.ui);
    assert_card(&s);
}

#[test]
fn nothing_is_painted_at_rest() {
    let s = scene(Ui::new().unwrap());
    let painted = s.ui.surfaces().redraws();
    s.ui.run_until(|| false, Duration::from_secs(1)).unwrap();
    assert_eq!(s.ui.surfaces().redraws(), painted);
}

#[test]
fn closures_posted_from_any_thread_run_on_the_ui_thread() {
    let ui = Ui::new().unwrap();
    let poster = ui.poster().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        assert!(poster.post(move || tx.send(std::thread::current().id()).unwrap()));
    })
    .join()
    .unwrap();
    let ran = Cell::new(None);
    let done = || {
        if let Ok(id) = rx.try_recv() {
            ran.set(Some(id));
        }
        ran.get().is_some()
    };
    assert!(ui.run_until(done, Duration::from_secs(5)).unwrap());
    assert_eq!(ran.get(), Some(std::thread::current().id()));
}

/// The settings window did not open again while something that reads for
/// it was still at work: what it read is posted, so it held the thread's
/// queue, and Windows makes no second one.
#[test]
fn a_new_ui_comes_while_something_still_posts_to_the_one_before() {
    let ui = Ui::new().unwrap();
    let early = ui.poster().unwrap();
    drop(ui);
    let s = scene(Ui::new().unwrap());
    assert_card(&s);
    let late = s.ui.poster().unwrap();
    let ran = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let ran_all = |n| ran.load(std::sync::atomic::Ordering::SeqCst) == n;
    let post = |poster: &vanta_ui::Poster| {
        let ran = std::sync::Arc::clone(&ran);
        assert!(poster.post(move || {
            ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
    };
    post(&early);
    post(&late);
    assert!(s
        .ui
        .run_until(|| ran_all(2), Duration::from_secs(5))
        .unwrap());
    // Whoever held it is done: this UI goes on by itself.
    drop((early, late));
    let fired = Rc::new(Cell::new(false));
    let f = Rc::clone(&fired);
    let _timer = s.ui.after(Duration::from_millis(50), move || f.set(true));
    assert!(s
        .ui
        .run_until(|| fired.get(), Duration::from_secs(5))
        .unwrap());
    post(&s.ui.poster().unwrap());
    assert!(s
        .ui
        .run_until(|| ran_all(3), Duration::from_secs(5))
        .unwrap());
    // And one after it.
    drop(s);
    let s = scene(Ui::new().unwrap());
    assert_card(&s);
}

#[test]
fn a_window_closes_once_and_with_its_last_handle() {
    let ui = Ui::new().unwrap();
    let window = Window::new(&ui, &options()).unwrap();
    let closed = Rc::new(Cell::new(0));
    let count = Rc::clone(&closed);
    window.on_closed(move || count.set(count.get() + 1));
    window.close();
    window.close();
    assert_eq!(closed.get(), 1);
    assert!(window.hwnd().is_none());

    let dropped = Window::new(&ui, &options()).unwrap();
    let hwnd = dropped.hwnd().unwrap();
    drop(dropped);
    // SAFETY: a query on a handle that may be gone.
    assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
}

/// The size the user gives VANTA's windows ([`Ui::set_zoom`]): those shown
/// and those made later are drawn at it on their monitor's scale, each as
/// large in its own units as it was; one with a scale of its own stays.
#[test]
fn windows_are_drawn_at_the_size_the_user_gives_them() {
    let ui = Ui::new().unwrap();
    let small = |at| WindowOptions {
        size: (200.0, 120.0),
        scale: at,
        ..options()
    };
    let window = Window::new(&ui, &small(None)).unwrap();
    let fixed = Window::new(&ui, &small(Some(1.0))).unwrap();
    let (scale, size) = (window.scale(), window.size());
    let outer = |w: &Window| {
        let mut r = RECT::default();
        // SAFETY: a live window; the rectangle is this frame's.
        unsafe { GetWindowRect(w.hwnd().unwrap(), &mut r) }.unwrap();
        r
    };
    let before = outer(&window);
    ui.set_zoom(1.5);
    assert_eq!(ui.zoom(), 1.5);
    assert!((window.scale() - scale * 1.5).abs() < 1e-4);
    let wide = outer(&window);
    assert_eq!((wide.left, wide.top), (before.left, before.top));
    let now = window.size();
    assert!((now.0 - size.0).abs() <= 1.0 && (now.1 - size.1).abs() <= 1.0);
    assert_eq!(fixed.scale(), 1.0);
    let later = Window::new(&ui, &small(None)).unwrap();
    assert!((later.scale() - scale * 1.5).abs() < 1e-4);
    ui.set_zoom(1.0);
    assert!((window.scale() - scale).abs() < 1e-4);
    let back = outer(&window);
    assert!((back.right - before.right).abs() <= 1 && (back.bottom - before.bottom).abs() <= 1);
}

/// A window the screen has no room for at a larger size is cut to it, and
/// has its own size again once there is room.
#[test]
fn a_window_the_screen_cuts_has_its_size_again() {
    let ui = Ui::new().unwrap();
    let large = WindowOptions {
        size: (1000.0, 600.0),
        ..options()
    };
    let window = Window::new(&ui, &large).unwrap();
    let size = window.size();
    // More than any screen has room for.
    ui.set_zoom(8.0);
    let cut = window.size();
    assert!(cut.0 < size.0 && cut.1 < size.1, "{cut:?}");
    ui.set_zoom(6.0);
    ui.set_zoom(1.0);
    let back = window.size();
    assert!(
        (back.0 - size.0).abs() <= 1.0 && (back.1 - size.1).abs() <= 1.0,
        "{size:?} {back:?}"
    );
}

/// A timer Windows fires while the UI thread ends (its message pump runs
/// once more as COM is let go) finds no UI, instead of the thread's state
/// already gone: that aborted the process.
#[test]
fn a_timer_firing_as_its_thread_ends_finds_no_ui() {
    struct AtEnd(mpsc::Sender<std::thread::Result<bool>>);
    impl Drop for AtEnd {
        fn drop(&mut self) {
            let found = std::panic::catch_unwind(|| Ui::current().is_some());
            let _ = self.0.send(found);
        }
    }
    thread_local! {
        static AT_END: std::cell::RefCell<Option<AtEnd>> = const { std::cell::RefCell::new(None) };
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        // Kept before the UI's own state, so it is let go after it.
        AT_END.with(|a| *a.borrow_mut() = Some(AtEnd(tx)));
        assert!(Ui::current().is_none());
    })
    .join()
    .unwrap();
    let found = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the thread's end ran");
    assert!(
        matches!(found, Ok(false)),
        "the UI looked for after the thread's state was gone: {found:?}"
    );
}

/// Windows puts a new window down the screen from the one before it, and
/// its size is the app's: on a small screen it was partly outside.
#[test]
fn a_new_window_lies_within_its_screen() {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    for size in [(9000.0, 700.0), (700.0, 9000.0), (300.0, 200.0)] {
        let window = Window::new(
            &ui,
            &WindowOptions {
                size,
                hidden: true,
                ..WindowOptions::default()
            },
        )
        .unwrap();
        let hwnd = window.hwnd().unwrap();
        let mut at = RECT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain queries of a window of this thread, into locals.
        unsafe {
            GetWindowRect(hwnd, &mut at).unwrap();
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            assert!(GetMonitorInfoW(monitor, &mut info).as_bool());
        }
        let area = info.rcWork;
        assert!(
            at.left >= area.left
                && at.top >= area.top
                && at.right <= area.right
                && at.bottom <= area.bottom,
            "{size:?}: {at:?} on {area:?}"
        );
        let (width, height) = window.size();
        assert!(width > 200.0 && height > 100.0, "{width} by {height}");
    }
}

/// Windows refuses the request when a word of it is wrong, and then the
/// memory stays with VANTA.
#[test]
fn the_heaps_give_back_what_they_keep() {
    drop((0..2000).map(|n| vec![1u8; 40 + n]).collect::<Vec<_>>());
    assert_eq!(vanta_ui::give_memory_back(), Ok(()));
}
