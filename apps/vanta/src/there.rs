//! Whether files are there, asked without the window waiting for another
//! computer: a drive on the network that does not answer keeps the one who
//! asks for many seconds. What is on this PC is simply looked at. What is on
//! another is asked on a thread; until it answers, what was known last
//! stands (nothing known: it is there), and whoever asked is told when the
//! answer is another.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long an answer stands.
const FRESH: Duration = Duration::from_secs(5);

/// The pictures an album is made of.
pub const PICTURES: [&str; 4] = ["jpg", "jpeg", "png", "bmp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Ask {
    /// A file is there.
    File,
    /// A file or a folder is.
    Any,
    /// The folder's first picture, by name.
    FirstPicture,
}

struct Known {
    found: Option<String>,
    at: Instant,
    asking: bool,
}

thread_local! {
    static KNOWN: RefCell<HashMap<(Ask, String), Known>> = RefCell::default();
}

/// Whether `path` is on another computer.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn is_far(path: &str) -> bool {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    /// `DRIVE_REMOTE`.
    const REMOTE: u32 = 4;
    if path.starts_with(r"\\") {
        return true;
    }
    match path.as_bytes() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => {
            let root = windows::core::HSTRING::from(format!("{}:/", char::from(*letter)));
            // SAFETY: a drive's root; asks nothing of the drive.
            unsafe { GetDriveTypeW(&root) == REMOTE }
        }
        _ => false,
    }
}

#[cfg(not(windows))]
pub fn is_far(_path: &str) -> bool {
    false
}

/// Whether the file `path` is there; `then` runs when that turns out
/// otherwise.
pub fn file(path: &str, then: fn()) -> bool {
    ask(Ask::File, path, then).is_some()
}

/// Whether anything is at `path` (see [`file`]).
pub fn any(path: &str, then: fn()) -> bool {
    ask(Ask::Any, path, then).is_some()
}

/// An album's first picture, by name (see [`file`]; none until it is
/// known).
pub fn first_picture(album: &str, then: fn()) -> Option<String> {
    ask(Ask::FirstPicture, album, then)
}

fn find(ask: Ask, path: &str) -> Option<String> {
    let there = || Some(path.to_owned());
    match ask {
        Ask::File => Path::new(path).is_file().then(there).flatten(),
        Ask::Any => Path::new(path).exists().then(there).flatten(),
        Ask::FirstPicture => first_in(path),
    }
}

fn first_in(album: &str) -> Option<String> {
    let first: Option<PathBuf> = std::fs::read_dir(album)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| PICTURES.iter().any(|k| x.eq_ignore_ascii_case(k)))
        })
        .min();
    first.map(|p| p.display().to_string())
}

/// What stands while a far place is asked.
fn meanwhile(ask: Ask, path: &str, before: Option<&Known>) -> Option<String> {
    match before {
        Some(k) => k.found.clone(),
        None if ask == Ask::FirstPicture => None,
        None => Some(path.to_owned()),
    }
}

fn ask(ask: Ask, path: &str, then: fn()) -> Option<String> {
    let far = is_far(path);
    if !far && ask != Ask::FirstPicture {
        return find(ask, path);
    }
    let key = (ask, path.to_owned());
    let fresh = KNOWN.with(|k| {
        let known = k.borrow();
        let known = known.get(&key).filter(|k| k.at.elapsed() < FRESH)?;
        Some(known.found.clone())
    });
    if let Some(found) = fresh {
        return found;
    }
    if !far {
        // An album is listed and sorted: not again for each drawing.
        let found = find(ask, path);
        keep(key, found.clone());
        return found;
    }
    let (now, asking) = KNOWN.with(|k| {
        let mut known = k.borrow_mut();
        let now = meanwhile(ask, path, known.get(&key));
        let entry = known.entry(key.clone()).or_insert_with(|| Known {
            found: now.clone(),
            at: Instant::now(),
            asking: false,
        });
        (now, std::mem::replace(&mut entry.asking, true))
    });
    if !asking {
        asked_on_a_thread(key, now.clone(), then);
    }
    now
}

fn keep(key: (Ask, String), found: Option<String>) {
    KNOWN.with(|k| {
        k.borrow_mut().insert(
            key,
            Known {
                found,
                at: Instant::now(),
                asking: false,
            },
        );
    });
}

#[cfg(windows)]
fn asked_on_a_thread(key: (Ask, String), stood: Option<String>, then: fn()) {
    let poster = vanta_ui::Ui::current().and_then(|ui| ui.poster().ok());
    let Some(poster) = poster else {
        keep(key, stood);
        return;
    };
    let of = key.clone();
    let before = stood.clone();
    let started = std::thread::Builder::new()
        .name("vanta-far-file".into())
        .spawn(move || {
            let found = find(key.0, &key.1);
            poster.post(move || {
                let news = found != before;
                keep(key, found);
                if news {
                    then();
                }
            });
        });
    if started.is_err() {
        keep(of, stood);
    }
}

#[cfg(not(windows))]
fn asked_on_a_thread(key: (Ask, String), stood: Option<String>, _then: fn()) {
    keep(key, stood);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_on_this_pc_are_looked_at() {
        let dir = std::env::temp_dir().join(format!("vanta-there-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = |f: &str| dir.join(f).display().to_string();
        assert!(!file(&name("b.png"), || {}));
        for f in ["b.png", "a.JPG", "0.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        // Another answer at once: nothing is kept of a file here.
        assert!(file(&name("b.png"), || {}));
        let folder = dir.display().to_string();
        assert!(any(&folder, || {}) && !file(&folder, || {}));
        assert_eq!(first_picture(&folder, || {}), Some(name("a.JPG")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_share_is_far_and_the_windows_drive_is_not() {
        assert!(is_far(r"\\nas\films\a.mp4"));
        let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        assert!(!is_far(&windows));
        assert!(!is_far("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
    }

    /// What is on another computer never keeps the one who asks.
    #[test]
    fn a_far_place_is_there_until_it_is_known() {
        assert_eq!(meanwhile(Ask::File, "x", None), Some("x".into()));
        assert_eq!(meanwhile(Ask::FirstPicture, "x", None), None);
        let gone = Known {
            found: None,
            at: Instant::now(),
            asking: false,
        };
        assert_eq!(meanwhile(Ask::File, "x", Some(&gone)), None);
    }
}
