//! The UI toolkit's Gallery to assistive technology (F1.10).
//!
//! Every page, in English and Arabic, dark and light, is read through
//! Windows' UI Automation client as Accessibility Insights reads a window:
//! the checks of its rules engine (axe-windows) that apply to these control
//! types, errors failing and warnings listed; and each element against what
//! the Gallery says it is, which is what Narrator reads (control type, name,
//! description, enabled, toggle state, selection, expansion, value, range,
//! text, where it is). Then the contrast of every text each page shows,
//! against what is under it (`02` §11: at least 4.5:1; text in a disabled
//! control or an inactive window aside, WCAG 1.4.3).
#![cfg(windows)]
// UI Automation's client is COM; its runtime ids are safe arrays.
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::time::Duration;

use vanta::ui_gallery::{Gallery, Options, Which};
use vanta_ui::access::contrast::{self, Ink, Reading, Readings};
use vanta_ui::access::{Control, Element, Pattern, Snapshot, Words};
use vanta_ui::layout::{Direction, Kind, Props, Stack};
use vanta_ui::tokens::{Color, Theme, TEXT_TERTIARY};
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::{Checked, Role, Widget};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::{IUnknown, Interface, Result};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SendMessageW,
    GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, WM_ACTIVATE, WS_EX_TRANSPARENT,
};

const LOOKS: [(bool, Theme); 4] = [
    (false, Theme::Dark),
    (false, Theme::Light),
    (true, Theme::Dark),
    (true, Theme::Light),
];

fn open(ui: &Rc<Ui>, arabic: bool, theme: Theme, page: Which) -> Gallery {
    Gallery::open(
        ui,
        Options {
            arabic,
            theme,
            page,
            corner: Some(common::offscreen()),
            scale: None,
        },
    )
    .unwrap()
}

/// Runs until the counter is no longer read and nothing moves.
fn rest(ui: &Rc<Ui>, gallery: &Gallery) {
    let g = gallery.clone();
    assert!(
        ui.run_until(move || !g.counting(), Duration::from_secs(8))
            .unwrap(),
        "still counting: {}",
        gallery.reading()
    );
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
        .unwrap();
}

fn look(arabic: bool, theme: Theme, page: Which) -> String {
    let language = if arabic { "ar" } else { "en" };
    format!("{page:?} {language} {theme:?}")
}

// ------------------------------------------------------------ the client

/// One element as UI Automation's client reads it.
#[derive(Clone, Debug, Default)]
struct Read {
    parent: Option<usize>,
    runtime: Vec<i32>,
    kind: i32,
    localized: String,
    name: String,
    help: String,
    framework: String,
    /// Left, top, right, bottom, in screen pixels.
    rect: [i32; 4],
    offscreen: bool,
    enabled: bool,
    focusable: bool,
    control: bool,
    /// Whether it is a content element, when it says (UI Automation's
    /// default aside).
    content: Option<bool>,
    /// Its orientation, when it says.
    orientation: Option<i32>,
    dialog: bool,
    patterns: Vec<i32>,
    toggle: Option<i32>,
    selected: Option<bool>,
    /// Many can be selected; one must be.
    selection: Option<(bool, bool)>,
    expanded: Option<i32>,
    /// Value, minimum, maximum, read-only.
    range: Option<(f64, f64, f64, bool)>,
    /// Value, read-only.
    value: Option<(String, bool)>,
    /// Across, down.
    scrollable: Option<(bool, bool)>,
    text: Option<String>,
}

impl Read {
    fn area(&self) -> i64 {
        let [l, t, r, b] = self.rect;
        i64::from((r - l).max(0)) * i64::from((b - t).max(0))
    }

    /// axe-windows' valid rectangle: 25 pixels or more.
    fn valid(&self) -> bool {
        self.area() >= 25
    }

    fn has(&self, p: UIA_PATTERN_ID) -> bool {
        self.patterns.contains(&p.0)
    }

    fn is(&self, kind: UIA_CONTROLTYPE_ID) -> bool {
        self.kind == kind.0
    }

    fn is_any(&self, kinds: &[UIA_CONTROLTYPE_ID]) -> bool {
        kinds.iter().any(|k| self.is(*k))
    }

    fn says(&self) -> String {
        format!("{} “{}”", self.localized, self.name)
    }
}

/// The patterns read, each with the property that says it is there.
const PATTERNS: [(UIA_PATTERN_ID, UIA_PROPERTY_ID); 12] = [
    (UIA_InvokePatternId, UIA_IsInvokePatternAvailablePropertyId),
    (UIA_TogglePatternId, UIA_IsTogglePatternAvailablePropertyId),
    (UIA_ValuePatternId, UIA_IsValuePatternAvailablePropertyId),
    (
        UIA_RangeValuePatternId,
        UIA_IsRangeValuePatternAvailablePropertyId,
    ),
    (
        UIA_SelectionPatternId,
        UIA_IsSelectionPatternAvailablePropertyId,
    ),
    (
        UIA_SelectionItemPatternId,
        UIA_IsSelectionItemPatternAvailablePropertyId,
    ),
    (
        UIA_ExpandCollapsePatternId,
        UIA_IsExpandCollapsePatternAvailablePropertyId,
    ),
    (UIA_ScrollPatternId, UIA_IsScrollPatternAvailablePropertyId),
    (
        UIA_ScrollItemPatternId,
        UIA_IsScrollItemPatternAvailablePropertyId,
    ),
    (UIA_TextPatternId, UIA_IsTextPatternAvailablePropertyId),
    (UIA_WindowPatternId, UIA_IsWindowPatternAvailablePropertyId),
    (
        UIA_GridItemPatternId,
        UIA_IsGridItemPatternAvailablePropertyId,
    ),
];

/// The window `hwnd`'s elements as UI Automation's client reads them, depth
/// first (raw view), from a thread of its own while this one answers.
fn walk(ui: &Ui, hwnd: HWND) -> Vec<Read> {
    let raw = hwnd.0 as isize;
    let reader = std::thread::spawn(move || -> Result<Vec<Read>> {
        // SAFETY: COM on this thread, from start to end; the window handle
        // is the live window the test thread answers for.
        unsafe {
            // As Narrator and Accessibility Insights: per monitor, so what
            // they are told is in the screen's own pixels.
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let read = (|| {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let walker = uia.RawViewWalker()?;
                let none = uia.ReservedNotSupportedValue()?;
                let root = uia.ElementFromHandle(HWND(raw as *mut _))?;
                let mut out = Vec::new();
                visit(&walker, &none, &root, None, &mut out)?;
                Ok(out)
            })();
            CoUninitialize();
            read
        }
    });
    ui.run_until(|| reader.is_finished(), Duration::from_secs(120))
        .unwrap();
    assert!(reader.is_finished(), "UI Automation did not finish reading");
    reader.join().unwrap().unwrap()
}

