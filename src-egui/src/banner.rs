//! VANTA's own notification: a card with soft corners at the top of the
//! screen, the way macOS shows one. It slides in, stays a few seconds
//! (longer while the pointer is on it), and slides away; a click sends it
//! away at once. It never takes the keyboard from what is in front.
//!
//! When Windows isn't taking notifications (a game filling the screen, a
//! presentation) no card is shown: [`show`] says so and the caller leaves
//! the matter to Windows.

#![allow(unsafe_code)]

use crate::clock_face::Type;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// What a card is about: it picks the picture beside the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Note,
    Warning,
    Critical,
    Microphone,
    MicrophoneMuted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Card {
    kind: Kind,
    title: String,
    message: String,
}

/// The card, in points.
const WIDTH: f32 = 360.0;
/// Room around the card for its shadow.
const EDGE: f32 = 28.0;
/// From the screen's edges to the card.
const AWAY: f32 = 12.0;
const TILE: f32 = 40.0;
const PAD: f32 = 16.0;
const TEXT_FROM: f32 = PAD + TILE + 12.0;
const TEXT_WIDTH: f32 = WIDTH - TEXT_FROM - PAD;
const FAMILIES: &str = "Segoe UI";
const TITLE: Type = Type {
    size: 14.0,
    weight: 600,
};
const BODY: Type = Type {
    size: 13.0,
    weight: 400,
};

const ENTER: Duration = Duration::from_millis(220);
const LEAVE: Duration = Duration::from_millis(180);
const STAY: Duration = Duration::from_secs(5);
const STAY_CRITICAL: Duration = Duration::from_secs(8);
/// How long a card stays when another waits behind it.
const STAY_BUSY: Duration = Duration::from_millis(1500);
/// How far the card slides, in points.
const SLIDE: f32 = 28.0;

/// `text` cut to `width` with "…" when it is longer.
fn fitted(text: &str, width: f32, measure: &dyn Fn(&str) -> f32) -> String {
    if measure(text) <= width {
        return text.to_owned();
    }
    let mut kept: Vec<char> = text.chars().collect();
    while !kept.is_empty() {
        kept.pop();
        let cut: String = kept.iter().collect::<String>().trim_end().to_owned() + "…";
        if measure(&cut) <= width {
            return cut;
        }
    }
    "…".to_owned()
}

