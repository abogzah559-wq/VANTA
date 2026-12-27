//! What VANTA saved: clips, recordings and screenshots, in a list of its
//! own (`05` C4). Tidying up goes by this list and nothing else, so a file
//! that VANTA did not make is never touched; nor is a favourite, nor one
//! that was changed since.

use crate::names::What;
use std::io::Write;
use std::path::{Path, PathBuf};

/// One file VANTA saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub path: PathBuf,
    pub what: What,
    /// When it was saved, seconds since 1970, and how large it was then.
    pub made: u64,
    pub size: u64,
    pub favourite: bool,
}

/// How much is kept. Favourites always are, and count for nothing here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rules {
    /// The newest so many GB.
    pub gb: Option<u32>,
    /// The last so many days.
    pub days: Option<u32>,
}

/// The list, and the file it is in.
#[derive(Debug, Default)]
pub struct Shelf {
    file: PathBuf,
    shots: Vec<Shot>,
    /// It is there and could not be read: what is on it is not known, and it
    /// is not written over.
    unread: bool,
}

const DAY: u64 = 24 * 60 * 60;
const GB: u64 = 1 << 30;

impl Shelf {
    pub fn open(file: &Path) -> Self {
        let text = read(file);
        let lines = text.as_deref().unwrap_or_default().lines();
        Self {
            file: file.to_path_buf(),
            shots: lines.filter_map(parse).collect(),
            unread: text.is_err(),
        }
    }

    /// Every file, the oldest first.
    pub fn shots(&self) -> &[Shot] {
        &self.shots
    }

    /// A file that was just saved, at `now`.
    pub fn add(&mut self, path: &Path, what: What, now: u64) -> std::io::Result<()> {
        let size = std::fs::metadata(path)?.len();
        self.shots.retain(|s| s.path != path);
        self.shots.push(Shot {
            path: path.to_path_buf(),
            what,
            made: now,
            size,
            favourite: false,
        });
        self.keep()
    }

    /// Puts a file back on it as it was there: it came out of the Recycle
    /// Bin.
    pub fn put_back(&mut self, shot: Shot) -> std::io::Result<()> {
        self.shots.retain(|s| s.path != shot.path);
        let at = self.shots.partition_point(|s| s.made <= shot.made);
        self.shots.insert(at, shot);
        self.keep()
    }

    pub fn set_favourite(&mut self, path: &Path, favourite: bool) -> std::io::Result<()> {
        for s in self.shots.iter_mut().filter(|s| s.path == path) {
            s.favourite = favourite;
        }
        self.keep()
    }

    /// What the rules do not keep once the next file is saved, the newest
    /// first.
    pub fn over(&self, rules: Rules, now: u64) -> Vec<&Shot> {
        let mut shots: Vec<&Shot> = self.shots.iter().filter(|s| !s.favourite).collect();
        shots.sort_by_key(|s| std::cmp::Reverse(s.made));
        let mut sum = 0u64;
        shots.retain(|s| {
            sum += s.size;
            let large = rules.gb.is_some_and(|gb| sum > u64::from(gb) * GB);
            let old = rules
                .days
                .is_some_and(|days| now.saturating_sub(s.made) > u64::from(days) * DAY);
            large || old
        });
        shots
    }

    /// Deletes what the rules do not keep, and says what that was. The one
    /// saved last always stays: alone larger than all that may be kept, it
    /// would be gone as soon as it is there.
    pub fn tidy(&mut self, rules: Rules, now: u64) -> std::io::Result<Vec<PathBuf>> {
        // What was moved, deleted or changed is no longer VANTA's to delete.
        // A drive that is not there now may come back.
        self.shots.retain(|s| match std::fs::metadata(&s.path) {
            Ok(m) => m.len() == s.size,
            Err(_) => !s.path.parent().is_some_and(Path::exists),
        });
        let newest = self.shots.iter().max_by_key(|s| s.made);
        let newest = newest.map(|s| s.path.clone());
        let over = self.over(rules, now).into_iter().map(|s| s.path.clone());
        let over = over.filter(|path| newest.as_ref() != Some(path));
        // One that something has open stays until the next time.
        let gone: Vec<PathBuf> = over
            .filter(|path| std::fs::remove_file(path).is_ok())
            .collect();
        self.shots.retain(|s| !gone.contains(&s.path));
        self.keep()?;
        Ok(gone)
    }

    fn keep(&self) -> std::io::Result<()> {
        if self.unread {
            return Err(std::io::Error::other("the list could not be read"));
        }
        let lines: Vec<String> = self.shots.iter().map(line).collect();
        put(&self.file, &lines.join("\n"))
    }
}