/// `r`'s element, or none for a null one (no such element).
fn some<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e),
    }
}

/// Reads `e` and what is under it into `out`.
unsafe fn visit(
    walker: &IUIAutomationTreeWalker,
    none: &IUnknown,
    e: &IUIAutomationElement,
    parent: Option<usize>,
    out: &mut Vec<Read>,
) -> Result<()> {
    assert!(out.len() < 5000, "the tree does not end");
    let i = out.len();
    out.push(read(none, e, parent)?);
    let mut child = some(walker.GetFirstChildElement(e))?;
    while let Some(c) = child {
        visit(walker, none, &c, Some(i), out)?;
        child = some(walker.GetNextSiblingElement(&c))?;
    }
    Ok(())
}

unsafe fn runtime_id(e: &IUIAutomationElement) -> Result<Vec<i32>> {
    let array = e.GetRuntimeId()?;
    if array.is_null() {
        return Ok(Vec::new());
    }
    let (low, high) = (SafeArrayGetLBound(array, 1)?, SafeArrayGetUBound(array, 1)?);
    let mut data = std::ptr::null_mut();
    SafeArrayAccessData(array, &mut data)?;
    let n = usize::try_from(high - low + 1).unwrap_or(0);
    let ids = std::slice::from_raw_parts(data.cast::<i32>(), n).to_vec();
    SafeArrayUnaccessData(array)?;
    SafeArrayDestroy(array)?;
    Ok(ids)
}

unsafe fn read(none: &IUnknown, e: &IUIAutomationElement, parent: Option<usize>) -> Result<Read> {
    // What the element says itself (none: UI Automation's default).
    let given = |id: UIA_PROPERTY_ID| -> Result<Option<windows::Win32::System::Variant::VARIANT>> {
        let v = e.GetCurrentPropertyValueEx(id, true)?;
        let missing = IUnknown::try_from(&v).is_ok_and(|u| u.as_raw() == none.as_raw());
        Ok((!missing && !v.is_empty()).then_some(v))
    };
    let flag = |id: UIA_PROPERTY_ID| -> Result<bool> {
        Ok(bool::try_from(&e.GetCurrentPropertyValue(id)?).unwrap_or(false))
    };
    let r = e.CurrentBoundingRectangle()?;
    let mut read = Read {
        parent,
        runtime: runtime_id(e)?,
        kind: e.CurrentControlType()?.0,
        localized: e.CurrentLocalizedControlType()?.to_string(),
        name: e.CurrentName()?.to_string(),
        help: e.CurrentHelpText()?.to_string(),
        framework: e.CurrentFrameworkId()?.to_string(),
        rect: [r.left, r.top, r.right, r.bottom],
        offscreen: e.CurrentIsOffscreen()?.as_bool(),
        enabled: e.CurrentIsEnabled()?.as_bool(),
        focusable: e.CurrentIsKeyboardFocusable()?.as_bool(),
        control: e.CurrentIsControlElement()?.as_bool(),
        content: given(UIA_IsContentElementPropertyId)?.and_then(|v| bool::try_from(&v).ok()),
        orientation: given(UIA_OrientationPropertyId)?.and_then(|v| i32::try_from(&v).ok()),
        dialog: flag(UIA_IsDialogPropertyId)?,
        ..Read::default()
    };
    for (pattern, available) in PATTERNS {
        if flag(available)? {
            read.patterns.push(pattern.0);
        }
    }
    if read.has(UIA_TogglePatternId) {
        let p: IUIAutomationTogglePattern = e.GetCurrentPatternAs(UIA_TogglePatternId)?;
        read.toggle = Some(p.CurrentToggleState()?.0);
    }
    if read.has(UIA_SelectionItemPatternId) {
        let p: IUIAutomationSelectionItemPattern =
            e.GetCurrentPatternAs(UIA_SelectionItemPatternId)?;
        read.selected = Some(p.CurrentIsSelected()?.as_bool());
    }
    if read.has(UIA_SelectionPatternId) {
        let p: IUIAutomationSelectionPattern = e.GetCurrentPatternAs(UIA_SelectionPatternId)?;
        read.selection = Some((
            p.CurrentCanSelectMultiple()?.as_bool(),
            p.CurrentIsSelectionRequired()?.as_bool(),
        ));
    }
    if read.has(UIA_ExpandCollapsePatternId) {
        let p: IUIAutomationExpandCollapsePattern =
            e.GetCurrentPatternAs(UIA_ExpandCollapsePatternId)?;
        read.expanded = Some(p.CurrentExpandCollapseState()?.0);
    }
    if read.has(UIA_RangeValuePatternId) {
        let p: IUIAutomationRangeValuePattern = e.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
        read.range = Some((
            p.CurrentValue()?,
            p.CurrentMinimum()?,
            p.CurrentMaximum()?,
            p.CurrentIsReadOnly()?.as_bool(),
        ));
    }
    if read.has(UIA_ValuePatternId) {
        let p: IUIAutomationValuePattern = e.GetCurrentPatternAs(UIA_ValuePatternId)?;
        read.value = Some((
            p.CurrentValue()?.to_string(),
            p.CurrentIsReadOnly()?.as_bool(),
        ));
    }
    if read.has(UIA_ScrollPatternId) {
        let p: IUIAutomationScrollPattern = e.GetCurrentPatternAs(UIA_ScrollPatternId)?;
        read.scrollable = Some((
            p.CurrentHorizontallyScrollable()?.as_bool(),
            p.CurrentVerticallyScrollable()?.as_bool(),
        ));
    }
    if read.has(UIA_TextPatternId) {
        let p: IUIAutomationTextPattern = e.GetCurrentPatternAs(UIA_TextPatternId)?;
        read.text = Some(p.DocumentRange()?.GetText(-1)?.to_string());
    }
    Ok(read)
}

// ------------------------------------------------------------- the rules

/// What the checks found, a line each.
#[derive(Default)]
struct Found {
    errors: Vec<String>,
    warnings: Vec<String>,
}

/// The tree read, and which of its elements are the Gallery's own (the
/// window's frame and Windows' own parts of it are not).
struct Tree<'a> {
    reads: &'a [Read],
    ours: Vec<Option<usize>>,
}

