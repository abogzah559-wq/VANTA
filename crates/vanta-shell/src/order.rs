//! The apps on the VANTA bar and their order, as Windows 11's taskbar keeps
//! them (`04` S1.3):
//!
//! - pinned apps first, in the order the user gave them; Windows' own pins
//!   are read once ([`crate::pins::taskbar_pins_if_readable`]), and from
//!   then on VANTA keeps the list ([`load`], [`save`]);
//! - an app that is not pinned comes after the others when its first
//!   window opens, and goes when its last one closes; a pinned app stays;
//! - pinning keeps an app where it is; unpinning keeps it while it runs;
//! - any app can be dragged anywhere, and stays pinned or not.
//!
//! VANTA's own: Muelle's roster orders a dock as macOS does (pinned apps,
//! then running ones, then recently closed), which is not Windows' order.
//!
//! Also what a click, a Ctrl+click and the wheel do to an app's windows.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// An app on the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The app's id (`tracker::normalize_id`'s).
    pub id: String,
    pub pinned: bool,
}

/// The apps on the bar, in order (see the module).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order {
    entries: Vec<Entry>,
}

impl Order {
    /// The pinned apps `pins`, in their order (an app listed twice once).
    #[must_use]
    pub fn new(pins: impl IntoIterator<Item = String>) -> Self {
        let mut order = Self::default();
        for id in pins {
            if order.find(&id).is_none() {
                order.entries.push(Entry { id, pinned: true });
            }
        }
        order
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The pinned apps, in their order on the bar: what is saved.
    #[must_use]
    pub fn pins(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.pinned)
            .map(|e| e.id.clone())
            .collect()
    }

    /// Where `id` is among the apps.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// Takes the running apps, in the order they first appeared: one not on
    /// the bar comes after the last; one not pinned and no longer running
    /// goes. Whether anything changed.
    pub fn sync<'a>(&mut self, running: impl IntoIterator<Item = &'a str>) -> bool {
        let running: Vec<&str> = running.into_iter().collect();
        let before = self.entries.len();
        let mut changed = false;
        self.entries
            .retain(|e| e.pinned || running.contains(&e.id.as_str()));
        changed |= self.entries.len() != before;
        for id in running {
            if self.find(id).is_none() {
                self.entries.push(Entry {
                    id: id.to_owned(),
                    pinned: false,
                });
                changed = true;
            }
        }
        changed
    }

    /// Pins `id`. An app on the bar stays where it is; another goes at
    /// `at` (an index among the apps; none: after the last). Whether
    /// anything changed.
    pub fn pin(&mut self, id: &str, at: Option<usize>) -> bool {
        if let Some(i) = self.find(id) {
            let e = &mut self.entries[i];
            return !std::mem::replace(&mut e.pinned, true);
        }
        let at = at.unwrap_or(self.entries.len()).min(self.entries.len());
        self.entries.insert(
            at,
            Entry {
                id: id.to_owned(),
                pinned: true,
            },
        );
        true
    }

    /// Unpins `id`: it stays where it is while it is `running`, and goes
    /// at once if it is not. Whether anything changed.
    pub fn unpin(&mut self, id: &str, running: bool) -> bool {
        let Some(i) = self.find(id) else {
            return false;
        };
        if !self.entries[i].pinned {
            return false;
        }
        if running {
            self.entries[i].pinned = false;
        } else {
            self.entries.remove(i);
        }
        true
    }

    /// Moves `id` to `index` (its place once it has left its own). Whether
    /// it moved.
    pub fn move_to(&mut self, id: &str, index: usize) -> bool {
        let Some(i) = self.find(id) else {
            return false;
        };
        let e = self.entries.remove(i);
        let index = index.min(self.entries.len());
        self.entries.insert(index, e);
        i != index
    }

    /// Moves `id` just before `before` (none: after the last): where it was
    /// let go among the apps the bar shows, which may leave some out.
    /// Whether it moved.
    pub fn move_before(&mut self, id: &str, before: Option<&str>) -> bool {
        let Some(i) = self.find(id) else {
            return false;
        };
        let e = self.entries.remove(i);
        let at = before
            .and_then(|b| self.find(b))
            .unwrap_or(self.entries.len());
        self.entries.insert(at, e);
        i != at
    }
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    pins: Vec<String>,
}

