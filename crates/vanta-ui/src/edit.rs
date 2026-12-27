//! What a text field holds and how it is edited, as Windows' edit controls
//! do: the text, the caret and the selection's other end (byte offsets),
//! and the changes Ctrl+Z takes back. A field's one line takes a line
//! break as a space; a text area's lines keep it ([`Edit::with_lines`]).
//!
//! The caret stands only where the field's layout says it may (its
//! `stops`: the starts of clusters, so a letter and its marks, or a
//! ligature, move and go as one). A word runs to the next white space.
//! Typing in a row is taken back in one step; moving the caret, deleting
//! or pasting starts another.

use std::ops::Range;

/// The text, caret, selection and history of a field (see the module).
#[derive(Clone, Debug, Default)]
pub struct Edit {
    text: String,
    caret: usize,
    anchor: usize,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Option<Change>,
    /// The most characters it takes; none: no limit.
    max: Option<usize>,
    /// It keeps line breaks (a text area's).
    lines: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Type,
    Delete,
}

/// A way the caret moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    /// A cluster towards the start of the text (or a word).
    Back {
        word: bool,
    },
    /// A cluster towards its end (or to the start of the next word).
    On {
        word: bool,
    },
    Start,
    End,
}

impl Edit {
    pub fn new(text: &str) -> Self {
        let mut e = Self::default();
        e.set_text(text);
        e
    }

    /// It keeps line breaks (`\r\n` and `\r` taken as `\n`), as a text
    /// area's lines do.
    pub fn with_lines(mut self) -> Self {
        self.lines = true;
        self
    }