impl Tree<'_> {
    fn parent(&self, i: usize) -> Option<&Read> {
        self.reads[i].parent.map(|p| &self.reads[p])
    }

    fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.reads.len()).filter(move |&j| self.reads[j].parent == Some(i))
    }

    fn siblings(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let parent = self.reads[i].parent;
        (0..self.reads.len()).filter(move |&j| parent.is_some() && self.reads[j].parent == parent)
    }

    fn ancestors(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.reads[i].parent, move |&p| self.reads[p].parent)
    }

    /// Where axe-windows measures an element against: a tab item's tab, else
    /// the nearest ancestor that scrolls, else its parent.
    fn container(&self, i: usize) -> Option<usize> {
        let r = &self.reads[i];
        if r.is(UIA_TabItemControlTypeId) {
            if let Some(t) = self
                .ancestors(i)
                .find(|&a| self.reads[a].is(UIA_TabControlTypeId))
            {
                return Some(t);
            }
        }
        self.ancestors(i)
            .find(|&a| self.reads[a].has(UIA_ScrollPatternId))
            .or(r.parent)
    }
}

/// The name axe-windows gives each control type (the word a name must not
/// hold).
fn type_word(kind: i32) -> &'static str {
    const WORDS: [(UIA_CONTROLTYPE_ID, &str); 19] = [
        (UIA_ButtonControlTypeId, "Button"),
        (UIA_CheckBoxControlTypeId, "CheckBox"),
        (UIA_ComboBoxControlTypeId, "ComboBox"),
        (UIA_EditControlTypeId, "Edit"),
        (UIA_GroupControlTypeId, "Group"),
        (UIA_ListControlTypeId, "List"),
        (UIA_ListItemControlTypeId, "ListItem"),
        (UIA_MenuControlTypeId, "Menu"),
        (UIA_MenuItemControlTypeId, "MenuItem"),
        (UIA_PaneControlTypeId, "Pane"),
        (UIA_ProgressBarControlTypeId, "ProgressBar"),
        (UIA_RadioButtonControlTypeId, "RadioButton"),
        (UIA_SliderControlTypeId, "Slider"),
        (UIA_SpinnerControlTypeId, "Spinner"),
        (UIA_TabControlTypeId, "Tab"),
        (UIA_TabItemControlTypeId, "TabItem"),
        (UIA_TextControlTypeId, "Text"),
        (UIA_TitleBarControlTypeId, "TitleBar"),
        (UIA_ToolTipControlTypeId, "ToolTip"),
    ];
    WORDS
        .iter()
        .find(|(k, _)| k.0 == kind)
        .map_or("", |(_, w)| w)
}

/// Whether `hay` holds `word` as a word of its own, case aside (a regular
/// expression's `\bword\b`).
fn holds_word(hay: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let (hay, word) = (hay.to_lowercase(), word.to_lowercase());
    let inside = |c: char| c.is_alphanumeric() || c == '_';
    hay.match_indices(&word).any(|(at, w)| {
        let before = hay[..at].chars().next_back();
        let after = hay[at + w.len()..].chars().next();
        !before.is_some_and(inside) && !after.is_some_and(inside)
    })
}

