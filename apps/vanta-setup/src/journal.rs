//! What an install did so far, so that it can be taken back when a later
//! step fails: each thing done leaves the way back here. Once every step
//! went well, what was kept for the way back goes.

use serde::{Deserialize, Serialize};

/// What was put back, as the window says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Back {
    Files,
    Service,
    Registration,
    Shortcuts,
}

impl Back {
    /// In the window's words, after "Put back:".
    pub fn label(self) -> &'static str {
        match self {
            Back::Files => "VANTA's files",
            Back::Service => "The frame rate service",
            Back::Registration => "What Windows knows of VANTA",
            Back::Shortcuts => "Shortcuts",
        }
    }
}

type Undo = Box<dyn FnOnce() -> Result<(), String>>;

/// See the module.
#[derive(Default)]
pub struct Journal {
    undo: Vec<(Back, Undo)>,
    tidy: Vec<Box<dyn FnOnce()>>,
}

/// How taking back went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakenBack {
    /// What is as it was, each once, the last done first.
    pub back: Vec<Back>,
    /// What could not be put back, and why.
    pub left: Vec<String>,
}

impl Journal {
    /// `f` takes back what was just done.
    pub fn done(&mut self, what: Back, f: impl FnOnce() -> Result<(), String> + 'static) {
        self.undo.push((what, Box::new(f)));
    }

    /// `f` runs once everything went well.
    pub fn after(&mut self, f: impl FnOnce() + 'static) {
        self.tidy.push(Box::new(f));
    }

    /// Takes everything back, the last thing first. One that cannot be
    /// does not keep the others from it.
    pub fn take_back(self) -> TakenBack {
        let mut taken = TakenBack::default();
        for (what, f) in self.undo.into_iter().rev() {
            match f() {
                Ok(()) if !taken.back.contains(&what) => taken.back.push(what),
                Ok(()) => {}
                Err(e) => taken.left.push(e),
            }
        }
        taken
    }

    /// It stays: what was kept for the way back goes.
    pub fn keep(self) {
        for f in self.tidy {
            f();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn the_last_thing_done_is_taken_back_first_and_one_failure_stops_nothing() {
        let said: Rc<RefCell<Vec<&str>>> = Rc::default();
        let mut j = Journal::default();
        let does = |name: &'static str, fine: bool| {
            let said = Rc::clone(&said);
            move || {
                said.borrow_mut().push(name);
                if fine {
                    Ok(())
                } else {
                    Err(format!("{name}: in use"))
                }
            }
        };
        j.done(Back::Files, does("one", true));
        j.done(Back::Files, does("two", true));
        j.done(Back::Service, does("service", false));
        j.done(Back::Registration, does("key", true));
        j.after(|| panic!("nothing is tidied after a failure"));
        let taken = j.take_back();
        assert_eq!(*said.borrow(), ["key", "service", "two", "one"]);
        assert_eq!(taken.back, [Back::Registration, Back::Files]);
        assert_eq!(taken.left, ["service: in use"]);
    }

    #[test]
    fn what_was_kept_for_the_way_back_goes_when_all_went_well() {
        let gone = Rc::new(RefCell::new(false));
        let mut j = Journal::default();
        j.done(Back::Files, || panic!("nothing is taken back"));
        let g = Rc::clone(&gone);
        j.after(move || *g.borrow_mut() = true);
        j.keep();
        assert!(*gone.borrow());
    }
}