/// The text of a list; none yet is an empty one. Another program (a backup,
/// a virus scanner) may hold it for a moment. A letter that is no letter
/// costs its line, not the list.
pub(crate) fn read(file: &Path) -> std::io::Result<String> {
    let mut tries = 0;
    loop {
        match std::fs::read(file) {
            Ok(text) => return Ok(String::from_utf8_lossy(&text).into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
            Err(e) if tries == 20 => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
        tries += 1;
    }
}

/// Writes `text` beside the old file and puts it in its place: after a
/// power cut there is the one or the other.
pub(crate) fn put(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = file.with_extension("new");
    let mut f = std::fs::File::create(&new)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&new, file)
}

/// What it is, when, how large, a favourite or not, where. A path has no
/// tab and no line break in it.
fn line(s: &Shot) -> String {
    let (what, favourite) = (s.what.word(), u8::from(s.favourite));
    let path = s.path.to_string_lossy();
    format!("{what}\t{}\t{}\t{favourite}\t{path}", s.made, s.size)
}

fn parse(line: &str) -> Option<Shot> {
    let mut parts = line.splitn(5, '\t');
    Some(Shot {
        what: What::parse(parts.next()?)?,
        made: parts.next()?.parse().ok()?,
        size: parts.next()?.parse().ok()?,
        favourite: parts.next()? == "1",
        path: PathBuf::from(parts.next()?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("shelf-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A file of so many MB that takes no room, saved so many days ago.
        fn save(&self, shelf: &mut Shelf, name: &str, mb: u64, days: u64) -> PathBuf {
            let path = self.0.join(name);
            let file = std::fs::File::create(&path).unwrap();
            sparse(&file);
            file.set_len(mb << 20).unwrap();
            shelf.add(&path, What::Clip, NOW - days * DAY).unwrap();
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(windows)]
    #[allow(unsafe_code)]
    fn sparse(file: &std::fs::File) {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;
        use windows::Win32::System::IO::DeviceIoControl;
        let h = HANDLE(file.as_raw_handle());
        // SAFETY: an open file; nothing goes in or comes out.
        unsafe { DeviceIoControl(h, FSCTL_SET_SPARSE, None, 0, None, 0, None, None) }.unwrap();
    }

    #[cfg(not(windows))]
    fn sparse(_: &std::fs::File) {}

    #[test]
    fn the_list_is_there_again_after_a_restart() {
        let dir = Dir::new("list");
        let list = dir.0.join("data").join("saved.txt");
        let mut shelf = Shelf::open(&list);
        let a = dir.save(&mut shelf, "a b.mp4", 1, 3);
        dir.save(&mut shelf, "c.mp4", 2, 2);
        shelf.set_favourite(&a, true).unwrap();
        let again = Shelf::open(&list);
        assert_eq!(again.shots(), shelf.shots());
        assert!(again.shots()[0].favourite && !again.shots()[1].favourite);
    }

    /// A list that could not be read was an empty one, and the next clip was
    /// written over it: every other was gone from the gallery.
    #[cfg(windows)]
    #[test]
    fn a_list_that_cannot_be_read_is_not_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = Dir::new("held");
        let list = dir.0.join("saved.txt");
        let mut shelf = Shelf::open(&list);
        dir.save(&mut shelf, "a.mp4", 1, 3);
        let was = std::fs::read(&list).unwrap();
        // Another program has it, and lets nobody read; what replaces it is
        // not held up.
        let mut how = std::fs::OpenOptions::new();
        let held = how.read(true).share_mode(4).open(&list).unwrap();
        let mut other = Shelf::open(&list);
        assert!(other.shots().is_empty());
        let b = dir.0.join("b.mp4");
        std::fs::write(&b, b"x").unwrap();
        assert!(other.add(&b, What::Clip, NOW).is_err());
        drop(held);
        assert_eq!(std::fs::read(&list).unwrap(), was);
        // Held for a moment only, it is waited for.
        let held = how.open(&list).unwrap();
        let go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(held);
        });
        assert_eq!(Shelf::open(&list).shots(), shelf.shots());
        go.join().unwrap();
    }

    #[test]
    fn one_bad_letter_costs_its_line_only() {
        let dir = Dir::new("letter");
        let list = dir.0.join("saved.txt");
        let mut shelf = Shelf::open(&list);
        dir.save(&mut shelf, "a.mp4", 1, 3);
        dir.save(&mut shelf, "b.mp4", 1, 2);
        let mut text = std::fs::read(&list).unwrap();
        text[0] = 0xFF;
        std::fs::write(&list, text).unwrap();
        let again = Shelf::open(&list);
        assert_eq!(again.shots(), &shelf.shots()[1..]);
    }

    #[test]
    fn a_file_put_back_is_what_it_was() {
        let dir = Dir::new("back");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let a = dir.save(&mut shelf, "a.mp4", 1, 5);
        dir.save(&mut shelf, "b.mp4", 1, 3);
        shelf.set_favourite(&a, true).unwrap();
        let was = shelf.shots().to_vec();
        // Deleted, and the next one saved meanwhile.
        std::fs::remove_file(&a).unwrap();
        shelf.tidy(Rules::default(), NOW).unwrap();
        assert_eq!(shelf.shots().len(), 1);
        shelf.put_back(was[0].clone()).unwrap();
        assert_eq!(shelf.shots(), was);
        shelf.put_back(was[0].clone()).unwrap();
        assert_eq!(Shelf::open(&dir.0.join("saved.txt")).shots(), was);
    }

    #[test]
    fn without_rules_nothing_goes() {
        let dir = Dir::new("none");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let old = dir.save(&mut shelf, "old.mp4", 5000, 900);
        assert!(shelf.tidy(Rules::default(), NOW).unwrap().is_empty());
        assert!(old.exists());
    }

    #[test]
    fn what_is_older_than_the_days_kept_goes() {
        let dir = Dir::new("days");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let old = dir.save(&mut shelf, "old.mp4", 1, 31);
        let loved = dir.save(&mut shelf, "loved.mp4", 1, 400);
        let new = dir.save(&mut shelf, "new.mp4", 1, 30);
        // Beside them, one that is not VANTA's.
        let theirs = dir.0.join("theirs.mp4");
        std::fs::write(&theirs, b"x").unwrap();
        shelf.set_favourite(&loved, true).unwrap();
        let rules = Rules {
            gb: None,
            days: Some(30),
        };
        assert_eq!(shelf.tidy(rules, NOW).unwrap(), [old.as_path()]);
        assert!(!old.exists() && loved.exists() && new.exists() && theirs.exists());
        assert_eq!(shelf.shots().len(), 2);
    }

    #[test]
    fn the_newest_gigabytes_stay() {
        let dir = Dir::new("size");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let a = dir.save(&mut shelf, "a.mp4", 700, 4);
        let loved = dir.save(&mut shelf, "loved.mp4", 3000, 3);
        let b = dir.save(&mut shelf, "b.mp4", 600, 2);
        let c = dir.save(&mut shelf, "c.mp4", 400, 1);
        shelf.set_favourite(&loved, true).unwrap();
        let rules = Rules {
            gb: Some(1),
            days: None,
        };
        // 400 and 600 MB are kept; the favourite does not count.
        assert_eq!(shelf.tidy(rules, NOW).unwrap(), [a.as_path()]);
        assert!(loved.exists() && b.exists() && c.exists());
    }

    /// A recording larger than all that may be kept was deleted for good as
    /// soon as it was saved.
    #[test]
    fn the_one_saved_last_stays_however_large() {
        let dir = Dir::new("large");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let small = dir.save(&mut shelf, "small.mp4", 100, 2);
        let large = dir.save(&mut shelf, "large.mp4", 3000, 0);
        let rules = Rules {
            gb: Some(1),
            days: None,
        };
        // Those before it make room for it.
        assert_eq!(shelf.tidy(rules, NOW).unwrap(), [small.as_path()]);
        assert!(large.exists());
        // With the next one saved, in the same second even, it goes.
        assert_eq!(shelf.over(rules, NOW).len(), 1);
        let next = dir.save(&mut shelf, "next.mp4", 1, 0);
        assert_eq!(shelf.tidy(rules, NOW).unwrap(), [large.as_path()]);
        assert!(next.exists());
    }

    #[test]
    fn a_file_that_was_changed_since_is_left_alone() {
        let dir = Dir::new("changed");
        let mut shelf = Shelf::open(&dir.0.join("saved.txt"));
        let cut = dir.save(&mut shelf, "cut.mp4", 3, 90);
        std::fs::write(&cut, b"cut shorter by its owner").unwrap();
        let rules = Rules {
            gb: Some(1),
            days: Some(7),
        };
        assert!(shelf.tidy(rules, NOW).unwrap().is_empty());
        assert!(cut.exists() && shelf.shots().is_empty());
    }
}