fn private_use(s: &str) -> bool {
    s.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// axe-windows' `CompletelyObscures`: `a` reaches 35 pixels past `b` on
/// every side.
fn obscures(a: &Read, b: &Read) -> bool {
    const M: i32 = 35;
    let ([al, at, ar, ab], [bl, bt, br, bb]) = (a.rect, b.rect);
    a.area() > 0
        && b.area() > 0
        && al <= bl - M
        && at <= bt - M
        && ar >= br + M
        && ab >= bb + M
        && a.area() != b.area() + i64::from(M) * 4
}

/// axe-windows' containment: within `c` (35 pixels either way) on each
/// axis `c` does not scroll along.
fn contained(e: &Read, c: &Read) -> bool {
    const M: i32 = 35;
    let ([el, et, er, eb], [cl, ct, cr, cb]) = (e.rect, c.rect);
    let (across, down) = c.scrollable.unwrap_or((false, false));
    (across || (cl - M <= el && cr + M >= er)) && (down || (ct - M <= et && cb + M >= eb))
}

/// The checks of axe-windows' rules that apply to these control types (see
/// `_dev/research/F1.10-accessibility.md`), on the Gallery's own elements.
fn rules(tree: &Tree, found: &mut Found, at: &str) {
    let reads = tree.reads;
    let error = |found: &mut Found, rule: &str, r: &Read| {
        found.errors.push(format!("{at}: {rule}: {}", r.says()));
    };
    let warn = |found: &mut Found, rule: &str, r: &Read| {
        found.warnings.push(format!("{at}: {rule}: {}", r.says()));
    };
    // Buttons a user is expected to reach with the keyboard.
    let focusable_button = |i: usize| {
        reads[i].is(UIA_ButtonControlTypeId)
            && !tree.parent(i).is_some_and(|p| {
                p.is_any(&[
                    UIA_ComboBoxControlTypeId,
                    UIA_ScrollBarControlTypeId,
                    UIA_SliderControlTypeId,
                    UIA_SpinnerControlTypeId,
                    UIA_SplitButtonControlTypeId,
                    UIA_TitleBarControlTypeId,
                ])
            })
    };
    // The control types whose elements must have a name.
    let name_required = |i: usize| {
        let r = &reads[i];
        (focusable_button(i))
            || (r.is(UIA_GroupControlTypeId) && r.focusable)
            || r.is_any(&[
                UIA_CheckBoxControlTypeId,
                UIA_ComboBoxControlTypeId,
                UIA_EditControlTypeId,
                UIA_ListControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_MenuControlTypeId,
                UIA_MenuItemControlTypeId,
                UIA_ProgressBarControlTypeId,
                UIA_RadioButtonControlTypeId,
                UIA_SliderControlTypeId,
                UIA_SpinnerControlTypeId,
                UIA_TabItemControlTypeId,
                UIA_TextControlTypeId,
                UIA_ToolTipControlTypeId,
            ])
    };
    // Names that may say the control type (Text says what it says).
    let may_say_type = |r: &Read| {
        r.is_any(&[
            UIA_AppBarControlTypeId,
            UIA_CustomControlTypeId,
            UIA_HeaderControlTypeId,
            UIA_MenuBarControlTypeId,
            UIA_SemanticZoomControlTypeId,
            UIA_StatusBarControlTypeId,
            UIA_TitleBarControlTypeId,
            UIA_TextControlTypeId,
        ]) || utf16_len(&r.name) > 50
    };
    let expected_not_focusable = |i: usize| {
        (reads[i].is(UIA_ButtonControlTypeId) && !focusable_button(i))
            || reads[i].is_any(&[
                UIA_HeaderControlTypeId,
                UIA_ScrollBarControlTypeId,
                UIA_SemanticZoomControlTypeId,
            ])
    };
    let expected_focusable = |i: usize| {
        let r = &reads[i];
        let under_combo = r.is(UIA_ListItemControlTypeId)
            && tree
                .parent(i)
                .is_some_and(|p| p.is(UIA_ComboBoxControlTypeId));
        (r.control || r.content.unwrap_or(true))
            && r.valid()
            && !under_combo
            && !expected_not_focusable(i)
            && !r.is_any(&[
                UIA_AppBarControlTypeId,
                UIA_CustomControlTypeId,
                UIA_DataItemControlTypeId,
                UIA_GroupControlTypeId,
                UIA_ImageControlTypeId,
                UIA_HeaderControlTypeId,
                UIA_PaneControlTypeId,
                UIA_SeparatorControlTypeId,
                UIA_StatusBarControlTypeId,
                UIA_TitleBarControlTypeId,
                UIA_ThumbControlTypeId,
                UIA_TextControlTypeId,
                UIA_ToolBarControlTypeId,
                UIA_ToolTipControlTypeId,
                UIA_WindowControlTypeId,
                UIA_DataGridControlTypeId,
                UIA_ListControlTypeId,
                UIA_TableControlTypeId,
                UIA_TreeControlTypeId,
            ])
    };
    // Focusable siblings told apart by name and localized type.
    let distinct = |i: usize| {
        let r = &reads[i];
        r.focusable
            && r.framework != "Win32"
            && (r.control || r.content.unwrap_or(true))
            && !r.is_any(&[
                UIA_DataItemControlTypeId,
                UIA_ImageControlTypeId,
                UIA_PaneControlTypeId,
                UIA_ScrollBarControlTypeId,
                UIA_ThumbControlTypeId,
                UIA_TreeItemControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_HyperlinkControlTypeId,
            ])
            && !r.has(UIA_GridItemPatternId)
            && r.parent.is_some()
            && !r.name.is_empty()
            && !r.localized.is_empty()
            && r.valid()
    };

    for i in 0..reads.len() {
        if tree.ours[i].is_none() {
            continue;
        }
        let r = &reads[i];
        let parent = tree.parent(i);
        let on_screen = !r.offscreen;

        // Bounding rectangle.
        if on_screen && r.rect == [0; 4] {
            error(found, "BoundingRectangleNotNull/NotAllZeros", r);
        }
        let ignorable_text = r.is(UIA_TextControlTypeId)
            && !r.focusable
            && r.name.is_empty()
            && tree.children(i).next().is_none();
        if on_screen && r.rect != [0; 4] && !ignorable_text && !r.valid() {
            error(found, "BoundingRectangleSizeReasonable", r);
        }
        let measured = !r.is(UIA_WindowControlTypeId)
            && !(r.is(UIA_PaneControlTypeId) && r.dialog)
            && on_screen
            && r.valid()
            && parent.is_some_and(Read::valid);
        let container = tree.container(i).map(|c| &reads[c]);
        let covers = container.is_some_and(|c| obscures(r, c));
        if measured && covers {
            error(found, "BoundingRectangleCompletelyObscuresContainer", r);
        }
        if measured && !covers {
            let inside = parent.is_some_and(|p| contained(r, p))
                || container.is_some_and(|c| contained(r, c));
            if !inside {
                warn(found, "BoundingRectangleContainedInParent", r);
            }
        }

        // Patterns.
        let has = |p| r.has(p);
        if r.is(UIA_ButtonControlTypeId) {
            if !(has(UIA_InvokePatternId)
                || has(UIA_TogglePatternId)
                || has(UIA_ExpandCollapsePatternId))
            {
                error(found, "ButtonShouldHavePatterns", r);
            }
            if has(UIA_InvokePatternId) && has(UIA_TogglePatternId) {
                error(found, "ButtonInvokeAndTogglePatterns", r);
            }
            if has(UIA_TogglePatternId) && has(UIA_ExpandCollapsePatternId) {
                error(found, "ButtonToggleAndExpandCollapsePatterns", r);
            }
            if has(UIA_InvokePatternId) && has(UIA_ExpandCollapsePatternId) {
                warn(found, "ButtonInvokeAndExpandCollapsePatterns", r);
            }
        }
        let wants = [
            (UIA_CheckBoxControlTypeId, UIA_TogglePatternId),
            (UIA_ComboBoxControlTypeId, UIA_ExpandCollapsePatternId),
            (UIA_TabControlTypeId, UIA_SelectionPatternId),
            (UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId),
            (UIA_TabItemControlTypeId, UIA_SelectionItemPatternId),
            (UIA_EditControlTypeId, UIA_TextPatternId),
        ];
        for (kind, pattern) in wants {
            if r.is(kind) && !has(pattern) {
                error(found, "ControlShouldSupportPattern", r);
            }
        }
        let in_scroller = parent.is_some_and(|p| {
            p.has(UIA_ScrollPatternId) && p.scrollable.is_some_and(|(a, d)| a || d)
        });
        if in_scroller
            && r.is_any(&[
                UIA_DataItemControlTypeId,
                UIA_ListItemControlTypeId,
                UIA_TreeItemControlTypeId,
            ])
            && !has(UIA_ScrollItemPatternId)
            && !tree
                .children(i)
                .any(|c| reads[c].has(UIA_ScrollItemPatternId))
        {
            error(found, "ControlShouldSupportScrollItemPattern", r);
        }
        if r.is(UIA_TabItemControlTypeId) && has(UIA_InvokePatternId) {
            error(found, "ControlShouldNotSupportInvokePattern", r);
        }
        if r.is(UIA_ComboBoxControlTypeId) && has(UIA_ScrollPatternId) {
            warn(found, "ComboBoxShouldNotSupportScrollPattern", r);
        }
        if r.is(UIA_PaneControlTypeId) && has(UIA_WindowPatternId) {
            warn(found, "ControlShouldNotSupportWindowPattern", r);
        }

        // Selection.
        if let Some((many, required)) = r.selection {
            if r.is_any(&[UIA_SpinnerControlTypeId, UIA_TabControlTypeId]) && many {
                error(found, "SelectionPatternSingleSelection", r);
            }
            if r.is(UIA_TabControlTypeId) && !required {
                error(found, "SelectionPatternSelectionRequired", r);
            }
        }
        if r.is(UIA_TabItemControlTypeId) && r.selected == Some(true) {
            let selected = tree
                .siblings(i)
                .filter(|&j| reads[j].kind == r.kind && reads[j].selected == Some(true))
                .count();
            if selected > 1 {
                error(found, "SelectionItemPatternSingleSelection", r);
            }
        }

        // Range and orientation.
        if let (true, Some((_, min, max, read_only))) =
            (r.is(UIA_ProgressBarControlTypeId), r.range)
        {
            // axe-windows reads the two as whole numbers.
            if max.trunc() <= min.trunc() || !read_only {
                error(found, "ProgressBarRangeValue", r);
            }
        }
        if r.is_any(&[UIA_ScrollBarControlTypeId, UIA_TabControlTypeId]) && r.orientation.is_none()
        {
            error(found, "OrientationPropertyExists", r);
        }

        // Control and content.
        if r.valid() && !r.control {
            error(found, "IsControlElementTrueRequired", r);
        }
        if r.valid()
            && r.is_any(&[UIA_ToolTipControlTypeId, UIA_TextControlTypeId])
            && r.content.is_none()
        {
            error(found, "IsContentElementPropertyExists", r);
        }

        // Names.
        if (r.focusable || r.is(UIA_ProgressBarControlTypeId))
            && r.valid()
            && name_required(i)
            && r.name.is_empty()
        {
            error(found, "NameIsNotEmpty", r);
        }
        if !r.name.is_empty() && r.name.trim().is_empty() {
            error(found, "NameIsNotWhiteSpace", r);
        }
        let named = !r.name.trim().is_empty();
        if named && !may_say_type(r) && holds_word(&r.name, type_word(r.kind)) {
            error(found, "NameExcludesControlType", r);
        }
        if named
            && !may_say_type(r)
            && !r.localized.trim().is_empty()
            && holds_word(&r.name, &r.localized)
        {
            error(found, "NameExcludesLocalizedControlType", r);
        }
        if utf16_len(&r.name) > 512 {
            error(found, "NameReasonableLength", r);
        }
        if private_use(&r.name) {
            error(found, "NameExcludesPrivateUnicodeCharacters", r);
        }
        if r.localized.trim().is_empty() {
            error(found, "LocalizedControlTypeNotEmpty", r);
        }
        if private_use(&r.localized) {
            error(
                found,
                "LocalizedControlTypeExcludesPrivateUnicodeCharacters",
                r,
            );
        }
        if private_use(&r.help) {
            error(found, "HelpTextExcludesPrivateUnicodeCharacters", r);
        }
        if !r.help.is_empty() && r.help == r.name {
            warn(found, "HelpTextNotEqualToName", r);
        }
        if r.focusable && r.valid() && name_required(i) {
            if let Some(p) = parent {
                if p.name == r.name && p.localized == r.localized {
                    error(
                        found,
                        "ParentChildShouldNotHaveSameNameAndLocalizedControlType",
                        r,
                    );
                }
            }
        }
        if distinct(i) {
            let same = tree
                .siblings(i)
                .filter(|&j| {
                    distinct(j) && reads[j].name == r.name && reads[j].localized == r.localized
                })
                .count();
            if same != 1 {
                error(found, "SiblingUniqueAndFocusable", r);
            }
        }

        // The keyboard.
        let item_with_focusable_child =
            r.is(UIA_ListItemControlTypeId) && tree.children(i).any(|c| reads[c].focusable);
        if r.enabled
            && on_screen
            && !item_with_focusable_child
            && expected_focusable(i)
            && !r.focusable
        {
            warn(found, "IsKeyboardFocusableShouldBeTrue", r);
        }
        if expected_not_focusable(i) && r.focusable {
            warn(found, "IsKeyboardFocusableShouldBeFalse", r);
        }
    }
}

// ------------------------------------------------- against the Gallery's word

fn control_type(c: Control) -> UIA_CONTROLTYPE_ID {
    match c {
        Control::Button => UIA_ButtonControlTypeId,
        Control::CheckBox => UIA_CheckBoxControlTypeId,
        Control::ComboBox => UIA_ComboBoxControlTypeId,
        Control::Edit => UIA_EditControlTypeId,
        Control::Group => UIA_GroupControlTypeId,
        Control::List => UIA_ListControlTypeId,
        Control::ListItem => UIA_ListItemControlTypeId,
        Control::Menu => UIA_MenuControlTypeId,
        Control::MenuItem => UIA_MenuItemControlTypeId,
        Control::Pane => UIA_PaneControlTypeId,
        Control::ProgressBar => UIA_ProgressBarControlTypeId,
        Control::RadioButton => UIA_RadioButtonControlTypeId,
        Control::Slider => UIA_SliderControlTypeId,
        Control::Spinner => UIA_SpinnerControlTypeId,
        Control::Tab => UIA_TabControlTypeId,
        Control::TabItem => UIA_TabItemControlTypeId,
        Control::Text => UIA_TextControlTypeId,
        Control::TitleBar => UIA_TitleBarControlTypeId,
        Control::ToolTip => UIA_ToolTipControlTypeId,
    }
}

fn pattern_id(p: Pattern) -> UIA_PATTERN_ID {
    match p {
        Pattern::Invoke => UIA_InvokePatternId,
        Pattern::Toggle => UIA_TogglePatternId,
        Pattern::Value => UIA_ValuePatternId,
        Pattern::RangeValue => UIA_RangeValuePatternId,
        Pattern::Selection => UIA_SelectionPatternId,
        Pattern::SelectionItem => UIA_SelectionItemPatternId,
        Pattern::ExpandCollapse => UIA_ExpandCollapsePatternId,
        Pattern::Scroll => UIA_ScrollPatternId,
        Pattern::ScrollItem => UIA_ScrollItemPatternId,
        Pattern::Text => UIA_TextPatternId,
    }
}

/// Which read element is which of the snapshot's: ours end their runtime
/// id with the tree's id and the node's index and generation.
fn ours(reads: &[Read], s: &Snapshot) -> Vec<Option<usize>> {
    let by_parts: HashMap<(u32, u32), usize> = s
        .elements
        .iter()
        .enumerate()
        .map(|(i, e)| (e.access.node.parts(), i))
        .collect();
    reads
        .iter()
        .map(|r| match r.runtime.as_slice() {
            [.., tree, index, generation] if *tree as u32 == s.tree => {
                by_parts.get(&(*index as u32, *generation as u32)).copied()
            }
            _ => None,
        })
        .collect()
}

/// Each element read against what the Gallery says it is; the tree whole
/// and in the Gallery's order.
fn against(tree: &Tree, s: &Snapshot, origin: (i32, i32), scale: f32, found: &mut Found, at: &str) {
    let reads = tree.reads;
    let mut order = Vec::new();
    for (i, r) in reads.iter().enumerate() {
        let Some(k) = tree.ours[i] else { continue };
        order.push(k);
        let e: &Element = &s.elements[k];
        let a = &e.access;
        let mut wrong = |what: &str, got: String, want: String| {
            if got != want {
                found
                    .errors
                    .push(format!("{at}: {}: {what} is {got}, not {want}", r.says()));
            }
        };
        wrong(
            "the control type",
            r.kind.to_string(),
            control_type(e.control()).0.to_string(),
        );
        wrong("the name", r.name.clone(), a.name.clone());
        wrong("the help text", r.help.clone(), a.description.clone());
        wrong("enabled", r.enabled.to_string(), a.enabled.to_string());
        wrong(
            "off screen",
            r.offscreen.to_string(),
            (!e.shows()).to_string(),
        );
        let mut got: Vec<i32> = r
            .patterns
            .iter()
            .copied()
            .filter(|p| *p != UIA_WindowPatternId.0 && *p != UIA_GridItemPatternId.0)
            .collect();
        let mut want: Vec<i32> = e.patterns().into_iter().map(|p| pattern_id(p).0).collect();
        got.sort_unstable();
        want.sort_unstable();
        wrong("the patterns", format!("{got:?}"), format!("{want:?}"));
        if e.supports(Pattern::Toggle) {
            let on = if a.role == Role::RadioButton {
                a.selected == Some(true)
            } else {
                a.checked == Some(Checked::On)
            };
            let state = match a.checked {
                Some(Checked::Mixed) if a.role != Role::RadioButton => ToggleState_Indeterminate,
                _ if on => ToggleState_On,
                _ => ToggleState_Off,
            };
            wrong(
                "the toggle state",
                format!("{:?}", r.toggle),
                format!("{:?}", Some(state.0)),
            );
        }
        if e.supports(Pattern::SelectionItem) {
            wrong(
                "selected",
                format!("{:?}", r.selected),
                format!("{:?}", Some(a.selected == Some(true))),
            );
        }
        if e.supports(Pattern::ExpandCollapse) {
            let state = if a.expanded == Some(true) {
                ExpandCollapseState_Expanded
            } else {
                ExpandCollapseState_Collapsed
            };
            wrong(
                "the expansion",
                format!("{:?}", r.expanded),
                format!("{:?}", Some(state.0)),
            );
        }
        if let (Some((value, min, max, _)), Some(range)) = (r.range, a.range) {
            wrong(
                "the range",
                format!("{value:.6} {min:.6} {max:.6}"),
                format!("{:.6} {:.6} {:.6}", range.value, range.min, range.max),
            );
        }
        let text = e.text_state().map(|(t, _)| t);
        if let Some((value, _)) = &r.value {
            let want = text
                .clone()
                .unwrap_or_else(|| a.value.clone().unwrap_or_default());
            wrong("the value", value.clone(), want);
        }
        if let Some(got) = &r.text {
            wrong("the text", got.clone(), text.clone().unwrap_or_default());
        }
        if e.shows() {
            let v = e.visible();
            let want = [
                origin.0 as f32 + v.x * scale,
                origin.1 as f32 + v.y * scale,
                origin.0 as f32 + (v.x + v.w) * scale,
                origin.1 as f32 + (v.y + v.h) * scale,
            ];
            let off = r
                .rect
                .iter()
                .zip(want)
                .any(|(got, want)| (*got as f32 - want).abs() > 1.0);
            if off {
                found.errors.push(format!(
                    "{at}: {}: where it is: {:?}, not {want:?}",
                    r.says(),
                    r.rect
                ));
            }
        }
        // Its parent: the element of its own parent, or the window.
        let parent_ok = match e.parent {
            Some(p) => r.parent.and_then(|q| tree.ours[q]) == Some(p),
            None => r.parent == Some(0),
        };
        if !parent_ok {
            found
                .errors
                .push(format!("{at}: {}: under the wrong element", r.says()));
        }
    }
    let all: Vec<usize> = (0..s.elements.len()).collect();
    if order != all {
        found.errors.push(format!(
            "{at}: the elements read are not the Gallery's, in its order ({} read of {})",
            order.len(),
            s.elements.len()
        ));
    }
}

/// F1.10's done-when: every page, in English and Arabic, dark and light,
/// passes axe-windows' checks for these control types, and is what the
/// Gallery says it is.
#[test]
fn the_gallery_reads_right_to_assistive_technology() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut found = Found::default();
    let mut elements = 0;
    for (arabic, theme) in LOOKS {
        for page in Which::ALL {
            let at = look(arabic, theme, page);
            let gallery = open(&ui, arabic, theme, page);
            rest(&ui, &gallery);
            let hwnd = gallery.window().hwnd().unwrap();
            let reads = walk(&ui, hwnd);
            let s = gallery.snapshot().expect("the Gallery's elements");
            assert!(!s.elements.is_empty(), "{at}: no elements");
            elements += s.elements.len();
            let tree = Tree {
                reads: &reads,
                ours: ours(&reads, &s),
            };
            rules(&tree, &mut found, &at);
            let mut origin = POINT::default();
            // SAFETY: a point of the live window's client area.
            let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
            let scale = gallery.window().scale();
            against(&tree, &s, (origin.x, origin.y), scale, &mut found, &at);
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    let mut warnings = found.warnings.clone();
    warnings.sort();
    warnings.dedup();
    eprintln!(
        "{elements} elements read; {} warnings:\n{}",
        warnings.len(),
        warnings.join("\n")
    );
    assert!(
        found.errors.is_empty(),
        "{} errors:\n{}",
        found.errors.len(),
        found.errors.join("\n")
    );
}

// ---------------------------------------------------------------- contrast

/// A reading of a window for the contrast check.
fn reading(i: &common::Image) -> Reading<'_> {
    Reading {
        width: i.width as usize,
        bgra: &i.bgra,
    }
}

/// The window's client area once what was just painted is on show.
fn capture(ui: &Rc<Ui>, hwnd: HWND) -> common::Image {
    ui.run_until(|| false, Duration::from_millis(150)).unwrap();
    common::capture(hwnd, true).unwrap()
}

fn hex(c: Color) -> String {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(c.r), byte(c.g), byte(c.b))
}

