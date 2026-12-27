//! The library in small games of the tests' own: this program again, as a
//! process that draws with Direct3D 11 or 12. No other program is entered,
//! and no picture is written to a file.
//!
//! Both sides draw with the processor (WARP), never with the graphics card:
//! on a laptop with Intel's driver of 2020 the Direct3D 12 game made the
//! driver hang, and Windows' compositor with it. `VANTA_HOOK_ON_CARD=1`
//! has them on the card, before any real game is tried there; never with
//! Intel's.
#![cfg(windows)]
#![allow(unsafe_code)]

mod game;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta_capture::win::inside::{Inside, LIBRARY};
use vanta_capture::win::Bell;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// Ends the tests when the desktop hangs.
#[macro_use]
#[path = "../../../crates/vanta-ui/tests/common/desktop_guard.rs"]
mod desktop_guard;
guard_from_the_start!(desktop_guard::start);

/// One game at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

const LONG: Duration = Duration::from_secs(15);

/// The library as it was built with this program.
fn library() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    let up = here.ancestors().skip(1).take(2);
    let mut all = up.map(|dir| dir.join(LIBRARY));
    all.find(|p| p.is_file()).expect("the library is built")
}

/// A small game, ended in the end.
struct Game {
    process: Child,
    says: Receiver<String>,
    hears: ChildStdin,
    window: isize,
}

impl Game {
    fn new(kind: &str) -> Self {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args(["the_game", "--exact", "--ignored", "--nocapture"])
            .env(game::KIND, kind)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(process.stdout.take().unwrap());
        let hears = process.stdin.take().unwrap();
        let (tx, says) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
        let mut game = Self {
            process,
            says,
            hears,
            window: 0,
        };
        game.window = game.word("window").parse().unwrap();
        game
    }

