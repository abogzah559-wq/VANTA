//! Whether a game's pictures come from inside it (`05` C7), beside the
//! compositor's: only for the games the user chose, only in a build with the
//! feature `game-hook`, and only while everything is well. The compositor's
//! way begins first and is there whenever this one is not.

use crate::source::{Area, Source};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

use std::time::{Duration, Instant};
use windows::core::Result;

/// How often a game that was not entered is tried again: the library of
/// another recording may still be leaving it.
const TRIES: u8 = 3;
const BETWEEN: Duration = Duration::from_secs(1);

/// With no picture from inside for so long the compositor is asked again: it
/// knows better whether there is one. The next from inside opens the way
/// again.
const SILENT: Duration = Duration::from_secs(2);

/// What hands pictures over from inside a game.
pub trait Inner {
    /// Takes the newest picture, without waiting: when it was drawn. An
    /// error when there will be none any more.
    fn look(&mut self) -> Result<Option<i64>>;
    fn picture(&self) -> Option<(&ID3D11Texture2D, Area)>;
    fn start(&mut self);
    fn stop(&mut self);
}

/// The way in, for what a camera captures.
#[derive(Default)]
pub struct Door {
    game: Option<isize>,
    tries: u8,
    tried: Option<Instant>,
    inside: Option<Box<dyn Inner>>,
    /// When the last picture came.
    came: Option<Instant>,
    /// Its newest picture. It stays when the way is lost, until there is one
    /// of the compositor's.
    last: Option<(ID3D11Texture2D, Area)>,
    /// Pictures come this way now.
    open: bool,
    /// One came already.
    had: bool,
}

/// What entering a game takes.
#[cfg_attr(not(feature = "game-hook"), allow(dead_code))]
pub struct With<'a> {
    pub device: &'a windows::Win32::Graphics::Direct3D11::ID3D11Device,
    pub ctx: &'a windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    pub bell: &'a std::sync::Arc<super::Bell>,
    /// The least time between two pictures (100 ns).
    pub least: i64,
}

impl Door {
    /// For this source, when it is a window of one of `games` (their
    /// programs). A game in HDR is left to the compositor.
    pub fn to(games: &[String], source: &Source, hdr: bool) -> Self {
        let game = match *source {
            Source::Window {
                handle,
                inside: true,
            } if cfg!(feature = "game-hook") && !hdr => {
                let program = super::process_of(handle).and_then(super::image_path);
                let chosen = program.is_some_and(|p| crate::source::is_one_of(&p, games));
                chosen.then_some(handle)
            }
            _ => None,
        };
        Self {
            game,
            ..Self::default()
        }
    }

    /// Goes in, if there is a game to go in and it is time to try.
    pub fn try_it(&mut self, with: With) {
        self.try_with(|game| enter(game, with));
    }

    fn try_with(&mut self, enter: impl FnOnce(isize) -> Option<Box<dyn Inner>>) {
        let Some(game) = self.game else { return };
        let soon = self.tried.is_some_and(|t| t.elapsed() < BETWEEN);
        if self.inside.is_some() || self.tries >= TRIES || soon {
            return;
        }
        self.tries += 1;
        self.tried = Some(Instant::now());
        self.inside = enter(game);
    }

    /// Takes the newest picture from inside: when it was drawn. The way may
    /// open or close with it ([`Self::is_open`]).
    pub fn look(&mut self) -> Option<i64> {
        if let Some(inside) = &mut self.inside {
            match inside.look() {
                Ok(Some(at)) => {
                    self.last = inside.picture().map(|(t, a)| (t.clone(), a));
                    self.open = self.last.is_some();
                    self.had = true;
                    self.came = Some(Instant::now());
                    return Some(at);
                }
                Ok(None) => {
                    if self.came.is_some_and(|t| t.elapsed() >= SILENT) {
                        self.open = false;
                    }
                }
                Err(_) => {
                    // The compositor goes on. A game that was entered is
                    // let be; one that could not be yet is tried again.
                    self.inside = None;
                    self.open = false;
                    if self.had {
                        self.tries = TRIES;
                    }
                }
            }
        }
        None
    }

    /// Pictures come from inside now.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The last picture from inside.
    pub fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        self.last.as_ref().map(|(t, a)| (t, *a))
    }

    /// There is one of the compositor's again.
    pub fn forget(&mut self) {
        if !self.open {
            self.last = None;
        }
    }

    pub fn start(&mut self) {
        self.came = Some(Instant::now());
        if let Some(inside) = &mut self.inside {
            inside.start();
        }
    }

    pub fn stop(&mut self) {
        if let Some(inside) = &mut self.inside {
            inside.stop();
        }
        self.last = None;
    }
}

