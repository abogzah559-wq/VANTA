//! A window's stand-in for the bar's minimise effect (`bar_flight`): a live
//! picture of the window, shown by DWM, laid exactly over it.
//!
//! Windows tells of a minimise only once the window is gone: measured, two
//! milliseconds after it, and what is put up in its place then needs a few
//! more. Where the screen is drawn in between, one frame shows the desktop.
//! So the stand-in is laid while the window is still there, as the button
//! that minimises it goes down ([`could_minimise`]): over the window itself
//! it changes nothing but a shade of its one-pixel border, and when the
//! window goes, it is what is there.
//!
//! It is laid over every other program's ordinary windows and under what
//! stays on top of them (the bar, the island, a small video), so neither the
//! window that comes forward next nor those are covered for a frame.
//!
//! `#![allow(unsafe_code)]`: windows, their order and DWM's thumbnails are
//! Win32 calls.
#![allow(unsafe_code)]

use std::sync::OnceLock;

use vanta_ui::widgets::picture::Pixels;
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_RECTSOURCE, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetTopWindow, GetWindow, GetWindowLongPtrW,
    RegisterClassW, SetWindowPos, ShowWindow, GWL_EXSTYLE, GW_HWNDNEXT, GW_HWNDPREV, HTCAPTION,
    HTCLIENT, HTERROR, HTMINBUTTON, HTNOWHERE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// Where a program that draws its own title may have its minimise button:
/// this deep from the window's top and this far from either side, DIPs.
const TITLE: f32 = 56.0;
const ENDS: std::ops::Range<f32> = 40.0..160.0;
/// Where Windows has it: so far from the window's end, the third button of
/// three.
const THIRD: std::ops::Range<f32> = 92.0..150.0;
/// How round Windows 11 makes a window's corners, DIPs.
const CORNER: f32 = vanta_ui::tokens::radius::WINDOW;

/// A live picture of a window where the window shows, until dropped.
pub struct StandIn {
    window: HWND,
    thumbnail: isize,
    /// The part of the window it shows, screen pixels.
    shown: RECT,
}

impl StandIn {
    /// Over `hwnd`, whose whole rectangle (invisible borders included) is
    /// `whole`: what of it is in `within`. `gone` when it is minimised
    /// already.
    pub fn lay(hwnd: isize, whole: RECT, within: RECT, gone: bool) -> Option<Self> {
        let source = HWND(hwnd as *mut _);
        let window = create_window(RECT::default())?;
        // SAFETY: the live window made above; the thumbnail is given back
        // in `Drop`.
        let thumbnail = match unsafe { DwmRegisterThumbnail(window, source) } {
            Ok(thumbnail) => thumbnail,
            Err(_) => {
                // SAFETY: our own window, destroyed once.
                unsafe {
                    let _ = DestroyWindow(window);
                }
                return None;
            }
        };
        let mut stand = Self {
            window,
            thumbnail,
            shown: RECT::default(),
        };
        // SAFETY: a plain query of it.
        let picture = unsafe { DwmQueryThumbnailSourceSize(thumbnail) }
            .map_or(whole, |size| thumbnail_rect(whole, (size.cx, size.cy)));
        let shown = intersect(picture, within);
        if is_empty(shown) {
            return None;
        }
        stand.shown = shown;
        let size = (shown.right - shown.left, shown.bottom - shown.top);
        let of = (shown.left - picture.left, shown.top - picture.top);
        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_RECTSOURCE
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            },
            rcSource: RECT {
                left: of.0,
                top: of.1,
                right: of.0 + size.0,
                bottom: of.1 + size.1,
            },
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
        };
        let after = above((!gone).then_some(source));
        // SAFETY: our own window and thumbnail.
        unsafe {
            DwmUpdateThumbnailProperties(thumbnail, &properties).ok()?;
            SetWindowPos(
                window,
                Some(after),
                shown.left,
                shown.top,
                size.0,
                size.1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .ok()?;
        }
        Some(stand)
    }

    pub fn window(&self) -> HWND {
        self.window
    }

    /// Takes it out of sight, for good.
    pub fn hide(&self) {
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
    }

    /// The part of the window it shows, screen pixels.
    pub fn shown(&self) -> RECT {
        self.shown
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        // SAFETY: both made in `lay`, given back once.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.thumbnail);
            let _ = DestroyWindow(self.window);
        }
    }
}

