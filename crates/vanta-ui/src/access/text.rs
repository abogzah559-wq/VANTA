//! UI Automation's text ranges over a field's text (its text pattern):
//! read by character, word and the whole of it (a field is one line, so a
//! line, a paragraph and a page are all of it), selected, and found in.
//!
//! A range holds two offsets (UTF-16 units) into the text as it is when
//! asked: what changed since only moves them back within it.
//!
//! `#![allow(unsafe_code)]`: COM objects and UI Automation's functions.
//! `#![allow(non_upper_case_globals)]`: UI Automation's ids keep
//! Windows' names where they are matched.
#![allow(unsafe_code)]
#![allow(non_upper_case_globals)]

use std::cell::Cell;
use std::rc::{Rc, Weak};

use windows::core::{implement, Error, Interface, Ref, Result, BOOL, BSTR};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

use super::provider::{doubles, gone, text_len, unknowns, Hub};
use super::TextView;
use crate::layout::NodeId;

fn invalid() -> Error {
    Error::from_hresult(windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32))
}

/// A range of a field's text, `start..end`.
#[implement(ITextRangeProvider, Agile = false)]
pub(crate) struct TextRange {
    hub: Weak<Hub>,
    tree: u32,
    node: NodeId,
    start: Cell<usize>,
    end: Cell<usize>,
}

/// A new range of `node`'s text.
pub(crate) fn range(
    hub: &Rc<Hub>,
    tree: u32,
    node: NodeId,
    start: usize,
    end: usize,
) -> ITextRangeProvider {
    TextRange {
        hub: Rc::downgrade(hub),
        tree,
        node,
        start: Cell::new(start.min(end)),
        end: Cell::new(start.max(end)),
    }
    .into()
}

/// Where a unit's edges are in a text: the clusters' for a character, the
/// words' starts for a word, the lines' and the paragraphs' for those, else
/// the whole text's.
fn edges(view: &dyn TextView, unit: TextUnit) -> Vec<usize> {
    let len = text_len(view);
    let mut e = match unit {
        TextUnit_Character => view.stops(),
        TextUnit_Word => view.words(),
        TextUnit_Line => view.lines(),
        TextUnit_Paragraph => {
            let text: Vec<u16> = view.text().encode_utf16().collect();
            let ends = text.iter().enumerate().filter(|(_, &u)| u == 10);
            ends.map(|(i, _)| i + 1).collect()
        }
        _ => Vec::new(),
    };
    e.push(0);
    e.push(len);
    e.retain(|&x| x <= len);
    e.sort_unstable();
    e.dedup();
    e
}

/// The edge `count` units on from `at` (back when negative), and how many
/// it moved.
fn step(edges: &[usize], at: usize, count: i32) -> (usize, i32) {
    let mut pos = at;
    let mut moved = 0;
    if count > 0 {
        while moved < count {
            match edges.iter().copied().find(|&e| e > pos) {
                Some(e) => pos = e,
                None => break,
            }
            moved += 1;
        }
    } else {
        while moved > count {
            match edges.iter().rev().copied().find(|&e| e < pos) {
                Some(e) => pos = e,
                None => break,
            }
            moved -= 1;
        }
    }
    (pos, moved)
}

impl TextRange {
    /// The window's side and the field's text, as they are now.
    fn view(&self) -> Result<(Rc<Hub>, Rc<dyn TextView>)> {
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        let s = hub.snapshot();
        if s.tree != self.tree {
            return Err(gone());
        }
        let e = s.element(self.node).ok_or_else(gone)?;
        let view = e.access.text.clone().ok_or_else(gone)?;
        Ok((hub, view))
    }

    /// Its ends within the text as it is now.
    fn ends(&self, view: &dyn TextView) -> (usize, usize) {
        let len = text_len(view);
        let (s, e) = (self.start.get().min(len), self.end.get().min(len));
        self.start.set(s.min(e));
        self.end.set(s.max(e));
        (s.min(e), s.max(e))
    }

    fn set(&self, start: usize, end: usize) {
        self.start.set(start);
        self.end.set(end);
    }

    fn get(&self, which: TextPatternRangeEndpoint) -> usize {
        if which == TextPatternRangeEndpoint_Start {
            self.start.get()
        } else {
            self.end.get()
        }
    }

    /// Moves one end; past the other, that one comes along.
    fn put(&self, which: TextPatternRangeEndpoint, to: usize) {
        if which == TextPatternRangeEndpoint_Start {
            self.start.set(to);
            if self.end.get() < to {
                self.end.set(to);
            }
        } else {
            self.end.set(to);
            if self.start.get() > to {
                self.start.set(to);
            }
        }
    }