#[cfg(feature = "game-hook")]
fn enter(game: isize, w: With) -> Option<Box<dyn Inner>> {
    let inside = super::inside::Inside::open(w.device, w.ctx, game, w.least, w.bell);
    inside.ok().map(|i| Box::new(i) as Box<dyn Inner>)
}

/// This build has no way in.
#[cfg(not(feature = "game-hook"))]
fn enter(_: isize, _: With) -> Option<Box<dyn Inner>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// What a stand-in answers next, and what it was told.
    #[derive(Default)]
    struct Lab {
        next: Vec<Result<Option<i64>>>,
        told: Vec<&'static str>,
    }

    struct Stand(Rc<RefCell<Lab>>, ID3D11Texture2D);

    impl Inner for Stand {
        fn look(&mut self) -> Result<Option<i64>> {
            self.0.borrow_mut().next.pop().unwrap_or(Ok(None))
        }
        fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
            Some((&self.1, Area::whole(8, 8)))
        }
        fn start(&mut self) {
            self.0.borrow_mut().told.push("start");
        }
        fn stop(&mut self) {
            self.0.borrow_mut().told.push("stop");
        }
    }

    /// A door to a game, and what stands in for its inside.
    fn door() -> (Door, Rc<RefCell<Lab>>) {
        let (device, _) = super::super::on_the_processor();
        let bind = windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE.0 as u32;
        let bgra = windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        let texture = super::super::texture(&device, 8, 8, bgra, bind).unwrap();
        let lab = Rc::<RefCell<Lab>>::default();
        let mut door = Door {
            game: Some(1),
            ..Door::default()
        };
        let stand = Stand(Rc::clone(&lab), texture);
        door.try_with(|_| Some(Box::new(stand)));
        (door, lab)
    }

    #[test]
    fn it_opens_with_the_first_picture_and_closes_when_there_will_be_none() {
        let (mut door, lab) = door();
        assert_eq!(door.look(), None);
        assert!(!door.is_open(), "the compositor goes on until then");
        lab.borrow_mut().next.push(Ok(Some(5)));
        assert_eq!(door.look(), Some(5));
        assert!(door.is_open() && door.picture().is_some());
        assert_eq!(door.look(), None);
        assert!(door.is_open(), "the game draws nothing new");
        lab.borrow_mut().next.push(Err(super::super::fail("gone")));
        assert_eq!(door.look(), None);
        assert!(!door.is_open());
        // The last one is shown until the compositor has one.
        assert!(door.picture().is_some());
        door.forget();
        assert!(door.picture().is_none());
        // And nobody goes in again.
        door.tried = None;
        door.try_with(|_| panic!("again"));
    }

    #[test]
    fn a_silent_game_is_left_to_the_compositor_until_it_draws() {
        let (mut door, lab) = door();
        lab.borrow_mut().next.push(Ok(Some(5)));
        door.look();
        door.came = Instant::now().checked_sub(SILENT);
        assert_eq!(door.look(), None);
        assert!(!door.is_open());
        lab.borrow_mut().next.push(Ok(Some(9)));
        assert_eq!(door.look(), Some(9));
        assert!(door.is_open());
        // A pause is no silence of the game's.
        door.stop();
        assert!(door.picture().is_none());
        door.came = Instant::now().checked_sub(SILENT);
        door.start();
        door.look();
        assert!(door.is_open());
        assert_eq!(lab.borrow().told, ["stop", "start"]);
    }

    /// Another recording's library may still be on its way out.
    #[test]
    fn a_game_that_could_not_be_entered_yet_is_tried_again() {
        let (mut door, lab) = door();
        lab.borrow_mut()
            .next
            .push(Err(super::super::fail("not yet")));
        assert_eq!(door.look(), None);
        assert!(!door.is_open());
        door.tried = Instant::now().checked_sub(BETWEEN);
        let mut again = false;
        door.try_with(|_| {
            again = true;
            None
        });
        assert!(again);
    }

    #[test]
    fn it_tries_a_few_times_with_a_while_between() {
        let mut door = Door {
            game: Some(1),
            ..Door::default()
        };
        let mut tries = 0;
        for _ in 0..10 {
            door.try_with(|_| {
                tries += 1;
                None
            });
            door.try_with(|_| panic!("at once again"));
            door.tried = Instant::now().checked_sub(BETWEEN);
        }
        assert_eq!(tries, TRIES);
        // A game nobody chose is never entered.
        Door::default().try_with(|_| panic!("not chosen"));
        let screen = Source::default();
        assert_eq!(Door::to(&["a.exe".into()], &screen, false).game, None);
    }
}