/// The pins saved in `path`; none when it is missing or unreadable (then
/// Windows' own pins are read, once).
#[must_use]
pub fn load(path: &Path) -> Option<Vec<String>> {
    let text = fs::read_to_string(path).ok()?;
    let saved: Saved = serde_json::from_str(&text).ok()?;
    (saved.version == 1).then_some(saved.pins)
}

/// Saves `pins` in `path`, whole or not at all (a file beside it, then
/// renamed over it).
///
/// # Errors
/// When the folder or the file cannot be written.
pub fn save(path: &Path, pins: &[String]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(&Saved {
        version: 1,
        pins: pins.to_vec(),
    })
    .map_err(io::Error::other)?;
    let next = path.with_extension("json.new");
    fs::write(&next, text)?;
    fs::rename(&next, path)
}

/// What a click on an app's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// It has no window here: open it.
    Open,
    /// Bring this window to the front (restored if minimised).
    Front(isize),
    /// Minimise this window.
    Minimize(isize),
}

/// What a click does, as on Windows 11's taskbar: an app with no window
/// opens; its front window (`front_to_back`'s first that is not
/// minimised, else its first) comes to the front, or is minimised when it
/// is the foreground window already and shows. A minimised window is
/// restored even while it is the foreground window (one minimised without
/// being deactivated stays it).
#[must_use]
pub fn click(front_to_back: &[(isize, bool)], foreground: isize) -> Click {
    let Some(&(front, minimized)) = front_to_back
        .iter()
        .find(|(_, minimized)| !minimized)
        .or_else(|| front_to_back.first())
    else {
        return Click::Open;
    };
    if front == foreground && !minimized {
        Click::Minimize(front)
    } else {
        Click::Front(front)
    }
}