/// `02` §11: every text the Gallery shows is at least 4.5:1 against what is
/// under it, on every page, in English and Arabic, dark and light.
#[test]
fn the_gallery_text_has_contrast() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut low = Vec::new();
    let mut unsure = Vec::new();
    let mut measured = 0;
    let mut inactive_text = 0;
    for (arabic, theme) in LOOKS {
        for page in Which::ALL {
            let at = look(arabic, theme, page);
            let gallery = open(&ui, arabic, theme, page);
            rest(&ui, &gallery);
            // The glass page's pattern slides until a card stops it.
            if gallery.glass_playing() == Some(true) {
                let r = gallery.cards()[0];
                gallery.click(r.x + r.w / 2.0, r.y + r.h / 2.0).unwrap();
                rest(&ui, &gallery);
            }
            let hwnd = gallery.window().hwnd().unwrap();
            let paint = |ink: Ink| {
                let colours = contrast::ink(ink);
                ui.surfaces().redraw_all().unwrap();
                rest(&ui, &gallery);
                colours
            };
            let scale = gallery.window().scale();
            let inactive = gallery.inactive();
            // What moves without end (a spinner) holds still while the
            // window is read: only the text changes between the readings.
            ui.compositor().SetGlobalPlaybackRate(0.0).unwrap();
            let shown = capture(&ui, hwnd);
            paint(Ink::Hidden);
            let hidden = capture(&ui, hwnd);
            paint(Ink::Probe);
            let probed = capture(&ui, hwnd);
            let colours = paint(Ink::Shown);
            let again = capture(&ui, hwnd);
            ui.compositor().SetGlobalPlaybackRate(1.0).unwrap();
            assert!(colours.len() <= contrast::MOST, "{at}: {colours:?}");
            let pieces = contrast::measure(&Readings {
                shown: reading(&shown),
                hidden: reading(&hidden),
                probed: reading(&probed),
                again: reading(&again),
                colours: &colours,
            });
            assert!(!pieces.is_empty(), "{at}: no text found");
            measured += pieces.len();
            let disabled = TEXT_TERTIARY.get(theme);
            // In an inactive component (a disabled control, or the picture
            // of one), a pixel's slack on each side.
            let in_inactive = |p: &contrast::Piece| {
                inactive.iter().any(|r| {
                    let (x, y) = (r.x * scale - 1.0, r.y * scale - 1.0);
                    let (right, bottom) = ((r.x + r.w) * scale + 1.0, (r.y + r.h) * scale + 1.0);
                    p.x as f32 >= x
                        && p.y as f32 >= y
                        && (p.x + p.w) as f32 <= right
                        && (p.y + p.h) as f32 <= bottom
                })
            };
            for p in pieces {
                if in_inactive(&p) {
                    inactive_text += 1;
                    continue;
                }
                let what = format!(
                    "{at}: {} at {},{} ({}×{} px): {:.2}:1",
                    hex(p.colour),
                    p.x,
                    p.y,
                    p.w,
                    p.h,
                    p.ratio
                );
                if p.fit > 0.1 {
                    unsure.push(format!("{what}, fit {:.3}", p.fit));
                } else if p.colour != disabled && p.ratio < 4.5 {
                    low.push(what);
                }
            }
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    eprintln!(
        "{measured} pieces of text measured ({inactive_text} in an inactive component); {} not matched to a colour:\n{}",
        unsure.len(),
        unsure.join("\n")
    );
    assert!(
        low.is_empty(),
        "{} pieces of text under 4.5:1:\n{}",
        low.len(),
        low.join("\n")
    );
}

#[test]
fn words_are_found_as_words() {
    assert!(holds_word("Save button", "Button"));
    assert!(holds_word("ZOOM tab", "tab"));
    assert!(!holds_word("Playlist", "List"));
    assert!(!holds_word("Tablet", "Tab"));
    assert!(holds_word("زر الحفظ", "زر"));
    assert!(!holds_word("", "Button"));
}

#[test]
fn obscuring_needs_35_pixels_each_side() {
    let at = |rect| Read {
        rect,
        ..Read::default()
    };
    let parent = at([100, 100, 200, 200]);
    assert!(obscures(&at([60, 60, 240, 240]), &parent));
    assert!(!obscures(&at([70, 60, 240, 240]), &parent));
    assert!(contained(&at([70, 70, 230, 230]), &parent));
    assert!(!contained(&at([60, 100, 150, 150]), &parent));
}

// ---------------------------------------------------------------- popups

/// The shown windows of `owner`'s popups that take the pointer (a menu's;
/// not a tooltip's, nor the room for their shadows), top first.
fn popups_of(owner: HWND) -> Vec<HWND> {
    let mut out = Vec::new();
    // SAFETY: plain queries; a window that goes while it is walked ends
    // the walk.
    unsafe {
        let mut h = GetTopWindow(None).ok();
        while let Some(w) = h {
            let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            if GetWindow(w, GW_OWNER).ok() == Some(owner)
                && IsWindowVisible(w).as_bool()
                && ex & WS_EX_TRANSPARENT.0 == 0
            {
                out.push(w);
            }
            h = GetWindow(w, GW_HWNDNEXT).ok();
        }
    }
    out
}

/// F1.11: an open menu is a window of its own, which UI Automation reads
/// as a root of its own where it shows, as Windows' menus; its window's
/// tree leaves it out. Its window going inactive closes it.
#[test]
fn an_open_menu_is_a_window_of_its_own() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    // Its menu shows at a screen's edge: not under the laptop's pointer.
    let _pointer = common::Pointer::away();
    let g = open(&ui, false, Theme::Dark, Which::Lists);
    rest(&ui, &g);
    let hwnd = g.window().hwnd().unwrap();
    let send = |active: usize| {
        // SAFETY: a message to this thread's window, handled before the
        // call returns.
        unsafe { SendMessageW(hwnd, WM_ACTIVATE, Some(WPARAM(active)), Some(LPARAM(0))) };
    };
    send(1);
    let (_, more) = g
        .access()
        .into_iter()
        .find(|(a, _)| a.name == "More")
        .expect("the menu's button");
    g.click(more.x + more.w / 2.0, more.y + more.h / 2.0)
        .unwrap();
    rest(&ui, &g);
    let menus = popups_of(hwnd);
    assert_eq!(menus.len(), 1, "one menu: {menus:?}");
    let reads = walk(&ui, menus[0]);
    let item = reads
        .iter()
        .find(|r| r.name == "Show the overlay")
        .expect("its items under its window");
    assert_eq!(item.kind, UIA_MenuItemControlTypeId.0);
    let mut frame = RECT::default();
    // SAFETY: a plain query of a live window.
    unsafe { GetWindowRect(menus[0], &mut frame).unwrap() };
    let [l, t, r, b] = item.rect;
    assert!(
        l >= frame.left && t >= frame.top && r <= frame.right && b <= frame.bottom,
        "{:?} in {frame:?}",
        item.rect
    );
    // UI Automation puts an owned window under its owner: the items are
    // there once, under the menu's window; the window's own elements
    // leave them out.
    let window = walk(&ui, hwnd);
    let under: Vec<&Read> = window
        .iter()
        .filter(|r| r.name == "Show the overlay")
        .collect();
    assert_eq!(under.len(), 1, "once");
    let mut up = under[0].parent;
    let mut above = Vec::new();
    while let Some(i) = up {
        above.push(window[i].runtime.clone());
        up = window[i].parent;
    }
    assert!(above.contains(&reads[0].runtime), "under the menu's window");
    send(0);
    rest(&ui, &g);
    assert!(
        g.access().iter().all(|(a, _)| a.name != "Show the overlay"),
        "closed"
    );
    assert!(popups_of(hwnd).is_empty(), "its window hidden");
}