    /// Another range, of the same field.
    fn other<'a>(&self, r: &'a Ref<ITextRangeProvider>) -> Result<&'a TextRange> {
        let r = r.ok()?;
        let other = r
            .cast_object_ref::<TextRange>()
            .map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        if other.tree != self.tree || other.node != self.node {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        Ok(other)
    }

    fn copy(&self, start: usize, end: usize) -> Result<ITextRangeProvider> {
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        Ok(range(&hub, self.tree, self.node, start, end))
    }
}

/// `text`'s UTF-16 units `from..to`.
fn slice(text: &str, from: usize, to: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let to = to.min(units.len());
    String::from_utf16_lossy(&units[from.min(to)..to])
}

/// Where `needle` is in `hay` (UTF-16 units), the first or the last.
fn find(hay: &[u16], needle: &[u16], backward: bool, ignore_case: bool) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let fold = |u: &[u16]| -> String {
        let s = String::from_utf16_lossy(u);
        if ignore_case {
            s.chars().flat_map(char::to_lowercase).collect()
        } else {
            s
        }
    };
    let want = fold(needle);
    let at = |i: usize| fold(&hay[i..i + needle.len()]) == want;
    let last = hay.len() - needle.len();
    if backward {
        (0..=last).rev().find(|&i| at(i))
    } else {
        (0..=last).find(|&i| at(i))
    }
}

impl ITextRangeProvider_Impl for TextRange_Impl {
    fn Clone(&self) -> Result<ITextRangeProvider> {
        self.copy(self.start.get(), self.end.get())
    }

    fn Compare(&self, range: Ref<ITextRangeProvider>) -> Result<BOOL> {
        let (_, view) = self.view()?;
        let ours = self.ends(&*view);
        let other = self.other(&range)?;
        Ok((other.ends(&*view) == ours).into())
    }

