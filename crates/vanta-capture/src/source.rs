//! What is captured (`05` C1): a window, a screen, or a part of a screen;
//! which of them when nothing is chosen; and how a picture of one size sits
//! in a video of another.

/// A rectangle in pixels: left, top, width, height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// The least a part of a screen may measure in a video, a side: smaller
/// than this there is nothing to see, and encoders refuse it.
pub const MIN_SIDE: u32 = 128;

/// And in a screenshot.
pub const MIN_SHOT: u32 = 8;

impl Area {
    pub fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    /// The whole of a picture.
    pub fn whole(w: u32, h: u32) -> Self {
        Self { x: 0, y: 0, w, h }
    }

    /// As much of it as lies in a picture of `w` × `h`; the whole picture
    /// when nothing of it does.
    pub fn within(self, w: u32, h: u32) -> Self {
        let left = i64::from(self.x).clamp(0, i64::from(w));
        let top = i64::from(self.y).clamp(0, i64::from(h));
        let right = (i64::from(self.x) + i64::from(self.w)).clamp(0, i64::from(w));
        let bottom = (i64::from(self.y) + i64::from(self.h)).clamp(0, i64::from(h));
        if right <= left || bottom <= top {
            return Self::whole(w, h);
        }
        Self {
            x: left as i32,
            y: top as i32,
            w: (right - left) as u32,
            h: (bottom - top) as u32,
        }
    }
}

/// What is captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A window, by its handle: a game, or a window the user chose. With
    /// `inside`, only what the program draws, without the title bar and the
    /// edges Windows gives it (a game in a window).
    Window { handle: isize, inside: bool },
    /// A screen, by the name Windows gives it (`\\.\DISPLAY1`); empty is the
    /// main one.
    Screen(String),
    /// A part of a screen, in that screen's pixels.
    Part { screen: String, area: Area },
}

impl Default for Source {
    fn default() -> Self {
        Self::Screen(String::new())
    }
}

impl Source {
    /// As one word of a command. A screen's name has neither a colon nor a
    /// space.
    pub fn word(&self) -> String {
        match self {
            Self::Window { handle, inside } => {
                format!("window:{handle}:{}", u8::from(*inside))
            }
            Self::Screen(name) => format!("screen:{name}"),
            Self::Part { screen, area } => {
                format!("part:{screen}:{},{},{},{}", area.x, area.y, area.w, area.h)
            }
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        let (kind, rest) = word.split_once(':')?;
        match kind {
            "window" => {
                let (handle, inside) = rest.split_once(':')?;
                Some(Self::Window {
                    handle: handle.parse().ok().filter(|&h| h != 0)?,
                    inside: inside == "1",
                })
            }
            "screen" => Some(Self::Screen(rest.to_owned())),
            "part" => {
                let (screen, area) = rest.rsplit_once(':')?;
                let mut n = area.split(',');
                let area = Area {
                    x: n.next()?.parse().ok()?,
                    y: n.next()?.parse().ok()?,
                    w: n.next()?.parse().ok()?,
                    h: n.next()?.parse().ok()?,
                };
                (n.next().is_none() && area.w >= MIN_SHOT && area.h >= MIN_SHOT).then(|| {
                    Self::Part {
                        screen: screen.to_owned(),
                        area,
                    }
                })
            }
            _ => None,
        }
    }
}

/// What the user chose to capture.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pin {
    /// Nothing: the game in front, or else the screen under the pointer.
    #[default]
    Auto,
    /// Always this screen.
    Screen(String),
    /// Always this window, while it is there.
    Window(isize),
    /// Always this part of this screen.
    Part { screen: String, area: Area },
}