/// `text` on at most `lines` lines of `width`, broken between words; what
/// doesn't fit ends in "…".
fn wrapped(text: &str, width: f32, lines: usize, measure: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut words = text.split_whitespace().peekable();
    while words.peek().is_some() {
        if out.len() + 1 == lines {
            // The last line takes all that is left.
            let rest = words.by_ref().collect::<Vec<_>>().join(" ");
            out.push(fitted(&rest, width, measure));
            break;
        }
        let mut line = String::new();
        while let Some(word) = words.peek() {
            let longer = if line.is_empty() {
                (*word).to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && measure(&longer) > width {
                break;
            }
            line = longer;
            words.next();
        }
        out.push(fitted(&line, width, measure));
    }
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The tile's colour and the white drawing on it (in a 24-point box).
fn tile(kind: Kind) -> (&'static str, &'static str) {
    const BELL: &str = "<path d=\"M12 3a6 6 0 0 0-6 6v3.6l-1.7 3.4a1 1 0 0 0 .9 1.5h13.6a1 1 0 0 0 .9-1.5L18 12.6V9a6 6 0 0 0-6-6z\" fill=\"#fff\"/><path d=\"M9.8 19.4a2.3 2.3 0 0 0 4.4 0z\" fill=\"#fff\"/>";
    const MARK: &str = "<rect x=\"10.6\" y=\"4.6\" width=\"2.8\" height=\"10\" rx=\"1.4\" fill=\"#fff\"/><circle cx=\"12\" cy=\"18.2\" r=\"1.7\" fill=\"#fff\"/>";
    const MIC: &str = "<rect x=\"9\" y=\"3\" width=\"6\" height=\"11\" rx=\"3\" fill=\"#fff\"/><path d=\"M6 11.2a6 6 0 0 0 12 0M12 17.2v3.3M9 20.7h6\" fill=\"none\" stroke=\"#fff\" stroke-width=\"1.8\" stroke-linecap=\"round\"/>";
    const MIC_OFF: &str = "<rect x=\"9\" y=\"3\" width=\"6\" height=\"11\" rx=\"3\" fill=\"#fff\" fill-opacity=\"0.55\"/><path d=\"M6 11.2a6 6 0 0 0 12 0M12 17.2v3.3M9 20.7h6\" fill=\"none\" stroke=\"#fff\" stroke-opacity=\"0.55\" stroke-width=\"1.8\" stroke-linecap=\"round\"/><path d=\"M5 4.5l14 15\" stroke=\"#fff\" stroke-width=\"2\" stroke-linecap=\"round\"/>";
    match kind {
        Kind::Note => ("#7C6CFF", BELL),
        Kind::Warning => ("#F5A524", MARK),
        Kind::Critical => ("#FF453A", MARK),
        Kind::Microphone => ("#30B566", MIC),
        Kind::MicrophoneMuted => ("#FF453A", MIC_OFF),
    }
}

/// The card's drawing and its size in points (shadow room included).
fn drawing(
    card: &Card,
    rtl: bool,
    light: bool,
    measure: &dyn Fn(&str, Type) -> f32,
) -> (String, f32, f32) {
    let title = fitted(&card.title, TEXT_WIDTH, &|t| measure(t, TITLE));
    let body = wrapped(&card.message, TEXT_WIDTH, 2, &|t| measure(t, BODY));
    let height = if body.len() > 1 { 90.0 } else { 72.0 };
    let (w, h) = (WIDTH + EDGE * 2.0, height + EDGE * 2.0);
    let (back, line, ink, soft) = if light {
        ("#F7F7F9", "#000000", "#1B1B1F", "#5E5E66")
    } else {
        ("#232327", "#FFFFFF", "#F5F5F7", "#A9A9B2")
    };
    let (colour, glyph) = tile(card.kind);
    // The tile on the side reading starts from; the words beside it.
    let tile_x = if rtl {
        EDGE + WIDTH - PAD - TILE
    } else {
        EDGE + PAD
    };
    let tile_y = EDGE + (height - TILE) / 2.0;
    let (text_x, anchor) = if rtl {
        (EDGE + WIDTH - TEXT_FROM, "end")
    } else {
        (EDGE + TEXT_FROM, "start")
    };
    // In Arabic a line reads from the right whatever it starts with: said
    // with the marks that open and close a right-to-left run.
    let line_of = |text: &str| {
        if rtl {
            format!("\u{202B}{}\u{202C}", escape(text))
        } else {
            escape(text)
        }
    };
    // Title and message as one block, centred in the card.
    let block = 18.0 + 18.0 * body.len() as f32;
    let first = EDGE + (height - block) / 2.0 + 14.0;
    let mut words = format!(
        "<text x=\"{text_x}\" y=\"{first}\" font-family=\"{FAMILIES}\" font-size=\"{}\" font-weight=\"{}\" fill=\"{ink}\" text-anchor=\"{anchor}\">{}</text>",
        TITLE.size,
        TITLE.weight,
        line_of(&title)
    );
    for (i, text) in body.iter().enumerate() {
        words += &format!(
            "<text x=\"{text_x}\" y=\"{}\" font-family=\"{FAMILIES}\" font-size=\"{}\" font-weight=\"{}\" fill=\"{soft}\" text-anchor=\"{anchor}\">{}</text>",
            first + 19.0 + 18.0 * i as f32,
            BODY.size,
            BODY.weight,
            line_of(text)
        );
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\">\
<defs><filter id=\"s\" x=\"-20%\" y=\"-50%\" width=\"140%\" height=\"200%\"><feGaussianBlur stdDeviation=\"9\"/></filter></defs>\
<rect x=\"{EDGE}\" y=\"{}\" width=\"{WIDTH}\" height=\"{height}\" rx=\"18\" fill=\"#000\" fill-opacity=\"0.34\" filter=\"url(#s)\"/>\
<rect x=\"{EDGE}\" y=\"{EDGE}\" width=\"{WIDTH}\" height=\"{height}\" rx=\"18\" fill=\"{back}\" fill-opacity=\"0.98\"/>\
<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"17.5\" fill=\"none\" stroke=\"{line}\" stroke-opacity=\"0.10\"/>\
<rect x=\"{tile_x}\" y=\"{tile_y}\" width=\"{TILE}\" height=\"{TILE}\" rx=\"11\" fill=\"{colour}\"/>\
<g transform=\"translate({} {})\">{glyph}</g>\
{words}</svg>",
        EDGE + 7.0,
        EDGE + 0.5,
        EDGE + 0.5,
        WIDTH - 1.0,
        height - 1.0,
        tile_x + 8.0,
        tile_y + 8.0,
    );
    (svg, w, h)
}

static QUEUE: OnceLock<Sender<Card>> = OnceLock::new();

/// Whether Windows shows notifications now: not during a game filling the
/// screen or a presentation.
pub fn taking_notifications() -> bool {
    win::taking_notifications()
}

/// Shows a card with these words (already in the user's language). False
/// when Windows isn't taking notifications now, or the card can't be made:
/// nothing is shown then.
pub fn show(kind: Kind, title: &str, message: &str) -> bool {
    // A development build asked to show its cards shows them whatever is
    // in front (see `TZT_RIG_BANNER` in main.rs).
    let asked = cfg!(debug_assertions) && std::env::var_os("TZT_RIG_BANNER").is_some();
    if !asked && !win::taking_notifications() {
        return false;
    }
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let _ = std::thread::Builder::new()
            .name("banner".into())
            .spawn(move || run(&rx));
        tx
    });
    queue
        .send(Card {
            kind,
            title: title.to_owned(),
            message: message.to_owned(),
        })
        .is_ok()
}