    /// It takes at most `max` characters: typing and pasting past it are
    /// cut.
    pub fn with_max(mut self, max: usize) -> Self {
        self.max = Some(max);
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selection's other end (the caret's when nothing is selected).
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Replaces the whole text (not a user's edit: no undo), the caret at
    /// its end.
    pub fn set_text(&mut self, text: &str) {
        self.text = clean(text, self.lines);
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.last = None;
    }

    /// Puts the caret at `index` (on a character boundary), the selection's
    /// other end staying when `extend`.
    pub fn put(&mut self, index: usize, extend: bool) {
        let index = self.boundary(index.min(self.text.len()));
        self.caret = index;
        if !extend {
            self.anchor = index;
        }
        self.last = None;
    }

    /// Selects from `from` to `to` (the caret at `to`).
    pub fn select(&mut self, from: usize, to: usize) {
        self.anchor = self.boundary(from.min(self.text.len()));
        self.caret = self.boundary(to.min(self.text.len()));
        self.last = None;
    }

    pub fn select_all(&mut self) {
        self.select(0, self.text.len());
    }

    /// Selects the word at `index` (or the white space there).
    pub fn select_word(&mut self, index: usize, stops: &[usize]) {
        let index = self.boundary(index.min(self.text.len()));
        let space = |i: usize| {
            self.text[i..]
                .chars()
                .next()
                .is_some_and(char::is_whitespace)
        };
        // The character after the index, or before it at the end.
        let at = if index == self.text.len() {
            prev(stops, index)
        } else {
            index
        };
        let kind = space(at);
        let mut start = at;
        while start > 0 {
            let p = prev(stops, start);
            if space(p) != kind {
                break;
            }
            start = p;
        }
        let mut end = at;
        while end < self.text.len() && space(end) == kind {
            end = next(stops, end, self.text.len());
        }
        self.select(start, end);
    }

    /// Moves the caret `how` over `stops`; with `extend` the selection
    /// grows; without, a selection collapses to its end that way.
    pub fn go(&mut self, how: Move, extend: bool, stops: &[usize]) {
        let len = self.text.len();
        let sel = self.selection();
        let to = match how {
            Move::Back { word: false } if !extend && !sel.is_empty() => sel.start,
            Move::On { word: false } if !extend && !sel.is_empty() => sel.end,
            Move::Back { word } => {
                if word {
                    self.word_back(self.caret, stops)
                } else {
                    prev(stops, self.caret)
                }
            }
            Move::On { word } => {
                if word {
                    self.word_on(self.caret, stops)
                } else {
                    next(stops, self.caret, len)
                }
            }
            Move::Start => 0,
            Move::End => len,
        };
        self.put(to, extend);
    }

    /// Types `text` over the selection. Returns whether the text changed.
    pub fn insert(&mut self, text: &str) -> bool {
        let mut text = clean(text, self.lines);
        if let Some(max) = self.max {
            let kept = self.text.chars().count() - self.selected().chars().count();
            let room = max.saturating_sub(kept);
            if let Some((cut, _)) = text.char_indices().nth(room) {
                text.truncate(cut);
            }
        }
        if text.is_empty() && self.selection().is_empty() {
            return false;
        }
        let typing = text.chars().count() == 1 && self.selection().is_empty();
        self.remember(if typing { Some(Change::Type) } else { None });
        let sel = self.selection();
        self.text.replace_range(sel.clone(), &text);
        self.caret = sel.start + text.len();
        self.anchor = self.caret;
        true
    }

    /// Backspace (with Ctrl: the word before): deletes the selection, or
    /// what is before the caret (of an Arabic letter with its marks, the
    /// last mark). Returns whether the text changed.
    pub fn backspace(&mut self, word: bool, stops: &[usize]) -> bool {
        let sel = self.selection();
        let range = if !sel.is_empty() {
            sel
        } else if word {
            self.word_back(self.caret, stops)..self.caret
        } else {
            let from = prev(stops, self.caret);
            // One letter or mark of what is written joined ("لا", a letter
            // with its marks), as Windows' own fields do.
            match self.text[from..self.caret].chars().next_back() {
                Some(c) if joins(c) => self.caret - c.len_utf8()..self.caret,
                _ => from..self.caret,
            }
        };
        self.delete_range(range)
    }

    /// Delete (with Ctrl: to the next word): deletes the selection, or what
    /// is after the caret. Returns whether the text changed.
    pub fn delete(&mut self, word: bool, stops: &[usize]) -> bool {
        let sel = self.selection();
        let len = self.text.len();
        let range = if !sel.is_empty() {
            sel
        } else if word {
            self.caret..self.word_on(self.caret, stops)
        } else {
            self.caret..next(stops, self.caret, len)
        };
        self.delete_range(range)
    }

    /// Takes out the selection, returning it (Ctrl+X).
    pub fn cut(&mut self) -> Option<String> {
        let sel = self.selection();
        if sel.is_empty() {
            return None;
        }
        let taken = self.text[sel.clone()].to_owned();
        self.remember(None);
        self.text.replace_range(sel.clone(), "");
        self.caret = sel.start;
        self.anchor = sel.start;
        Some(taken)
    }

    /// Ctrl+Z: whether there was a change to take back.
    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.restore(s);
        true
    }

    /// Ctrl+Y: whether there was a change to make again.
    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.restore(s);
        true
    }

    fn delete_range(&mut self, range: Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.remember(Some(Change::Delete));
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
        self.anchor = range.start;
        true
    }

    /// Keeps the text as it is before a change of `kind`: a change of the
    /// kind of the last one joins it.
    fn remember(&mut self, kind: Option<Change>) {
        if kind.is_none() || kind != self.last {
            let s = self.snapshot();
            self.undo.push(s);
        }
        self.redo.clear();
        self.last = kind;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.text.clone(),
            caret: self.caret,
            anchor: self.anchor,
        }
    }

    fn restore(&mut self, s: Snapshot) {
        self.text = s.text;
        self.caret = s.caret.min(self.text.len());
        self.anchor = s.anchor.min(self.text.len());
        self.last = None;
    }

    /// `index`, or the character boundary before it.
    fn boundary(&self, mut index: usize) -> usize {
        while !self.text.is_char_boundary(index) {
            index -= 1;
        }
        index
    }

    fn space_at(&self, i: usize) -> bool {
        self.text[i..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
    }

    /// The start of the word before `from` (white space before it passed).
    fn word_back(&self, from: usize, stops: &[usize]) -> usize {
        let mut i = from;
        while i > 0 && self.space_at(prev(stops, i)) {
            i = prev(stops, i);
        }
        while i > 0 && !self.space_at(prev(stops, i)) {
            i = prev(stops, i);
        }
        i
    }

    /// Where the words start, as Ctrl+Right goes from the text's start:
    /// with 0 and the text's length.
    pub fn word_starts(&self, stops: &[usize]) -> Vec<usize> {
        let len = self.text.len();
        let mut out = vec![0];
        let mut at = 0;
        while at < len {
            at = self.word_on(at, stops);
            out.push(at);
        }
        out
    }

    /// The start of the next word after `from` (its word, then white
    /// space, passed).
    fn word_on(&self, from: usize, stops: &[usize]) -> usize {
        let len = self.text.len();
        let mut i = from;
        while i < len && !self.space_at(i) {
            i = next(stops, i, len);
        }
        while i < len && self.space_at(i) {
            i = next(stops, i, len);
        }
        i
    }
}

