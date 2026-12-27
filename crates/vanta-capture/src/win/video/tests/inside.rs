//! The whole way into a game and out again (`05` C7), with the small game of
//! `apps/vanta-hook/tests`. Everything is drawn by the processor, never by
//! the graphics card: see there.

use super::*;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};

#[path = "../../../../../../apps/vanta-hook/tests/game/mod.rs"]
mod game;

/// Not a test: the small game, when this program is started as one.
#[test]
#[ignore = "a game of the other tests, started by them"]
fn the_game() {
    if let Ok(kind) = std::env::var(game::KIND) {
        game::play(&kind);
    }
}

/// The small game, ended in the end.
struct Game {
    process: Child,
    _hears: ChildStdin,
    window: isize,
}

impl Game {
    fn new(kind: &str) -> Self {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["win::video::tests::inside::the_game", "--exact"])
            .args(["--ignored", "--nocapture"])
            .env(game::KIND, kind)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let hears = process.stdin.take().unwrap();
        let mut out = BufReader::new(process.stdout.take().unwrap()).lines();
        let window = out
            .find_map(|line| Some(line.ok()?.split_once("game: window ")?.1.trim().parse()))
            .expect("the game says its window")
            .unwrap();
        // What it says later is of no use, but must have somewhere to go.
        std::thread::spawn(move || out.for_each(drop));
        Self {
            process,
            _hears: hears,
            window,
        }
    }

    /// How large it is on the screen: Windows makes an old program's window
    /// larger, its own pictures stay as they are.
    fn shown(&self) -> (u32, u32) {
        let mut r = RECT::default();
        // SAFETY: the test's own window, a valid out pointer.
        unsafe { GetClientRect(HWND(self.window as *mut _), &mut r).unwrap() };
        (r.right as u32, r.bottom as u32)
    }

    fn end(&mut self) {
        // One that ended is not there any more.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        self.end();
    }
}

/// A camera on the game, drawing with the processor. `None` where the
/// library is not built (tests of this crate alone).
fn camera(game: &Game, chosen: bool) -> Option<Camera> {
    let here = std::env::current_exe().unwrap();
    if !here.with_file_name(crate::win::inside::LIBRARY).is_file() {
        eprintln!("vanta_hook.dll is not built: nothing to test");
        return None;
    }
    let source = Source::Window {
        handle: game.window,
        inside: true,
    };
    let bell = Arc::new(Bell::new().unwrap());
    let (device, ctx) = crate::win::on_the_processor();
    let screen = screens::of_window(game.window).unwrap();
    let camera = Camera::on(device, ctx, screen, &source, false, 60, &bell).unwrap();
    let other = r"C:\Games\another.exe".to_owned();
    let program = here.display().to_string();
    let games = if chosen {
        vec![other, program]
    } else {
        vec![other]
    };
    Some(camera.entering(&games))
}

/// The number of the picture the camera has.
fn number(c: &Camera) -> u64 {
    let (texture, area) = c.picture().unwrap();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a live texture, a valid out pointer.
    unsafe { texture.GetDesc(&mut desc) };
    let kind = (desc.Format, 4);
    let rows = crate::win::rows_of(&c.device, &c.ctx, texture, area, kind).unwrap();
    let px = rows.as_chunks::<4>().0;
    assert!(px.iter().all(|p| *p == px[0]), "one picture, one colour");
    game::number(px[0], desc.Format)
}

#[test]
fn a_chosen_games_pictures_come_from_inside_it() {
    let Some(_one) = ready() else { return };
    for kind in ["11", "12"] {
        let mut game = Game::new(kind);
        let Some(mut c) = camera(&game, true) else {
            return;
        };
        assert!(until(&mut c, Camera::is_inside), "{kind}");
        assert_eq!(size(&c), (640, 360));
        let mut last = 0;
        for _ in 0..30 {
            let before = last;
            assert!(until(&mut c, |c| {
                last = number(c);
                last > before
            }));
        }
        // Through a pause.
        c.stop();
        assert!(c.picture().is_none());
        c.start().unwrap();
        assert!(until(&mut c, |c| c.picture().is_some()));
        assert!(number(&c) > last && c.is_inside());
        // The same game asked for anew: out, and in again.
        let source = c.source.clone();
        c.turn_to(&source).unwrap();
        assert!(!c.is_inside());
        assert!(until_followed(&mut c));
        // It ends: no picture more, and that is said.
        game.end();
        let end = Instant::now() + Duration::from_secs(5);
        while !c.gone() {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Follows as the recorder does until the way in is open again.
fn until_followed(c: &mut Camera) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !c.is_inside() {
        c.follow().unwrap();
        c.look().unwrap();
        c.wait(100_000).unwrap();
    }
    c.is_inside()
}

#[test]
fn a_game_that_cannot_be_entered_is_captured_as_any_other() {
    let Some(_one) = ready() else { return };
    // One nobody chose, and one another program is in already.
    for (kind, chosen) in [("11", false), ("foreign", true)] {
        let game = Game::new(kind);
        let Some(mut c) = camera(&game, chosen) else {
            return;
        };
        let begun = Instant::now();
        let mut had = 0;
        while begun.elapsed() < Duration::from_secs(2) {
            c.follow().unwrap();
            had += usize::from(c.look().unwrap().is_some());
            assert!(!c.is_inside(), "{kind}");
            c.wait(100_000).unwrap();
        }
        assert!(had > 20, "{kind}: {had}");
        assert_eq!(size(&c), game.shown());
    }
}