/// A client in a program of its own, as a screen reader is: for each line
/// it is given it finds all of a window's elements, says how many, and
/// keeps them until the next.
struct Client {
    program: std::process::Child,
    said: std::sync::mpsc::Receiver<String>,
}

impl Client {
    fn new() -> Self {
        let mut program = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "a_client_of_its_own"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let out = std::io::BufReader::new(program.stdout.take().unwrap());
        let (tx, said) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(std::io::Result::ok) {
                if let Some(n) = line.strip_prefix("found ") {
                    let _ = tx.send(n.to_owned());
                }
            }
        });
        Self { program, said }
    }

    fn count(&mut self, ui: &Ui, hwnd: HWND) -> usize {
        let to = self.program.stdin.as_mut().unwrap();
        writeln!(to, "{}", hwnd.0 as isize).unwrap();
        let found = std::cell::RefCell::new(None);
        let came = || {
            let said = self.said.try_recv().ok();
            let is = said.is_some();
            found.replace(said);
            is
        };
        ui.run_until(came, Duration::from_secs(60)).unwrap();
        let found = found.take().expect("the client answers");
        found.parse().unwrap()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        drop(self.program.stdin.take());
        let _ = self.program.wait();
    }
}

/// The program of [`Client`]; run by hand it reads its lines from the
/// console.
#[test]
#[ignore = "started by the tests that need it"]
fn a_client_of_its_own() {
    // SAFETY: COM on this thread, used here alone; windows are asked for by
    // the numbers given, and one that is gone is an error.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let every = uia.CreateTrueCondition().unwrap();
        let mut kept: Vec<IUIAutomationElement> = Vec::new();
        for line in std::io::stdin().lines() {
            let hwnd = HWND(line.unwrap().trim().parse::<isize>().unwrap() as *mut _);
            let root = uia.ElementFromHandle(hwnd).unwrap();
            let all = root.FindAll(TreeScope_Descendants, &every).unwrap();
            kept.clear();
            for i in 0..all.Length().unwrap() {
                let e = all.GetElement(i).unwrap();
                let _ = e.CurrentName();
                kept.push(e);
            }
            println!("found {}", kept.len());
        }
    }
}