    /// What it says after this word.
    fn word(&self, word: &str) -> String {
        let end = Instant::now() + LONG;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let line = self.says.recv_timeout(left);
            let line = line.unwrap_or_else(|e| panic!("no word of {word}: {e}"));
            // The test harness writes on the same line.
            if let Some((_, rest)) = line.split_once(&format!("game: {word} ")) {
                return rest.trim().to_owned();
            }
        }
    }

    fn tell(&mut self, what: &str) {
        writeln!(self.hears, "{what}").unwrap();
    }

    /// The pictures it has drawn so far.
    fn drawn(&mut self) -> u64 {
        self.tell("drawn");
        self.word("drawn").parse().unwrap()
    }

    /// It ends as it should: everything of Windows' as it was.
    fn end(mut self) {
        self.tell("table");
        assert_eq!(self.word("table"), "same");
        self.tell("end");
        let end = Instant::now() + LONG;
        while Instant::now() < end {
            if let Some(code) = self.process.try_wait().unwrap() {
                assert!(code.success(), "the game ended with {code}");
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the game does not end");
    }

    /// Whether the library is in it.
    fn is_entered(&mut self) -> bool {
        self.tell("library");
        self.word("library") == "there"
    }

    fn until_left(&mut self) {
        let end = Instant::now() + LONG;
        while self.is_entered() {
            assert!(Instant::now() < end, "the library stays");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Game {
    fn drop(&mut self) {
        // One that ended is not there any more.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The recorder's side.
struct Eye {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    bell: Arc<Bell>,
    inside: Inside,
}

fn enter(game: &Game, least: i64) -> windows::core::Result<Eye> {
    let (device, ctx) = game::eleven();
    let bell = Arc::new(Bell::new()?);
    let inside = Inside::with(&device, &ctx, game.window, least, &bell, library())?;
    Ok(Eye {
        device,
        ctx,
        bell,
        inside,
    })
}

impl Eye {
    /// The next picture within a few seconds, or what went wrong.
    fn next(&mut self) -> Result<i64, String> {
        let end = Instant::now() + LONG;
        while Instant::now() < end {
            match self.inside.look() {
                Ok(Some(at)) => return Ok(at),
                Ok(None) => {}
                Err(e) => return Err(e.message()),
            }
            self.bell.wait(Duration::from_millis(100));
        }
        Err("no picture".into())
    }

    /// The number the game drew all over the picture it holds, and its size.
    fn number(&self) -> (u64, (u32, u32)) {
        let (texture, area) = self.inside.picture().expect("a picture");
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture; a copy of it for reading, unmapped.
        let bytes = unsafe {
            texture.GetDesc(&raw mut desc);
            let desc = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                ..desc
            };
            let mut copy = None;
            let to = Some(&raw mut copy);
            self.device
                .CreateTexture2D(&raw const desc, None, to)
                .unwrap();
            let copy: ID3D11Resource = copy.unwrap().cast().unwrap();
            self.ctx.CopyResource(&copy, texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            let to = Some(&raw mut map);
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, to).unwrap();
            let mut out = Vec::new();
            for y in 0..desc.Height as usize {
                let row = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                out.extend_from_slice(std::slice::from_raw_parts(row, desc.Width as usize * 4));
            }
            self.ctx.Unmap(&copy, 0);
            out
        };
        let pixels = bytes.as_chunks::<4>().0;
        let first = pixels[0];
        assert!(
            pixels.iter().all(|p| *p == first),
            "one picture, one colour"
        );
        ((game::number(first, desc.Format)), (area.w, area.h))
    }
}

/// Pictures come one after another, each whole.
fn pictures_come(eye: &mut Eye, how_many: usize) -> ((u32, u32), u64) {
    let (mut last, mut size, mut before) = (0, (0, 0), 0);
    for _ in 0..how_many {
        let at = eye.next().unwrap();
        let (n, s) = eye.number();
        assert!(n > last, "{n} after {last}");
        assert!(at > before);
        (last, size, before) = (n, s, at);
    }
    (size, last)
}

fn a_game_is_entered_and_left(kind: &str) {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut game = Game::new(kind);
    let mut eye = enter(&game, 0).unwrap();
    let (size, _) = pictures_come(&mut eye, 60);
    assert_eq!(size, (640, 360));

    // Another size, twice, as a player does in the game's settings.
    for (w, h) in [(720, 405), (512, 288)] {
        game.tell(&format!("size {w} {h}"));
        let end = Instant::now() + LONG;
        while pictures_come(&mut eye, 1).0 != (w, h) {
            assert!(Instant::now() < end);
        }
        assert_eq!(pictures_come(&mut eye, 20).0, (w, h));
    }

    // Nothing is taken while nothing is wanted.
    eye.inside.stop();
    std::thread::sleep(Duration::from_millis(200));
    let _ = eye.inside.look().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(eye.inside.look().unwrap(), None);
    eye.inside.start();
    let (_, last) = pictures_come(&mut eye, 5);
    assert!(last <= game.drawn());

    // It goes at once, and the game goes on.
    assert!(game.is_entered());
    drop(eye);
    let asked = Instant::now();
    game.until_left();
    assert!(asked.elapsed() < Duration::from_secs(1));
    let before = game.drawn();
    std::thread::sleep(Duration::from_millis(200));
    assert!(game.drawn() > before);

    // And comes again.
    let mut eye = enter(&game, 0).unwrap();
    pictures_come(&mut eye, 10);
    drop(eye);
    game.until_left();
    game.end();
}

#[test]
fn a_game_of_direct3d_11_is_entered_and_left() {
    a_game_is_entered_and_left("11");
}

#[test]
fn a_game_of_direct3d_12_is_entered_and_left() {
    a_game_is_entered_and_left("12");
}

#[test]
fn pictures_come_no_more_often_than_wanted() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let game = Game::new("11");
    let mut eye = enter(&game, 1_000_000).unwrap();
    let first = eye.next().unwrap();
    let mut last = first;
    for _ in 0..5 {
        let at = eye.next().unwrap();
        assert!(at - last >= 1_000_000, "{}", at - last);
        last = at;
    }
}

#[test]
fn a_game_another_program_is_in_already_is_left_alone() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut game = Game::new("foreign");
    let mut eye = enter(&game, 0).unwrap();
    let why = eye.next().unwrap_err();
    assert!(why.contains("Foreign"), "{why}");
    game.until_left();
    let before = game.drawn();
    std::thread::sleep(Duration::from_millis(200));
    assert!(game.drawn() > before);
    game.end();
}

#[test]
fn a_game_in_hdr_is_left_to_the_screens_picture() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let game = Game::new("light");
    let mut eye = enter(&game, 0).unwrap();
    let why = eye.next().unwrap_err();
    assert!(why.contains("Kind"), "{why}");
    drop(eye);
    let mut game = game;
    game.until_left();
    game.end();
}

#[test]
fn nobody_enters_twice() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let game = Game::new("11");
    let mut eye = enter(&game, 0).unwrap();
    pictures_come(&mut eye, 3);
    assert!(enter(&game, 0).is_err());
    pictures_come(&mut eye, 3);
}

/// Not a test: the small game, when this program is started as one.
#[test]
#[ignore = "a game of the other tests, started by them"]
fn the_game() {
    if let Ok(kind) = std::env::var(game::KIND) {
        game::play(&kind);
    }
}