/// Whether `c` is of a script whose letters join into one shape, or carry
/// marks of their own.
fn joins(c: char) -> bool {
    crate::text::is_arabic(c) || ('\u{0590}'..='\u{05FF}').contains(&c)
}

/// The stop before `i` (0 at the start).
fn prev(stops: &[usize], i: usize) -> usize {
    stops.iter().rev().copied().find(|&s| s < i).unwrap_or(0)
}

/// The stop after `i` (`len` at the end).
fn next(stops: &[usize], i: usize, len: usize) -> usize {
    stops.iter().copied().find(|&s| s > i).unwrap_or(len)
}

/// One line: line breaks and tabs become spaces, other controls go.
fn clean(text: &str, lines: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_break = false;
    let mut last_cr = false;
    for c in text.chars() {
        if lines {
            // A text area's: each break one `\n` (`\r\n` one break).
            let cr = c == '\r';
            match c {
                '\n' if last_cr => {}
                '\r' | '\n' => out.push('\n'),
                '\t' => out.push(' '),
                c if c.is_control() => {}
                c => out.push(c),
            }
            last_cr = cr;
            continue;
        }
        match c {
            '\r' | '\n' => {
                if !last_break {
                    out.push(' ');
                }
                last_break = true;
                continue;
            }
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
        last_break = false;
    }
    out
}

/// Every character boundary of `text`: the stops of a text with no
/// clusters wider than a character.
pub fn char_stops(text: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stops(e: &Edit) -> Vec<usize> {
        char_stops(e.text())
    }

    #[test]
    fn typing_replaces_the_selection_and_moves_the_caret() {
        let mut e = Edit::new("hello world");
        e.select(0, 5);
        assert!(e.insert("bye"));
        assert_eq!((e.text(), e.caret(), e.anchor()), ("bye world", 3, 3));
        assert!(e.insert("!"));
        assert_eq!(e.text(), "bye! world");
        // Line breaks become one space; other controls go.
        assert!(e.insert("a\r\nb\u{7}"));
        assert_eq!(e.text(), "bye!a b world");
    }

    /// A lam with an alef is one shape, and one step for the arrows.
    #[test]
    fn backspace_takes_one_arabic_letter_or_mark_at_a_time() {
        let mut e = Edit::new("سلا");
        e.go(Move::End, false, &[0, 2, 6]);
        assert!(e.backspace(false, &[0, 2, 6]));
        assert_eq!((e.text(), e.caret()), ("سل", 4));
        // A letter with a shadda and a fatha.
        let mut e = Edit::new("ب\u{651}\u{64E}");
        e.go(Move::End, false, &[0, 6]);
        assert!(e.backspace(false, &[0, 6]));
        assert_eq!(e.text(), "ب\u{651}");
        // What is drawn as one sign goes whole.
        let family = "👩\u{200D}👧";
        let mut e = Edit::new(family);
        e.go(Move::End, false, &[0, family.len()]);
        assert!(e.backspace(false, &[0, family.len()]));
        assert_eq!(e.text(), "");
    }

    #[test]
    fn the_arrows_move_by_cluster_and_word_and_shift_selects() {
        let mut e = Edit::new("ab  cd ef");
        let s = stops(&e);
        e.put(0, false);
        e.go(Move::On { word: true }, false, &s);
        assert_eq!(e.caret(), 4, "to the next word's start");
        e.go(Move::On { word: true }, true, &s);
        assert_eq!((e.caret(), e.selected()), (7, "cd "));
        // Without Shift, a selection collapses to its end that way.
        e.go(Move::Back { word: false }, false, &s);
        assert_eq!((e.caret(), e.anchor()), (4, 4));
        e.go(Move::Back { word: true }, false, &s);
        assert_eq!(e.caret(), 0);
        e.go(Move::End, true, &s);
        assert_eq!(e.selected(), "ab  cd ef");
        // A cluster (a letter and its mark) moves whole.
        let mut a = Edit::new("بَب");
        let clusters = vec![0, 4, 6];
        a.put(0, false);
        a.go(Move::On { word: false }, false, &clusters);
        assert_eq!(a.caret(), 4);
        // Backspace takes its mark first.
        assert!(a.backspace(false, &clusters));
        assert_eq!(a.caret(), 2);
        assert!(a.backspace(false, &[0, 2, 4]));
        assert_eq!(a.text(), "ب");
    }

    #[test]
    fn backspace_and_delete_take_a_cluster_a_word_or_the_selection() {
        let mut e = Edit::new("one two three");
        let s = stops(&e);
        assert!(e.backspace(true, &s));
        assert_eq!(e.text(), "one two ");
        assert!(e.backspace(true, &stops(&e)));
        assert_eq!(e.text(), "one ");
        e.put(0, false);
        assert!(e.delete(true, &stops(&e)));
        assert_eq!(e.text(), "");
        assert!(!e.backspace(false, &stops(&e)), "nothing to take");
        let mut f = Edit::new("abc");
        f.select(1, 2);
        assert!(f.delete(false, &stops(&f)));
        assert_eq!((f.text(), f.caret()), ("ac", 1));
    }

    #[test]
    fn typing_in_a_row_is_taken_back_in_one_step() {
        let mut e = Edit::new("");
        for c in ["a", "b", "c"] {
            e.insert(c);
        }
        e.put(1, false);
        e.insert("X");
        assert_eq!(e.text(), "aXbc");
        assert!(e.undo());
        assert_eq!(e.text(), "abc");
        assert!(e.undo());
        assert_eq!(e.text(), "");
        assert!(!e.undo());
        assert!(e.redo());
        assert_eq!(e.text(), "abc");
        assert!(e.redo());
        assert_eq!((e.text(), e.caret()), ("aXbc", 2));
        // A new change clears what could be made again.
        e.undo();
        e.insert("Y");
        assert!(!e.redo());
    }

    #[test]
    fn a_double_press_selects_a_word_or_the_white_space() {
        let mut e = Edit::new("go  far");
        let s = stops(&e);
        e.select_word(1, &s);
        assert_eq!(e.selected(), "go");
        e.select_word(3, &s);
        assert_eq!(e.selected(), "  ");
        e.select_word(7, &s);
        assert_eq!(e.selected(), "far", "at the end: the word before");
    }

    #[test]
    fn the_limit_cuts_what_is_typed_or_pasted() {
        let mut e = Edit::new("").with_max(4);
        assert!(e.insert("abcdef"));
        assert_eq!(e.text(), "abcd");
        assert!(!e.insert("x"), "full");
        e.select(0, 2);
        assert!(e.insert("xyz"));
        assert_eq!(e.text(), "xycd");
        // Cut and paste back.
        e.select(0, 2);
        assert_eq!(e.cut().as_deref(), Some("xy"));
        assert_eq!(e.text(), "cd");
        assert_eq!(e.cut(), None);
    }

    #[test]
    fn a_text_areas_edit_keeps_its_line_breaks() {
        let mut e = Edit::default().with_lines();
        e.set_text("one\r\ntwo\rthree");
        assert_eq!(e.text(), "one\ntwo\nthree");
        assert!(e.insert("\n"));
        assert_eq!(e.text(), "one\ntwo\nthree\n");
        let mut line = Edit::default();
        line.set_text("one\r\ntwo");
        assert_eq!(line.text(), "one two", "a field's one line");
    }
}
