//! What is drawn over a video while it is recorded (`05` C6): the webcam in
//! a corner, a ring where the mouse is pressed, the keys that are pressed.
//! Here is what is where and when; `win::over` draws it on the graphics
//! card.
//!
//! The webcam is on only while a recording runs, and the mouse and the keys
//! are followed only while one of a screen does: never in a game, and never
//! for a replay.

use crate::source::Area;

/// The corner the webcam is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl Corner {
    pub const ALL: [Self; 4] = [
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopRight => "tr",
            Self::BottomLeft => "bl",
            Self::BottomRight => "br",
        }
    }

    pub fn parse(word: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|c| c.word() == word).unwrap_or_default()
    }
}

/// How large the webcam is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Large {
    Small,
    #[default]
    Medium,
    Large,
}

impl Large {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    pub fn word(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
        }
    }

    pub fn parse(word: &str) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|c| c.word() == word).unwrap_or_default()
    }

    /// Its height, of the video's.
    fn share(self) -> f64 {
        match self {
            Self::Small => 0.18,
            Self::Medium => 0.25,
            Self::Large => 0.34,
        }
    }
}

/// The webcam in the picture.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Webcam {
    /// Windows' name for it; empty: the first there is.
    pub link: String,
    pub corner: Corner,
    pub large: Large,
    /// A circle, not the whole picture with round corners.
    pub circle: bool,
    /// As in a mirror.
    pub mirror: bool,
}

/// What is drawn over a recording.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Over {
    pub webcam: Option<Webcam>,
    pub clicks: bool,
    pub keys: bool,
}

impl Over {
    /// As the recorder's command line has it: the webcam's own name last, as
    /// it may have anything in it.
    pub fn word(&self) -> String {
        let flag = |on: bool, word: &str| if on { word.to_owned() } else { String::new() };
        let webcam = self.webcam.as_ref().map(|w| {
            let shape = if w.circle { "circle" } else { "round" };
            let mirror = u8::from(w.mirror);
            let (corner, large) = (w.corner.word(), w.large.word());
            format!("webcam {corner} {large} {shape} {mirror} {}", w.link)
        });
        [
            flag(self.clicks, "clicks "),
            flag(self.keys, "keys "),
            webcam.unwrap_or_default(),
        ]
        .concat()
    }

    pub fn parse(word: &str) -> Self {
        let mut over = Self::default();
        let mut rest = word;
        while let Some((what, after)) = rest.split_once(' ') {
            rest = after;
            match what {
                "clicks" => over.clicks = true,
                "keys" => over.keys = true,
                "webcam" => {
                    let mut own = after.splitn(5, ' ');
                    let mut next = || own.next().unwrap_or_default();
                    over.webcam = Some(Webcam {
                        corner: Corner::parse(next()),
                        large: Large::parse(next()),
                        circle: next() == "circle",
                        mirror: next() == "1",
                        link: next().to_owned(),
                    });
                    break;
                }
                _ => {}
            }
        }
        over
    }