fn run(rx: &Receiver<Card>) {
    let mut waiting: VecDeque<Card> = VecDeque::new();
    loop {
        let card = match waiting.pop_front() {
            Some(card) => card,
            None => match rx.recv() {
                Ok(card) => card,
                Err(_) => return,
            },
        };
        present(&card, rx, &mut waiting);
    }
}

/// One card from sliding in to gone. Cards that arrive meanwhile are put in
/// `waiting`.
fn present(card: &Card, rx: &Receiver<Card>, waiting: &mut VecDeque<Card>) {
    let Some(window) = win::Window::new() else {
        return;
    };
    let scale = window.scale();
    let (svg, w, h) = drawing(
        card,
        crate::i18n::is_arabic(),
        win::light_apps(),
        &|text, t| crate::clock_draw::measure(FAMILIES, text, t),
    );
    let Some((pw, ph, pixels)) = crate::clock_draw::svg_layer(&svg, w, h, scale) else {
        return;
    };
    let (right, top) = win::work_corner();
    let x = right - ((AWAY + WIDTH + EDGE) * scale).round() as i32;
    let y = top + ((AWAY - EDGE) * scale).round() as i32;
    window.set_edge((EDGE * scale) as i32);
    let ease = crate::windows::ui_kit::motion::ease;
    // `shown` runs 0 (away) to 1 (in place).
    let put = |shown: f32| {
        let slide = ((1.0 - shown) * SLIDE * scale).round() as i32;
        let alpha = (shown.clamp(0.0, 1.0) * 255.0).round() as u8;
        crate::layered::paint(window.handle(), x + slide, y, pw, ph, &pixels, alpha);
    };
    put(0.0);
    window.show();
    let began = Instant::now();
    while began.elapsed() < ENTER {
        put(ease(began.elapsed().as_secs_f32() / ENTER.as_secs_f32()));
        crate::layered::rest(Duration::from_millis(8));
    }
    put(1.0);
    let stay = if card.kind == Kind::Critical {
        STAY_CRITICAL
    } else {
        STAY
    };
    let mut since = Instant::now();
    loop {
        waiting.extend(rx.try_iter());
        if window.clicked() {
            break;
        }
        // The pointer on the card keeps it.
        if window.pointer_over() {
            since = Instant::now();
        }
        let limit = if waiting.is_empty() { stay } else { STAY_BUSY };
        if since.elapsed() >= limit {
            break;
        }
        crate::layered::rest(Duration::from_millis(80));
    }
    let began = Instant::now();
    while began.elapsed() < LEAVE {
        put(1.0 - ease(began.elapsed().as_secs_f32() / LEAVE.as_secs_f32()));
        crate::layered::rest(Duration::from_millis(8));
    }
}