/// What to put a window after so that it is over every ordinary window, and
/// over `source` when that stays on top itself, but under whatever else
/// does.
fn above(source: Option<HWND>) -> HWND {
    let on_top = |hwnd: HWND| {
        // SAFETY: a plain query.
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
        style as u32 & WS_EX_TOPMOST.0 != 0
    };
    if let Some(source) = source.filter(|s| on_top(*s)) {
        // SAFETY: a plain query.
        return unsafe { GetWindow(source, GW_HWNDPREV) }.unwrap_or(HWND_TOPMOST);
    }
    let mut last = HWND_TOPMOST;
    // SAFETY: plain queries; a window that goes meanwhile ends the walk.
    unsafe {
        let mut at = GetTopWindow(None);
        while let Ok(hwnd) = at {
            if hwnd.is_invalid() || !on_top(hwnd) {
                break;
            }
            last = hwnd;
            at = GetWindow(hwnd, GW_HWNDNEXT);
        }
    }
    last
}

/// Shows `window` (one of ours) right under `over`, without the focus.
pub fn show_under(window: HWND, over: HWND) -> windows::core::Result<()> {
    // SAFETY: our own window. Showing and stacking are one call: shown at
    // the top first, it could show over the bar for a frame.
    unsafe {
        SetWindowPos(
            window,
            Some(over),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: standard forwarding; these windows handle no messages.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// A transparent window that takes no clicks, at `place`, hidden.
pub fn create_window(place: RECT) -> Option<HWND> {
    static CLASS: OnceLock<bool> = OnceLock::new();
    let class = w!("VantaBarFlight");
    // SAFETY: standard class registration and window creation on the UI
    // thread; whoever asked destroys it.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        CLASS.get_or_init(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            }) != 0
        });
        CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE,
            class,
            w!(""),
            WS_POPUP,
            place.left,
            place.top,
            place.right - place.left,
            place.bottom - place.top,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()
    }
}