    /// What of it is in a recording of a screen, or of a window.
    pub fn of(&self, screen: bool) -> Self {
        Self {
            webcam: self.webcam.clone(),
            clicks: self.clicks && screen,
            keys: self.keys && screen,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A second in the capture's time.
const SECOND: i64 = 10_000_000;

/// What is as large in every video, against one 1080 lines high.
pub fn scale(shown: Area) -> f64 {
    f64::from(shown.h.min(shown.w * 9 / 16)) / 1080.0
}

/// Where the webcam's picture goes in the part of a video that is `shown`,
/// which part of it that is, and how round its corners are, pixels.
pub fn webcam(cam: &Webcam, size: (u32, u32), shown: Area) -> (Area, Area, f64) {
    let whole = Area::whole(size.0.max(1), size.1.max(1));
    // A circle has the middle of it.
    let side = whole.w.min(whole.h);
    let part = if cam.circle {
        let middle = |long: u32| ((long - side) / 2) as i32;
        Area::new(middle(whole.w), middle(whole.h), side, side)
    } else {
        whole
    };
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    let h = even(f64::from(shown.h.min(shown.w * 9 / 16)) * cam.large.share());
    let w = even(f64::from(h) * f64::from(part.w) / f64::from(part.h));
    let gap = even(24.0 * scale(shown)) as i32;
    let (right, bottom) = (
        shown.x + shown.w as i32 - gap - w as i32,
        shown.y + shown.h as i32 - gap - h as i32,
    );
    let (left, top) = (shown.x + gap, shown.y + gap);
    let (x, y) = match cam.corner {
        Corner::TopLeft => (left, top),
        Corner::TopRight => (right, top),
        Corner::BottomLeft => (left, bottom),
        Corner::BottomRight => (right, bottom),
    };
    let round = if cam.circle {
        f64::from(h) / 2.0
    } else {
        16.0 * scale(shown)
    };
    (Area::new(x, y, w, h), part, round)
}

/// How long a ring grows and fades.
const RING: i64 = SECOND * 45 / 100;

/// A ring `age` after the button went down: its radius against a video 1080
/// lines high, and how much of it is seen. `None`: it is gone.
pub fn ring(age: i64) -> Option<(f64, f64)> {
    let t = age as f64 / RING as f64;
    // Fast, then slower.
    let grown = 1.0 - (1.0 - t).powi(3);
    (0.0..1.0)
        .contains(&t)
        .then_some((14.0 + 26.0 * grown, 1.0 - t * t))
}

/// How long the keys stay after the last one, and fade then.
const STAY: i64 = SECOND * 15 / 10;
const FADE: i64 = SECOND * 25 / 100;

/// The most that is shown at once: what was pressed before goes.
const MOST: usize = 6;

/// The keys that are held while another is pressed, in the order they are
/// written.
const HELD: [&str; 4] = ["Win", "Ctrl", "Alt", "Shift"];

/// The keys pressed lately.
#[derive(Debug, Default)]
pub struct Keys {
    /// Each is one key, or some held together.
    shown: Vec<Vec<String>>,
    /// The keys down now, and when each was last told of.
    down: Vec<(u16, i64)>,
    /// A key was pressed while these were held.
    used: bool,
    last: i64,
}

impl Keys {
    /// A key went down, or up. What is held on is told again and again, and
    /// counts once.
    pub fn press(&mut self, key: u16, down: bool, now: i64) {
        let mut same = self.down.iter_mut().filter(|(k, _)| *k == key);
        let was = same.next().map(|(_, told)| *told = now).is_some();
        if down == was {
            return;
        }
        let Some(name) = name(key) else {
            return;
        };
        let holds = HELD.contains(&name.as_str());
        if down {
            self.down.push((key, now));
            if holds {
                self.used = false;
            } else {
                self.used = true;
                self.show(Some(name), now);
            }
            return;
        }
        if holds && !std::mem::replace(&mut self.used, true) {
            // Pressed by itself.
            self.show(None, now);
        }
        self.down.retain(|(k, _)| *k != key);
    }

    /// Lets go of what is not `held` any more: on the lock screen a key goes
    /// up and nobody is told. One pressed a moment ago is not asked for: it
    /// may be up again by the time it is looked at.
    pub fn let_go(&mut self, held: impl Fn(u16) -> bool, now: i64) {
        self.down
            .retain(|(key, told)| now - told < SECOND || held(*key));
    }

    fn show(&mut self, key: Option<String>, now: i64) {
        if now - self.last >= STAY {
            self.shown.clear();
        }
        let names: Vec<String> = self.down.iter().filter_map(|(k, _)| name(*k)).collect();
        let held = HELD.iter().filter(|h| names.iter().any(|n| n == *h));
        let mut all: Vec<String> = held.map(|h| (*h).to_owned()).collect();
        all.extend(key);
        self.shown.push(all);
        if self.shown.len() > MOST {
            self.shown.remove(0);
        }
        self.last = now;
    }

    /// What is to be seen now and how much of it.
    pub fn seen(&self, now: i64) -> Option<(&[Vec<String>], f64)> {
        let past = now - self.last - STAY;
        let left = 1.0 - past.max(0) as f64 / FADE as f64;
        (!self.shown.is_empty() && left > 0.0).then_some((&self.shown[..], left))
    }

    /// When they next look otherwise, if nothing is pressed.
    pub fn turns(&self, now: i64) -> Option<i64> {
        self.seen(now)?;
        Some((self.last + STAY).max(now))
    }
}

/// What a key is called on its cap; `None` for one that is no key of a
/// keyboard. Letters are those of the keyboard's Latin caps, whatever
/// language is typed.
pub fn name(key: u16) -> Option<String> {
    let word = match key {
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x10 | 0xA0 | 0xA1 => "Shift",
        0x11 | 0xA2 | 0xA3 => "Ctrl",
        0x12 | 0xA4 | 0xA5 => "Alt",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "←",
        0x26 => "↑",
        0x27 => "→",
        0x28 => "↓",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B | 0x5C => "Win",
        0x5D => "Menu",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xBA => ";",
        0xBB => "=",
        0xBC => ",",
        0xBD => "-",
        0xBE => ".",
        0xBF => "/",
        0xC0 => "`",
        0xDB => "[",
        0xDC => "\\",
        0xDD => "]",
        0xDE => "'",
        // The digits' and the letters' own codes.
        0x30..=0x39 | 0x41..=0x5A => return char::from_u32(key.into()).map(String::from),
        0x60..=0x69 => return Some(format!("Num {}", key - 0x60)),
        0x70..=0x87 => return Some(format!("F{}", key - 0x6F)),
        _ => return None,
    };
    Some(word.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u16 = 0xA2;
    const SHIFT: u16 = 0xA0;
    const WIN: u16 = 0x5B;

    #[test]
    fn what_is_drawn_round_trips() {
        let webcam = |link: &str, corner, large, circle, mirror| Webcam {
            link: link.into(),
            corner,
            large,
            circle,
            mirror,
        };
        for over in [
            Over::default(),
            Over {
                clicks: true,
                ..Over::default()
            },
            Over {
                webcam: Some(webcam("", Corner::TopLeft, Large::Large, true, false)),
                clicks: false,
                keys: true,
            },
            Over {
                webcam: Some(webcam(
                    r"\\?\usb#made up, one two{0}\keys clicks",
                    Corner::BottomLeft,
                    Large::Small,
                    false,
                    true,
                )),
                clicks: true,
                keys: true,
            },
        ] {
            assert_eq!(Over::parse(&over.word()), over, "{}", over.word());
        }
        assert!(Over::parse("nonsense").is_empty());
    }

    #[test]
    fn the_mouse_and_the_keys_are_of_a_screen_only() {
        let all = Over {
            webcam: Some(Webcam::default()),
            clicks: true,
            keys: true,
        };
        assert_eq!(all.of(true), all);
        let game = all.of(false);
        assert!(game.webcam.is_some() && !game.clicks && !game.keys);
    }

    #[test]
    fn the_webcam_is_in_its_corner_in_its_shape() {
        let shown = Area::whole(1920, 1080);
        let mut cam = Webcam::default();
        let (to, part, round) = webcam(&cam, (1280, 720), shown);
        assert_eq!(part, Area::whole(1280, 720));
        assert_eq!((to.w, to.h), (480, 270));
        assert_eq!((to.x, to.y), (1920 - 24 - 480, 1080 - 24 - 270));
        assert!((round - 16.0).abs() < 0.01);
        cam.circle = true;
        cam.corner = Corner::TopLeft;
        let (to, part, round) = webcam(&cam, (1280, 720), shown);
        assert_eq!(part, Area::new(280, 0, 720, 720));
        assert_eq!(to, Area::new(24, 24, 270, 270));
        assert!((round - 135.0).abs() < 0.01);
        // A video that is higher than wide, and one with black beside it.
        for shown in [Area::whole(1080, 1920), Area::new(240, 0, 1440, 1080)] {
            for corner in Corner::ALL {
                for large in Large::ALL {
                    let cam = Webcam {
                        corner,
                        large,
                        ..Webcam::default()
                    };
                    let (to, ..) = webcam(&cam, (1280, 720), shown);
                    assert!(to.x >= shown.x && to.y >= shown.y);
                    assert!(to.x + to.w as i32 <= shown.x + shown.w as i32);
                    assert!(to.y + to.h as i32 <= shown.y + shown.h as i32);
                    assert!(to.w < shown.w / 2 + shown.w / 8, "{to:?} in {shown:?}");
                }
            }
        }
    }

    #[test]
    fn a_ring_grows_and_fades() {
        assert_eq!(ring(-1), None);
        let (small, all) = ring(0).unwrap();
        let (larger, less) = ring(RING / 2).unwrap();
        assert!(larger > small && less < all && (all - 1.0).abs() < 1e-9);
        assert_eq!(ring(RING), None);
    }

    fn shown(k: &Keys, now: i64) -> Vec<String> {
        let seen = k.seen(now).map(|s| s.0).unwrap_or_default();
        seen.iter().map(|one| one.join("+")).collect()
    }

    #[test]
    fn keys_held_together_are_one() {
        let mut k = Keys::default();
        let at = 100 * SECOND;
        k.press(SHIFT, true, at);
        k.press(CTRL, true, at);
        // Not before another is pressed: it may be the start of more.
        assert!(k.seen(at).is_none());
        for _ in 0..5 {
            k.press(0x53, true, at);
        }
        assert_eq!(shown(&k, at), ["Ctrl+Shift+S"]);
        k.press(0x53, false, at);
        k.press(0x53, true, at);
        k.press(0x53, false, at);
        k.press(CTRL, false, at);
        k.press(SHIFT, false, at);
        assert_eq!(shown(&k, at), ["Ctrl+Shift+S", "Ctrl+Shift+S"]);
        k.press(0x41, true, at + SECOND);
        assert_eq!(shown(&k, at + SECOND)[2], "A");
        // By itself it is one too, once it is let go.
        k.press(WIN, true, at + SECOND);
        assert_eq!(shown(&k, at + SECOND).len(), 3);
        k.press(WIN, false, at + SECOND);
        assert_eq!(shown(&k, at + SECOND)[3], "Win");
    }

    /// Win+L: that Win went up is told to the lock screen, not to us.
    #[test]
    fn a_key_that_went_up_elsewhere_is_not_held_for_ever() {
        let mut k = Keys::default();
        k.press(0x5B, true, 0);
        k.press(0x4C, true, 1);
        // Asked at once, nothing is let go of: it may have been quick.
        k.let_go(|_| false, 2);
        k.press(0x4C, false, 3);
        k.press(0x4C, true, 4);
        assert_eq!(k.seen(5).unwrap().0.last().unwrap(), &["Win", "L"]);
        let later = 60 * SECOND;
        // The one that is held stays.
        k.press(0x11, true, later - 2 * SECOND);
        k.let_go(|key| key == 0x11, later);
        k.press(0x41, true, later);
        assert_eq!(k.seen(later).unwrap().0, [["Ctrl", "A"]]);
        k.press(0x4C, true, later + 1);
        assert_eq!(k.seen(later + 1).unwrap().0.last().unwrap(), &["Ctrl", "L"]);
    }

    #[test]
    fn the_keys_go_after_a_moment_and_then_begin_anew() {
        let mut k = Keys::default();
        let at = 100 * SECOND;
        for key in 0x41..0x4B {
            k.press(key, true, at);
            k.press(key, false, at);
        }
        assert_eq!(shown(&k, at), ["E", "F", "G", "H", "I", "J"]);
        assert_eq!(k.turns(at), Some(at + STAY));
        let (_, whole) = k.seen(at + STAY).unwrap();
        let (_, half) = k.seen(at + STAY + FADE / 2).unwrap();
        assert!((whole - 1.0).abs() < 1e-9 && (half - 0.5).abs() < 1e-9);
        assert!(k.seen(at + STAY + FADE).is_none());
        assert_eq!(k.turns(at + STAY + FADE), None);
        k.press(0x70, true, at + STAY + SECOND);
        assert_eq!(shown(&k, at + STAY + SECOND), ["F1"]);
    }

    #[test]
    fn every_key_has_its_cap() {
        for (key, cap) in [
            (0x41, "A"),
            (0x39, "9"),
            (0x65, "Num 5"),
            (0x7B, "F12"),
            (0x0D, "Enter"),
            (0xA5, "Alt"),
            (0xDC, "\\"),
        ] {
            assert_eq!(name(key).as_deref(), Some(cap));
        }
        // The mouse's buttons and what is no key.
        assert!([0x01, 0x07, 0xFF].iter().all(|k| name(*k).is_none()));
    }
}