    fn CompareEndpoints(
        &self,
        endpoint: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        target_endpoint: TextPatternRangeEndpoint,
    ) -> Result<i32> {
        let (_, view) = self.view()?;
        self.ends(&*view);
        let other = self.other(&target)?;
        other.ends(&*view);
        let (a, b) = (self.get(endpoint), other.get(target_endpoint));
        Ok(match a.cmp(&b) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }

    fn ExpandToEnclosingUnit(&self, unit: TextUnit) -> Result<()> {
        let (_, view) = self.view()?;
        let (start, _) = self.ends(&*view);
        let edges = edges(&*view, unit);
        let from = edges
            .iter()
            .rev()
            .copied()
            .find(|&e| e <= start)
            .unwrap_or(0);
        let to = edges.iter().copied().find(|&e| e > from).unwrap_or(from);
        self.set(from, to);
        Ok(())
    }

    fn FindAttribute(
        &self,
        _attribute: UIA_TEXTATTRIBUTE_ID,
        _value: &VARIANT,
        _backward: BOOL,
    ) -> Result<ITextRangeProvider> {
        // The text has one look throughout: no run of its own to find.
        Err(Error::empty())
    }

    fn FindText(
        &self,
        text: &BSTR,
        backward: BOOL,
        ignore_case: BOOL,
    ) -> Result<ITextRangeProvider> {
        let (_, view) = self.view()?;
        let (start, end) = self.ends(&*view);
        let all: Vec<u16> = view.text().encode_utf16().collect();
        let needle: Vec<u16> = text.to_vec();
        match find(
            &all[start..end],
            &needle,
            backward.as_bool(),
            ignore_case.as_bool(),
        ) {
            Some(at) => self.copy(start + at, start + at + needle.len()),
            None => Err(Error::empty()),
        }
    }

    fn GetAttributeValue(&self, attribute: UIA_TEXTATTRIBUTE_ID) -> Result<VARIANT> {
        let (hub, _) = self.view()?;
        let s = hub.snapshot();
        let enabled = s.element(self.node).is_some_and(|e| e.access.enabled);
        if attribute == UIA_IsReadOnlyAttributeId {
            return Ok((!enabled).into());
        }
        // SAFETY: a plain call; the value is UI Automation's own.
        let not = unsafe { UiaGetReservedNotSupportedValue()? };
        Ok(VARIANT::from(not))
    }

    fn GetBoundingRectangles(&self) -> Result<*mut SAFEARRAY> {
        let (hub, view) = self.view()?;
        let (start, end) = self.ends(&*view);
        let s = hub.snapshot();
        let part = s.element(self.node).and_then(|e| e.part);
        let shown = s.element(self.node).map(super::Element::visible);
        let mut boxes = Vec::new();
        if let Some(shown) = shown {
            for r in view.rects(start, end) {
                let r = crate::input::intersect(r, shown);
                if r.w > 0.0 && r.h > 0.0 {
                    boxes.push(r);
                }
            }
        }
        let mut values = Vec::with_capacity(boxes.len() * 4);
        for r in boxes {
            let s = hub.screen_rect(part, r);
            values.extend([s.left, s.top, s.width, s.height]);
        }
        doubles(&values)
    }

    fn GetEnclosingElement(&self) -> Result<IRawElementProviderSimple> {
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        Ok(hub.item(self.tree, self.node))
    }

    fn GetText(&self, max: i32) -> Result<BSTR> {
        let (_, view) = self.view()?;
        let (start, end) = self.ends(&*view);
        let end = match usize::try_from(max) {
            Ok(m) => end.min(start + m),
            Err(_) => end,
        };
        Ok(BSTR::from(slice(&view.text(), start, end)))
    }

    fn Move(&self, unit: TextUnit, count: i32) -> Result<i32> {
        let (_, view) = self.view()?;
        let (start, end) = self.ends(&*view);
        if count == 0 {
            return Ok(0);
        }
        let edges = edges(&*view, unit);
        // From the start of the unit it is in.
        let from = edges
            .iter()
            .rev()
            .copied()
            .find(|&e| e <= start)
            .unwrap_or(0);
        let (at, moved) = if count < 0 && from < start {
            let (at, m) = step(&edges, from, count + 1);
            (at, m - 1)
        } else {
            step(&edges, from, count)
        };
        if moved == 0 {
            return Ok(0);
        }
        if start == end {
            self.set(at, at);
        } else {
            let to = edges.iter().copied().find(|&e| e > at).unwrap_or(at);
            self.set(at, to);
        }
        Ok(moved)
    }

    fn MoveEndpointByUnit(
        &self,
        endpoint: TextPatternRangeEndpoint,
        unit: TextUnit,
        count: i32,
    ) -> Result<i32> {
        let (_, view) = self.view()?;
        self.ends(&*view);
        let edges = edges(&*view, unit);
        let (to, moved) = step(&edges, self.get(endpoint), count);
        self.put(endpoint, to);
        Ok(moved)
    }

    fn MoveEndpointByRange(
        &self,
        endpoint: TextPatternRangeEndpoint,
        target: Ref<ITextRangeProvider>,
        target_endpoint: TextPatternRangeEndpoint,
    ) -> Result<()> {
        let (_, view) = self.view()?;
        self.ends(&*view);
        let other = self.other(&target)?;
        other.ends(&*view);
        self.put(endpoint, other.get(target_endpoint));
        Ok(())
    }

    fn Select(&self) -> Result<()> {
        let (hub, view) = self.view()?;
        let (start, end) = self.ends(&*view);
        view.select(start, end);
        hub.changed();
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        // One selection only.
        Err(invalid())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(invalid())
    }

    fn ScrollIntoView(&self, _align_to_top: BOOL) -> Result<()> {
        // The field shows its caret itself: the page shows the field.
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        hub.show(self.tree, self.node)
    }

    fn GetChildren(&self) -> Result<*mut SAFEARRAY> {
        // A field's text holds no elements.
        unknowns(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stop_at_the_edges() {
        let e = [0, 3, 7, 10];
        assert_eq!(step(&e, 0, 2), (7, 2));
        assert_eq!(step(&e, 5, 1), (7, 1));
        assert_eq!(step(&e, 5, -1), (3, -1));
        assert_eq!(step(&e, 7, 9), (10, 1));
        assert_eq!(step(&e, 3, -9), (0, -1));
    }

    #[test]
    fn text_is_found_either_way_and_without_case() {
        let hay: Vec<u16> = "Wi-Fi and wi-fi".encode_utf16().collect();
        let needle: Vec<u16> = "wi-fi".encode_utf16().collect();
        assert_eq!(find(&hay, &needle, false, false), Some(10));
        assert_eq!(find(&hay, &needle, false, true), Some(0));
        assert_eq!(find(&hay, &needle, true, true), Some(10));
        assert_eq!(find(&hay, &[], false, true), None);
        assert_eq!(slice("a😀b", 1, 3), "😀");
    }
}