/// The window to bring forward when an app's windows are taken in turn (a
/// Ctrl+click, a notch of the wheel): the one `step` after the foreground
/// window among `windows` (in the order they opened), wrapping; the first
/// when none of them is in front.
#[must_use]
pub fn next(windows: &[isize], foreground: isize, step: isize) -> Option<isize> {
    let n = windows.len() as isize;
    if n == 0 {
        return None;
    }
    let at = windows.iter().position(|&w| w == foreground);
    let i = match at {
        Some(i) => (i as isize + step).rem_euclid(n),
        None => 0,
    };
    Some(windows[i as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(order: &Order) -> Vec<(&str, bool)> {
        order
            .entries()
            .iter()
            .map(|e| (e.id.as_str(), e.pinned))
            .collect()
    }

    #[test]
    fn pinned_apps_come_first_and_running_ones_after_in_the_order_they_opened() {
        let mut o = Order::new(["edge".into(), "files".into(), "edge".into()]);
        assert_eq!(ids(&o), [("edge", true), ("files", true)]);
        assert!(o.sync(["map"]));
        assert!(o.sync(["map", "info"]));
        // A pinned app that opens keeps its one button.
        assert!(!o.sync(["map", "files", "info"]));
        assert_eq!(
            ids(&o),
            [
                ("edge", true),
                ("files", true),
                ("map", false),
                ("info", false)
            ]
        );
    }

    #[test]
    fn an_app_that_is_not_pinned_goes_when_it_closes_and_a_pinned_one_stays() {
        let mut o = Order::new(["files".into()]);
        o.sync(["files", "map", "info"]);
        assert!(o.sync(["info"]));
        assert_eq!(ids(&o), [("files", true), ("info", false)]);
    }

    #[test]
    fn pinning_keeps_an_app_where_it_is_and_it_stays_when_it_closes() {
        let mut o = Order::new(["files".into()]);
        o.sync(["info", "map"]);
        assert!(o.pin("info", None));
        assert!(!o.pin("info", Some(0)), "pinned already: no change");
        o.sync(["map"]);
        assert_eq!(ids(&o), [("files", true), ("info", true), ("map", false)]);
        assert_eq!(o.pins(), ["files", "info"]);
    }

    #[test]
    fn unpinning_keeps_a_running_app_until_it_closes_and_takes_another_at_once() {
        let mut o = Order::new(["files".into(), "map".into(), "edge".into()]);
        o.sync(["map"]);
        assert!(o.unpin("map", true));
        assert_eq!(ids(&o)[1], ("map", false));
        o.sync(Vec::<&str>::new());
        assert_eq!(ids(&o), [("files", true), ("edge", true)]);
        assert!(o.unpin("edge", false));
        assert!(!o.unpin("edge", false));
        assert_eq!(ids(&o), [("files", true)]);
    }

    #[test]
    fn a_dragged_app_keeps_its_place_and_stays_pinned_or_not() {
        let mut o = Order::new(["a".into(), "b".into(), "c".into()]);
        o.sync(["d"]);
        assert!(o.move_to("c", 0));
        assert!(o.move_to("d", 1));
        assert!(!o.move_to("d", 1));
        assert_eq!(
            ids(&o),
            [("c", true), ("d", false), ("a", true), ("b", true)]
        );
        // The pins' order is saved; started again, the running app that is
        // not pinned comes after them.
        let mut again = Order::new(o.pins());
        again.sync(["d"]);
        assert_eq!(
            ids(&again),
            [("c", true), ("a", true), ("b", true), ("d", false)]
        );
    }

    #[test]
    fn an_app_let_go_before_another_goes_there_whatever_the_bar_leaves_out() {
        let mut o = Order::new(["a".into(), "b".into(), "c".into()]);
        o.sync(["x", "d"]);
        // The bar shows a, b, c, d (x is on another desktop): d dragged
        // before b.
        assert!(o.move_before("d", Some("b")));
        assert!(o.move_before("a", None));
        assert!(!o.move_before("a", None));
        assert!(!o.move_before("gone", Some("b")));
        assert_eq!(
            ids(&o),
            [
                ("d", false),
                ("b", true),
                ("c", true),
                ("x", false),
                ("a", true)
            ]
        );
    }

    #[test]
    fn a_dropped_shortcut_is_pinned_where_it_fell_once() {
        let mut o = Order::new(["a".into(), "b".into()]);
        assert!(o.pin("map", Some(1)));
        assert!(!o.pin("map", Some(0)));
        assert!(o.pin("end", Some(99)));
        assert_eq!(o.pins(), ["a", "map", "b", "end"]);
    }

    #[test]
    fn the_pins_are_saved_whole_and_read_back() {
        let dir = std::env::temp_dir().join(format!("vanta-order-{}", std::process::id()));
        let path = dir.join("bar-pins.json");
        assert_eq!(load(&path), None);
        save(
            &path,
            &["a".into(), r"shell:AppsFolder\X_8wekyb3d8bbwe!App".into()],
        )
        .unwrap();
        assert_eq!(
            load(&path),
            Some(vec![
                "a".into(),
                r"shell:AppsFolder\X_8wekyb3d8bbwe!App".into()
            ])
        );
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_click_opens_brings_forward_or_minimises() {
        assert_eq!(click(&[], 7), Click::Open);
        // One window, not in front: it comes forward; in front: minimised.
        assert_eq!(click(&[(5, false)], 7), Click::Front(5));
        assert_eq!(click(&[(5, false)], 5), Click::Minimize(5));
        // Minimised: restored, even while it is still the foreground
        // window (minimised without being deactivated).
        assert_eq!(click(&[(5, true)], 7), Click::Front(5));
        assert_eq!(click(&[(5, true)], 5), Click::Front(5));
        // Several: the front one that is not minimised.
        assert_eq!(
            click(&[(4, true), (5, false), (6, false)], 5),
            Click::Minimize(5)
        );
        assert_eq!(click(&[(4, true), (5, false)], 9), Click::Front(5));
    }

    #[test]
    fn windows_come_forward_in_turn_and_wrap() {
        assert_eq!(next(&[], 1, 1), None);
        assert_eq!(next(&[1, 2, 3], 9, 1), Some(1));
        assert_eq!(next(&[1, 2, 3], 1, 1), Some(2));
        assert_eq!(next(&[1, 2, 3], 3, 1), Some(1));
        assert_eq!(next(&[1, 2, 3], 1, -1), Some(3));
    }
}