mod win {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS};
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// Set when the card is clicked.
    static CLICKED: AtomicBool = AtomicBool::new(false);
    /// The shadow's room around the card, in pixels: clicks there go to
    /// what is underneath.
    static EDGE_PX: AtomicI32 = AtomicI32::new(0);

    /// Whether a point of the screen is on the card itself.
    fn on_card(h: HWND, x: i32, y: i32) -> bool {
        let mut r = RECT::default();
        // SAFETY: `r` is live for the call.
        if unsafe { GetWindowRect(h, &mut r) }.is_err() {
            return false;
        }
        let e = EDGE_PX.load(Ordering::Relaxed);
        x >= r.left + e && x < r.right - e && y >= r.top + e && y < r.bottom - e
    }

    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match m {
            // Never the active window.
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_NCHITTEST => {
                let (x, y) = (
                    i32::from(l.0 as u16 as i16),
                    i32::from((l.0 >> 16) as u16 as i16),
                );
                if on_card(h, x, y) {
                    LRESULT(HTCLIENT as isize)
                } else {
                    LRESULT(HTTRANSPARENT as isize)
                }
            }
            WM_LBUTTONUP => {
                CLICKED.store(true, Ordering::Relaxed);
                LRESULT(0)
            }
            // SAFETY: the default handling of a message for this window.
            _ => unsafe { DefWindowProcW(h, m, w, l) },
        }
    }

    const CLASS: PCWSTR = w!("VantaBanner");

    /// The card's window, gone when dropped.
    pub(super) struct Window(HWND);

    impl Window {
        pub(super) fn new() -> Option<Self> {
            CLICKED.store(false, Ordering::Relaxed);
            // SAFETY: plain window creation on this thread; the class is
            // registered once (a second registration fails harmlessly).
            unsafe {
                let module = GetModuleHandleW(None).ok()?;
                let class = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                };
                RegisterClassExW(&class);
                CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    CLASS,
                    w!("VANTA notification"),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .ok()
                .map(Self)
            }
        }

        pub(super) fn handle(&self) -> HWND {
            self.0
        }

        /// Pixels to the point on the screen the window is on.
        pub(super) fn scale(&self) -> f32 {
            // SAFETY: this thread's own window.
            let dpi = unsafe { GetDpiForWindow(self.0) };
            if dpi == 0 {
                1.0
            } else {
                dpi as f32 / 96.0
            }
        }

        #[allow(clippy::unused_self)] // One card at a time: the room is kept for its window.
        pub(super) fn set_edge(&self, pixels: i32) {
            EDGE_PX.store(pixels, Ordering::Relaxed);
        }

        pub(super) fn show(&self) {
            // SAFETY: shows this thread's own window without making it the
            // active one.
            unsafe {
                let _ = ShowWindow(self.0, SW_SHOWNOACTIVATE);
            }
        }

        #[allow(clippy::unused_self)]
        pub(super) fn clicked(&self) -> bool {
            CLICKED.load(Ordering::Relaxed)
        }

        pub(super) fn pointer_over(&self) -> bool {
            let mut p = POINT::default();
            // SAFETY: `p` is live for the call.
            unsafe { GetCursorPos(&mut p) }.is_ok() && on_card(self.0, p.x, p.y)
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: destroys the window this thread made.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    /// The right and top of the main screen's free area (the taskbar left
    /// out), in pixels.
    pub(super) fn work_corner() -> (i32, i32) {
        let mut r = RECT::default();
        // SAFETY: `r` is live for the call and is what this query fills.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(std::ptr::from_mut(&mut r).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok();
        if ok {
            (r.right, r.top)
        } else {
            // SAFETY: a plain query.
            (unsafe { GetSystemMetrics(SM_CXSCREEN) }, 0)
        }
    }

    /// Whether Windows shows notifications now: not during a game filling
    /// the screen or a presentation.
    pub(super) fn taking_notifications() -> bool {
        // SAFETY: a plain query.
        unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_ACCEPTS_NOTIFICATIONS)
    }

    /// Whether apps are set to the light look.
    pub(super) fn light_apps() -> bool {
        use winreg::enums::HKEY_CURRENT_USER;
        winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
            .is_ok_and(|v| v == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character as wide as the next: 10 points.
    fn tens(text: &str) -> f32 {
        text.chars().count() as f32 * 10.0
    }

    #[test]
    fn short_text_is_left_alone_and_long_text_ends_in_dots() {
        assert_eq!(fitted("CPU hot", 100.0, &tens), "CPU hot");
        let cut = fitted("A very long title indeed", 100.0, &tens);
        assert!(cut.ends_with('…'));
        assert!(tens(&cut) <= 100.0);
    }

    #[test]
    fn a_message_breaks_between_words_into_two_lines_at_most() {
        assert_eq!(wrapped("one two", 100.0, 2, &tens), ["one two"]);
        assert_eq!(
            wrapped("one two three four", 100.0, 2, &tens),
            ["one two", "three four"]
        );
        let lines = wrapped("one two three four five six seven", 100.0, 2, &tens);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with('…'));
        assert!(wrapped("", 100.0, 2, &tens).is_empty());
    }

    #[test]
    fn the_card_grows_for_a_second_line_and_turns_round_in_arabic() {
        let measure = |t: &str, _: Type| tens(t);
        let card = |message: &str| Card {
            kind: Kind::Warning,
            title: "Warning".into(),
            message: message.into(),
        };
        let (svg, w, h) = drawing(&card("CPU: 95"), false, false, &measure);
        assert_eq!((w, h), (WIDTH + EDGE * 2.0, 72.0 + EDGE * 2.0));
        assert!(svg.contains("text-anchor=\"start\""));
        let long = "word ".repeat(12);
        let (svg, _, h) = drawing(&card(&long), true, true, &measure);
        assert_eq!(h, 90.0 + EDGE * 2.0);
        assert!(svg.contains("text-anchor=\"end\""));
    }

    #[test]
    fn words_cannot_break_the_drawing() {
        let card = Card {
            kind: Kind::Note,
            title: "Fan & <safety>".into(),
            message: "\"hot\"".into(),
        };
        let (svg, ..) = drawing(&card, false, false, &|t, _| tens(t));
        assert!(svg.contains("Fan &amp; &lt;safety&gt;"));
        assert!(svg.contains("&quot;hot&quot;"));
    }

    #[test]
    fn every_kind_comes_out_as_a_picture() {
        for kind in [
            Kind::Note,
            Kind::Warning,
            Kind::Critical,
            Kind::Microphone,
            Kind::MicrophoneMuted,
        ] {
            let card = Card {
                kind,
                title: "Test notification".into(),
                message: "Notifications from VANTA show like this.".into(),
            };
            let (svg, w, h) = drawing(&card, false, false, &|t, ty| {
                crate::clock_draw::measure(FAMILIES, t, ty)
            });
            let (pw, ph, pixels) = crate::clock_draw::svg_layer(&svg, w, h, 1.5).unwrap();
            assert_eq!(pixels.len(), (pw * ph * 4) as usize);
            // The middle of the card is filled in.
            let mid = ((ph / 2) * pw + pw / 2) as usize * 4;
            assert!(pixels[mid + 3] > 200, "{kind:?}");
        }
    }
}