impl Pin {
    /// What was chosen, while it is there.
    pub fn there(
        &self,
        window_is_there: impl Fn(isize) -> bool,
        screen_is_there: impl Fn(&str) -> bool,
    ) -> Option<Source> {
        match self {
            Self::Screen(name) if screen_is_there(name) => Some(Source::Screen(name.clone())),
            Self::Window(handle) if window_is_there(*handle) => Some(Source::Window {
                handle: *handle,
                inside: false,
            }),
            Self::Part { screen, area } if screen_is_there(screen) => Some(Source::Part {
                screen: screen.clone(),
                area: *area,
            }),
            _ => None,
        }
    }

    /// As the settings keep it: a window is gone with the next start, so
    /// one is not kept.
    pub fn word(&self) -> String {
        match self {
            Self::Auto | Self::Window(_) => String::new(),
            Self::Screen(name) => Source::Screen(name.clone()).word(),
            Self::Part { screen, area } => {
                let screen = screen.clone();
                Source::Part {
                    screen,
                    area: *area,
                }
                .word()
            }
        }
    }

    pub fn parse(word: &str) -> Self {
        match Source::parse(word) {
            Some(Source::Screen(name)) => Self::Screen(name),
            Some(Source::Part { screen, area }) => Self::Part { screen, area },
            _ => Self::Auto,
        }
    }
}

/// What to capture now (`05` C1's automatic choice): what the user chose;
/// else the game in front; else the screen the pointer is on. A chosen
/// window that is gone, or a chosen screen that is not connected, is as if
/// nothing were chosen.
pub fn choose(
    pin: &Pin,
    game: Option<isize>,
    pointer_on: &str,
    window_is_there: impl Fn(isize) -> bool,
    screen_is_there: impl Fn(&str) -> bool,
) -> Source {
    if let Some(chosen) = pin.there(window_is_there, screen_is_there) {
        return chosen;
    }
    match game {
        Some(handle) => Source::Window {
            handle,
            inside: true,
        },
        None => Source::Screen(pointer_on.to_owned()),
    }
}

/// How the pictures of a source are obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// The compositor hands over the window's.
    Window,
    /// The compositor hands over the screen's.
    Screen,
    /// The screen's, by the way older than the compositor's.
    OldScreen,
}

/// The way for a source on this Windows. Before Windows 11 the compositor
/// puts a coloured border around what is captured, which cannot be left
/// out: a screen, and a window that `fills` its screen, are then had the
/// old way, which has none; any other window with its border. `works`:
/// Windows has the compositor's way at all.
pub fn way(source: &Source, works: bool, no_border: bool, fills: bool) -> Way {
    match source {
        Source::Window { .. } if works && (no_border || !fills) => Way::Window,
        Source::Screen(_) | Source::Part { .. } if works && no_border => Way::Screen,
        _ => Way::OldScreen,
    }
}

/// Whether this program is one of `programs`: told by the file's name, which
/// stays when a game is moved.
pub fn is_one_of(program: &str, programs: &[String]) -> bool {
    let file = |p: &str| {
        let name = p.rsplit(['\\', '/']).next();
        name.unwrap_or_default().to_lowercase()
    };
    let its = file(program);
    !its.is_empty() && programs.iter().any(|p| file(p) == its)
}