/// A page made again (in another language, say) has other elements, and a
/// menu's go with its window: UI Automation lets go of what a client read of
/// them, also while the client keeps its side. Each is a kilobyte or more,
/// and some clients keep theirs as long as they run.
#[test]
fn elements_that_went_are_let_go_of() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let _pointer = common::Pointer::away();
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta access test",
            size: (640.0, 480.0),
            position: Some(common::offscreen()),
            quiet: true,
            title_bar: None,
            ..WindowOptions::default()
        },
    )
    .unwrap();
    const BUTTONS: usize = 60;
    let build: Build = Rc::new(|b| {
        let cx = Rc::clone(b.cx());
        let page = b.page();
        let column = b.tree().add(Kind::Stack(Stack::column()), Props::default());
        b.tree().append(page, column);
        for i in 0..BUTTONS {
            let button = Button::new(&cx, b.tree(), &format!("Button {i}"), Variant::Secondary)?;
            b.tree().append(column, button.node());
            b.live(button);
        }
        Ok(())
    });
    let words = Words::default;
    let view = View::new(&ui, &window, Theme::Dark, Direction::Ltr, words(), build).unwrap();
    let hwnd = window.hwnd().unwrap();
    let settle = || ui.run_until(|| false, Duration::from_millis(60)).unwrap();
    let mut client = Client::new();
    let held = vanta_ui::access::held;
    for n in 0..4 {
        let read = client.count(&ui, hwnd);
        assert!(read > BUTTONS, "{read} read");
        assert!(held() >= BUTTONS, "{} held of {read}", held());
        view.restyle(Theme::Dark, Direction::Ltr, words()).unwrap();
        settle();
        assert_eq!(held(), 0, "of {read}, made again {n} times");
    }
    client.count(&ui, hwnd);
    // Closed before the window could tell anyone that they went.
    view.restyle(Theme::Dark, Direction::Ltr, words()).unwrap();
    window.close();
    settle();
    assert_eq!(held(), 0, "the window has gone");
    drop(view);

    // A menu's, in its own window.
    let g = open(&ui, false, Theme::Dark, Which::Lists);
    rest(&ui, &g);
    let hwnd = g.window().hwnd().unwrap();
    // SAFETY: a message to this thread's window, handled before the call
    // returns.
    let send = |on: usize| unsafe {
        SendMessageW(hwnd, WM_ACTIVATE, Some(WPARAM(on)), Some(LPARAM(0)));
    };
    for _ in 0..4 {
        send(1);
        let of = g.access();
        let (_, more) = of.iter().find(|(a, _)| a.name == "More").unwrap();
        g.click(more.x + more.w / 2.0, more.y + more.h / 2.0)
            .unwrap();
        rest(&ui, &g);
        let menu = popups_of(hwnd);
        assert_eq!(menu.len(), 1, "one menu: {menu:?}");
        client.count(&ui, menu[0]);
        assert!(held() > 6, "{} read", held());
        send(0);
        rest(&ui, &g);
        settle();
        // What has the focus, and the button.
        assert!(held() <= 3, "{} held", held());
    }
}

/// The Settings page's pictures (`07` P0's rows with a conflict's note),
/// dark and light, English and Arabic: `VANTA_SHOTS=<folder> cargo test
/// -p vanta --test ui_access settings_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn settings_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    for (arabic, theme) in LOOKS {
        let gallery = open(&ui, arabic, theme, Which::Settings);
        rest(&ui, &gallery);
        let image = common::capture(gallery.window().hwnd().unwrap(), false).unwrap();
        let look = format!(
            "{}-{}",
            if arabic { "ar" } else { "en" },
            if theme == Theme::Dark {
                "dark"
            } else {
                "light"
            }
        );
        std::fs::write(format!("{dir}/settings-{look}.bmp"), image.bmp()).unwrap();
        gallery.window().close();
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
}
