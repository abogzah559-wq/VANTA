//! Looks at a video that was just saved ([`crate::proof`]): what its index
//! says, and what Windows shows of its first and last pictures, which takes
//! a moment.

use super::screens;
use super::trim::Decoded;
use crate::movie::Movie;
use crate::mp4::Colour;
use crate::proof::{Look, Proof};
use std::fs::File;
use std::path::Path;
use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::ID3D11Device;

/// What the video came to; `secs`: how long it was to be. The thread has
/// COM and Media Foundation ready.
pub fn prove(path: &Path, secs: Option<u32>) -> Proof {
    let card = screens::named("").and_then(|s| s.device()).ok();
    prove_on(path, secs, card.map(|(device, _)| device).as_ref())
}

fn prove_on(path: &Path, secs: Option<u32>, device: Option<&ID3D11Device>) -> Proof {
    let movie = match File::open(path).and_then(Movie::open) {
        Ok(movie) => movie,
        Err(e) => return Proof::shut(&e.to_string()),
    };
    let mut proof = Proof::of(&movie, secs);
    let last = movie.picture_at(i64::MAX);
    let look = |at: i64| {
        let at = movie.picture_at(at);
        let seen = seen(path, &movie, at, device);
        // By the processor, where the graphics card does not.
        let seen = seen.or_else(|_| self::seen(path, &movie, at, None));
        (at, seen.unwrap_or_else(|e| Look::Not(e.to_string())))
    };
    proof.looks = vec![look(0), look(last)];
    if proof.is_dark() {
        let between = [1, 2, 3].map(|n| look(last / 4 * n));
        proof.looks.splice(1..1, between);
    }
    proof
}

/// The picture at `at`, made of those since the key frame before it.
fn seen(path: &Path, movie: &Movie<File>, at: i64, on: Option<&ID3D11Device>) -> Result<Look> {
    let video = movie.video();
    let deep = matches!(video.colour, Colour::Hdr(_));
    let mut film = Decoded::open(path, on, movie.key_before(at), deep)?;
    // A file counts its times in its own way: nearer than the next one.
    let near = movie
        .pictures_in(at, i64::MAX)
        .get(1)
        .map_or(40_000, |n| (n - at) / 2);
    let picture = film.at(at, near.clamp(6_000, 40_000))?;
    film.look(&picture, (video.width, video.height))
}

#[cfg(test)]
mod tests {
    use super::super::encoder::tests::start;
    use super::super::trim::tests::film_of;
    use super::*;
    use crate::film::Form;
    use crate::proof::Fault;
    use std::io::{Seek, SeekFrom, Write};

    fn path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("vanta-prove-{name}-{}", std::process::id()))
    }

    /// Made and read by the processor: no graphics card is needed.
    #[test]
    fn a_video_that_plays_is_told_from_one_that_does_not() {
        start();
        for form in [Form::Mp4, Form::Mkv] {
            let path = path(form.word()).with_extension(form.word());
            film_of(&path, form, 75, true, |n| 100 + n as u8).unwrap();
            let p = prove_on(&path, Some(3), None);
            assert_eq!(p.faults(), [], "{:?}", p.lines());
            assert_eq!(p.looks.len(), 2);
            // Half of it was asked for.
            assert_eq!(prove_on(&path, Some(0), None).faults(), [Fault::Long]);
            // Nothing is left of its pictures but where they were.
            let mut movie = Movie::open(File::open(&path).unwrap()).unwrap();
            let pieces = movie.places();
            assert!(movie.read(&pieces[0]).is_ok());
            drop(movie);
            let mut file = File::options().write(true).open(&path).unwrap();
            for p in &pieces {
                file.seek(SeekFrom::Start(p.at)).unwrap();
                file.write_all(&vec![0xFF; p.size as usize]).unwrap();
            }
            drop(file);
            let p = prove_on(&path, Some(3), None);
            assert_eq!(p.faults(), [Fault::Shut], "{:?}", p.lines());
            let _ = std::fs::remove_file(&path);
        }
        assert_eq!(prove_on(&path("none"), None, None).faults(), [Fault::Shut]);
    }

    #[test]
    fn a_black_video_is_said_to_be_one() {
        start();
        let path = path("black").with_extension("mp4");
        // All of it, and its first second.
        for (black, faults) in [(75, vec![Fault::Black]), (30, vec![])] {
            let shade = |n| if n < black { 16 } else { 120 };
            film_of(&path, Form::Mp4, 75, true, shade).unwrap();
            let p = prove_on(&path, None, None);
            assert_eq!(p.faults(), faults, "{:?}", p.lines());
            assert_eq!(p.looks.len(), 5);
            let _ = std::fs::remove_file(&path);
        }
    }
}