pub fn intersect(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

pub fn is_empty(rect: RECT) -> bool {
    rect.right <= rect.left || rect.bottom <= rect.top
}

/// The part of `whole` (a window's rectangle, invisible resize borders
/// included) that its DWM thumbnail shows: `source`, its size. The
/// thumbnail leaves the invisible borders out, so drawn over `whole` it
/// came out larger and a border's width off. The borders are on the sides
/// and the bottom, of equal width; a maximised window can have one at the
/// top too, off the work area.
fn thumbnail_rect(whole: RECT, source: (i32, i32)) -> RECT {
    let (width, height) = (whole.right - whole.left, whole.bottom - whole.top);
    let (shown_width, shown_height) = source;
    if shown_width <= 0 || shown_height <= 0 || shown_width > width || shown_height > height {
        return whole;
    }
    let side = (width - shown_width) / 2;
    let top = (height - shown_height - side).max(0);
    RECT {
        left: whole.left + side,
        top: whole.top + top,
        right: whole.left + side + shown_width,
        bottom: whole.top + top + shown_height,
    }
}

/// A press of the mouse in a window.
#[derive(Clone, Copy)]
pub struct Press {
    /// Where, and where the window shows, screen pixels; `scale` of its DPI.
    pub at: POINT,
    pub window: RECT,
    pub scale: f32,
    /// Its title has a minimise button, as far as Windows knows.
    pub has_button: bool,
}

impl Press {
    /// Whether it could minimise the window. `hit` is what the window says
    /// is there (`WM_NCHITTEST`; none when it does not answer): its minimise
    /// button; its title, as which Windows often gives its own buttons (held,
    /// or where it reads from the right); or, for a program that draws its title, just its contents.
    pub fn could_minimise(&self, hit: Option<u32>) -> bool {
        let dips = |px: i32| px as f32 / self.scale;
        let deep = dips(self.at.y - self.window.top);
        let left = dips(self.at.x - self.window.left);
        let right = dips(self.window.right - self.at.x);
        let in_title = (0.0..TITLE).contains(&deep);
        match hit {
            Some(HTMINBUTTON) => true,
            // At the left in a window of a right-to-left Windows, which the
            // window does not always say of itself.
            Some(HTCAPTION) => {
                self.has_button && in_title && (THIRD.contains(&left) || THIRD.contains(&right))
            }
            None | Some(HTCLIENT | HTNOWHERE) => {
                in_title && (ENDS.contains(&left) || ENDS.contains(&right))
            }
            Some(hit) if hit == HTERROR as u32 => self.could_minimise(None),
            Some(_) => false,
        }
    }
}

/// `image`, a window's picture printed over black, with the corners Windows
/// 11 rounds see-through again: what DWM left clear there came out black,
/// and the colours along the arc darker by as much as it covers.
pub fn clear_corners(image: &mut Pixels, scale: f32) {
    let (w, h) = (image.width as usize, image.height as usize);
    let r = (CORNER * scale).round() as usize;
    if w < r * 2 || h < r * 2 || r == 0 || image.bgra.len() < w * h * 4 {
        return;
    }
    let at = |x: usize, y: usize| (y * w + x) * 4;
    // A window with square corners has something in them.
    let clear = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)]
        .into_iter()
        .all(|(x, y)| image.bgra[at(x, y)..][..3] == [0, 0, 0]);
    if !clear {
        return;
    }
    let round = r as f32;
    for y in 0..r {
        for x in 0..r {
            let (dx, dy) = (round - x as f32 - 0.5, round - y as f32 - 0.5);
            let inside = (round - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
            let alpha = (inside * 255.0).round() as u8;
            for (x, y) in [
                (x, y),
                (w - 1 - x, y),
                (x, h - 1 - y),
                (w - 1 - x, h - 1 - y),
            ] {
                let i = at(x, y);
                for c in 0..3 {
                    image.bgra[i + c] = image.bgra[i + c].min(alpha);
                }
                image.bgra[i + 3] = alpha;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Measured at 125 % (Muelle): the thumbnail leaves the invisible
    /// borders out.
    #[test]
    fn the_stand_in_covers_exactly_what_showed_of_the_window() {
        let cases = [
            // A window in its normal size: borders at the sides and bottom.
            (
                rect(200, 150, 1118, 757),
                (902, 599),
                rect(208, 150, 1110, 749),
            ),
            // Maximised: one more border at the top.
            (
                rect(-9, 26, 1929, 1089),
                (1920, 1045),
                rect(0, 35, 1920, 1080),
            ),
            // A maximised File Explorer draws up to its top edge.
            (
                rect(-9, 26, 1929, 1089),
                (1920, 1054),
                rect(0, 26, 1920, 1080),
            ),
            // A thumbnail size that does not fit leaves it as it is.
            (rect(0, 0, 100, 100), (120, 90), rect(0, 0, 100, 100)),
        ];
        for (whole, source, shown) in cases {
            assert_eq!(thumbnail_rect(whole, source), shown);
        }
    }

    /// Only a press that may minimise the window gets it ready: its button,
    /// or the ends of a title the program draws itself.
    #[test]
    fn a_press_counts_where_a_minimise_button_can_be() {
        let window = rect(100, 50, 1700, 950);
        let at = |x, y| POINT { x, y };
        let press = |x, y| Press {
            at: at(x, y),
            window,
            scale: 1.25,
            has_button: true,
        };
        let could = |hit, x, y| press(x, y).could_minimise(hit);
        assert!(could(Some(HTMINBUTTON), 1556, 60));
        // Wherever it is, if the window says so.
        assert!(could(Some(HTMINBUTTON), 900, 500));
        let close = Some(20);
        assert!(!could(close, 1690, 60));
        // Held, Windows' own buttons are its title: the third counts, the
        // others and what a window is dragged by do not.
        let title = Some(HTCAPTION);
        assert!(could(title, 1556, 60));
        // At the left where Windows reads from the right.
        assert!(could(title, 244, 60));
        for x in [1690, 1620, 1400, 400, 180, 110] {
            assert!(!could(title, x, 60), "{x}");
        }
        let none = Press {
            has_button: false,
            ..press(1556, 60)
        };
        assert!(!none.could_minimise(title));
        for hit in [Some(HTCLIENT), Some(HTNOWHERE), None, Some(HTERROR as u32)] {
            assert!(could(hit, 1600, 60), "{hit:?}");
            // Right to left, and programs with their buttons at the left.
            assert!(could(hit, 200, 110), "{hit:?}");
            assert!(!could(hit, 900, 60), "{hit:?}");
            assert!(!could(hit, 1600, 300), "{hit:?}");
        }
    }

    /// Printed over black, a round corner is black outside its arc; flying
    /// over a light desktop it must be clear there, and the same colour at
    /// its edge.
    #[test]
    fn round_corners_are_clear_again_and_square_ones_stay() {
        let plain = |v: u8| Pixels {
            width: 40,
            height: 30,
            bgra: [v, v, v, 255].repeat(40 * 30),
        };
        let mut square = plain(200);
        clear_corners(&mut square, 1.0);
        assert_eq!(square, plain(200));

        let mut round = plain(200);
        for (x, y) in [(0, 0), (39, 0), (0, 29), (39, 29)] {
            round.bgra[(y * 40 + x) * 4..][..3].fill(0);
        }
        clear_corners(&mut round, 1.0);
        for (x, y) in [(0, 0), (39, 0), (0, 29), (39, 29)] {
            assert_eq!(round.bgra[(y * 40 + x) * 4..][..4], [0, 0, 0, 0]);
        }
        // Inside nothing changes, and no colour is more than its cover.
        assert_eq!(round.bgra[(15 * 40 + 20) * 4..][..4], [200, 200, 200, 255]);
        assert_eq!(round.bgra[8 * 4..][..4], [200, 200, 200, 255]);
        assert!(round
            .bgra
            .chunks(4)
            .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]));
    }
}