/// Where a picture of `w` × `h` sits in a video of `out_w` × `out_h`: as
/// large as fits with its own shape, in the middle, on even pixels (the
/// video keeps one colour for four of them).
pub fn fit(w: u32, h: u32, out_w: u32, out_h: u32) -> Area {
    if w == 0 || h == 0 {
        return Area::whole(out_w, out_h);
    }
    let (w, h) = (u64::from(w), u64::from(h));
    let (ow, oh) = (u64::from(out_w), u64::from(out_h));
    // As wide as the video, or as high.
    let (fw, fh) = if w * oh >= h * ow {
        (ow, (h * ow + w / 2) / w)
    } else {
        ((w * oh + h / 2) / h, oh)
    };
    // A pixel or two short of the whole width or height is the whole of it:
    // no thin black line for a picture a little off the video's shape.
    let near = |f: u64, o: u64| {
        if o - f.min(o) <= 2 {
            o
        } else {
            (f & !1).max(2)
        }
    };
    let (fw, fh) = (near(fw, ow), near(fh, oh));
    Area {
        x: (((ow - fw) / 2) & !1) as i32,
        y: (((oh - fh) / 2) & !1) as i32,
        w: fw as u32,
        h: fh as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const ONE: &str = r"\\.\DISPLAY1";
    const TWO: &str = r"\\.\DISPLAY2";

    #[test]
    fn a_source_is_one_word_and_comes_back_the_same() {
        for s in [
            Source::default(),
            Source::Screen(TWO.into()),
            Source::Window {
                handle: 0x1234,
                inside: true,
            },
            Source::Window {
                handle: -7,
                inside: false,
            },
            Source::Part {
                screen: ONE.into(),
                area: Area::new(100, 200, 640, 360),
            },
        ] {
            assert!(!s.word().contains(' '), "{s:?}");
            assert_eq!(Source::parse(&s.word()), Some(s));
        }
    }

    #[test]
    fn a_choice_is_kept_but_for_a_window() {
        let part = Pin::Part {
            screen: TWO.into(),
            area: Area::new(100, 200, 640, 360),
        };
        for pin in [Pin::Auto, Pin::Screen(ONE.into()), part] {
            assert_eq!(Pin::parse(&pin.word()), pin);
        }
        assert_eq!(Pin::parse(&Pin::Window(5).word()), Pin::Auto);
        assert_eq!(Pin::parse("window:5:1"), Pin::Auto);
        assert_eq!(Pin::parse("nonsense"), Pin::Auto);
    }

    #[test]
    fn a_word_that_is_no_source_is_refused() {
        for w in [
            "",
            "window",
            "window:0:1",
            "window:x:1",
            "part:x:1,2,3",
            "part:x:0,0,640,360,1",
            // Too small to be a video.
            "part:x:0,0,20,4",
            "desk:1",
        ] {
            assert_eq!(Source::parse(w), None, "{w}");
        }
    }

    #[test]
    fn with_nothing_chosen_the_game_in_front_and_else_the_pointer_s_screen() {
        let there = |_: isize| true;
        let screens = |s: &str| s == ONE || s == TWO;
        let auto = |game| choose(&Pin::Auto, game, TWO, there, screens);
        assert_eq!(
            auto(Some(9)),
            Source::Window {
                handle: 9,
                inside: true
            }
        );
        assert_eq!(auto(None), Source::Screen(TWO.into()));
    }

    #[test]
    fn what_was_chosen_comes_before_the_game() {
        let area = Area::new(0, 0, 640, 360);
        let pick = |pin: &Pin, window: bool, second: bool| {
            choose(
                pin,
                Some(9),
                ONE,
                |_| window,
                |s| s == ONE || (second && s == TWO),
            )
        };
        let game = Source::Window {
            handle: 9,
            inside: true,
        };
        let screen = Pin::Screen(TWO.into());
        assert_eq!(pick(&screen, true, true), Source::Screen(TWO.into()));
        // Not connected: as if nothing were chosen.
        assert_eq!(pick(&screen, true, false), game);
        let window = Pin::Window(5);
        assert_eq!(
            pick(&window, true, true),
            Source::Window {
                handle: 5,
                inside: false
            }
        );
        assert_eq!(pick(&window, false, true), game);
        let part = Pin::Part {
            screen: TWO.into(),
            area,
        };
        assert_eq!(
            pick(&part, true, true),
            Source::Part {
                screen: TWO.into(),
                area
            }
        );
        assert_eq!(pick(&part, true, false), game);
    }

    #[test]
    fn a_game_is_known_by_its_file_wherever_it_lies() {
        let games = [r"D:\Games\Ride\RIDE.exe".to_owned(), String::new()];
        assert!(is_one_of(r"E:\Other\ride.exe", &games));
        assert!(!is_one_of(r"D:\Games\Ride\other.exe", &games));
        assert!(!is_one_of(r"D:\Games\Ride\", &games));
        assert!(!is_one_of("", &games));
    }

    #[test]
    fn the_old_way_is_only_for_a_border_that_cannot_be_left_out() {
        let window = Source::Window {
            handle: 9,
            inside: true,
        };
        let screen = Source::default();
        let part = Source::Part {
            screen: String::new(),
            area: Area::new(0, 0, 640, 360),
        };
        // Windows 11: never.
        assert_eq!(way(&window, true, true, true), Way::Window);
        assert_eq!(way(&window, true, true, false), Way::Window);
        assert_eq!(way(&screen, true, true, true), Way::Screen);
        assert_eq!(way(&part, true, true, true), Way::Screen);
        // Windows 10: for whatever fills the screen.
        assert_eq!(way(&window, true, false, true), Way::OldScreen);
        assert_eq!(way(&window, true, false, false), Way::Window);
        assert_eq!(way(&screen, true, false, true), Way::OldScreen);
        assert_eq!(way(&part, true, false, true), Way::OldScreen);
        // No other way there.
        assert_eq!(way(&window, false, false, false), Way::OldScreen);
    }

    #[test]
    fn a_picture_keeps_its_shape_in_the_middle_of_the_video() {
        // The same size, and the same shape: all of it.
        assert_eq!(fit(1920, 1080, 1920, 1080), Area::whole(1920, 1080));
        assert_eq!(fit(2560, 1440, 1920, 1080), Area::whole(1920, 1080));
        // A 4:3 game on a 16:9 screen: bands at the sides.
        assert_eq!(fit(1440, 1080, 1920, 1080), Area::new(240, 0, 1440, 1080));
        // A wide one: bands above and below.
        assert_eq!(fit(3440, 1440, 1920, 1080), Area::new(0, 138, 1920, 804));
        // A hair off the shape: no thin line at the edge.
        assert_eq!(fit(1366, 768, 1920, 1080), Area::whole(1920, 1080));
    }

    #[test]
    fn a_part_that_reaches_past_its_screen_is_cut_to_it() {
        assert_eq!(
            Area::new(1800, 1000, 400, 300).within(1920, 1080),
            Area::new(1800, 1000, 120, 80)
        );
        assert_eq!(
            Area::new(-50, -20, 200, 200).within(1920, 1080),
            Area::new(0, 0, 150, 180)
        );
        // The screen is smaller now and the part is off it.
        assert_eq!(
            Area::new(3000, 100, 400, 300).within(1920, 1080),
            Area::whole(1920, 1080)
        );
    }

    proptest! {
        #[test]
        fn a_fit_never_leaves_the_video(
            w in 1u32..8000, h in 1u32..8000,
            ow in 64u32..4096, oh in 64u32..4096,
        ) {
            let (ow, oh) = (ow & !1, oh & !1);
            let a = fit(w, h, ow, oh);
            prop_assert!(a.x >= 0 && a.y >= 0);
            prop_assert!(a.x as u32 + a.w <= ow && a.y as u32 + a.h <= oh);
            prop_assert!(a.w > 0 && a.h > 0);
            prop_assert!(a.x % 2 == 0 && a.y % 2 == 0 && a.w.is_multiple_of(2) && a.h.is_multiple_of(2));
            // One side is the video's.
            prop_assert!(a.w == ow || a.h == oh);
        }

        #[test]
        fn a_cut_part_is_inside_its_screen(
            x in -9000i32..9000, y in -9000i32..9000,
            w in 1u32..9000, h in 1u32..9000,
            sw in 1u32..8000, sh in 1u32..8000,
        ) {
            let a = Area::new(x, y, w, h).within(sw, sh);
            prop_assert!(a.x >= 0 && a.y >= 0 && a.w > 0 && a.h > 0);
            prop_assert!(a.x as u32 + a.w <= sw && a.y as u32 + a.h <= sh);
        }
    }
}
