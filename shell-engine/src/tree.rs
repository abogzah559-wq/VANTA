//! The taskbar's XAML tree as Windows reports it, and the styling of its
//! elements by the rules: every new element is remembered, queued and
//! styled a moment later on its own XAML thread.
use crate::rules::{parse_rules, type_matches, Part, Rule};
use crate::util::{log, reg_set_text, tree_log, wide};
use crate::values::{make_value, property_info, Source};
use crate::xaml::{
    text, IVisualTreeService, IVisualTreeServiceCallback2, IVisualTreeServiceCallback2_Impl,
    IVisualTreeServiceCallback_Impl, IXamlDiagnostics, ParentChildRelation, VisualElement,
};
use std::sync::Mutex;
use windows::core::{implement, Interface, HRESULT, PCWSTR};
use windows::Win32::Foundation::S_OK;
use windows::Win32::System::Threading::CreateEventW;

/// A property a rule set on an element, and what Windows itself had put
/// there before (its type and text), if it had: taking the rule away gives
/// that back, where clearing the property would lose it.
#[derive(Clone)]
pub(crate) struct Applied {
    handle: u64,
    index: u32,
    before: Option<(String, String)>,
    /// The object Windows itself had put there (a brush…), kept alive to
    /// be put back.
    before_object: Option<windows::core::IInspectable>,
}

/// Whether a value of this type reads back from its text as it was: a
/// number or a switch. (A brush or another object shows as a handle.)
fn is_plain(value_type: &str) -> bool {
    matches!(
        value_type.rsplit('.').next().unwrap_or(value_type),
        "Double" | "Single" | "Int32" | "Boolean"
    )
}

/// One XAML thread of Explorer, as the engine knows it.
pub(crate) struct Engine {
    pub(crate) vts: IVisualTreeService,
    diag: Option<IXamlDiagnostics>,
    /// The roots Windows reported (the tree's tops, one per XAML island).
    roots: Vec<u64>,
    /// Every element so far: its type, name and parent (for rules).
    nodes: std::collections::HashMap<u64, Node>,
    /// What the rules set, to undo again.
    applied: Vec<Applied>,
    /// New elements waiting to be styled, and whether a run is asked for.
    queue: Vec<u64>,
    queued: bool,
    /// Clear what the rules set before the next run (they changed).
    reset: bool,
    /// The engine's own window on this XAML thread, when the thread's
    /// dispatcher isn't one the engine can use (File Explorer's newer
    /// XAML): a message to it runs the styling there. 0: none.
    post: isize,
}

/// The message that asks [`post_window`]'s window to style an engine's
/// queued elements (its index in `wparam`).
const STYLE_MESSAGE: u32 = 0x8000 + 7;

/// A window of the engine's own on the calling thread, seen by nobody,
/// through which styling is run on that thread. 0 if it can't be made.
pub(crate) fn post_window() -> isize {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, RegisterClassW, HWND_MESSAGE, WINDOW_EX_STYLE,
        WINDOW_STYLE, WNDCLASSW,
    };
    unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == STYLE_MESSAGE {
            style_now(w.0);
            return LRESULT(0);
        }
        // SAFETY: every other message goes to Windows' own handling.
        unsafe { DefWindowProcW(h, msg, w, l) }
    }
    let class = wide("VantaShellPost");
    // SAFETY: a class of our own (registering it again just fails) and a
    // message-only window of it on this thread; the names are alive for
    // the calls.
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .map_or(0, |h| h.0 as isize)
    }
}

/// The XAML thread's own dispatcher, when it is the kind the engine can
/// hand work to.
fn core_dispatcher(diag: Option<&IXamlDiagnostics>) -> Option<windows::UI::Core::CoreDispatcher> {
    let mut p = std::ptr::null_mut();
    // SAFETY: an out pointer; the result is owned (wrapped below).
    let hr = unsafe { diag?.GetDispatcher(&mut p) };
    if hr.is_err() || p.is_null() {
        return None;
    }
    // SAFETY: an owned interface pointer from the call above.
    let insp = unsafe { windows::core::IInspectable::from_raw(p) };
    insp.cast().ok()
}

impl Engine {
    /// Called on the XAML thread the engine is for.
    pub(crate) fn new(vts: IVisualTreeService, diag: Option<IXamlDiagnostics>) -> Self {
        let post = if core_dispatcher(diag.as_ref()).is_some() {
            0
        } else {
            post_window()
        };
        Self {
            post,
            vts,
            diag,
            roots: Vec::new(),
            nodes: std::collections::HashMap::new(),
            applied: Vec::new(),
            queue: Vec::new(),
            queued: false,
            reset: false,
        }
    }
}

// SAFETY: the diagnostics interface is free-threaded (it is built for
// tools in other processes); every use is behind the mutex.
unsafe impl Send for Engine {}

/// One per XAML thread in Explorer: each gets its own site, and the
/// taskbar lives on one of them.
pub(crate) static ENGINES: Mutex<Vec<Engine>> = Mutex::new(Vec::new());
/// The thread that answers VANTA runs (one for every XAML thread).
pub(crate) static STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Lets VANTA see that the taskbar was found (a named event kept open
/// for the life of Explorer).
fn mark_found() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let name = wide(crate::FOUND_EVENT);
    // SAFETY: a named event of our own, never closed on purpose.
    let _ = unsafe { CreateEventW(None, true, true, PCWSTR(name.as_ptr())) };
}

/// Whether the tree is being written out (`vanta-tree.on`, or the
/// variable). Looked up again at most every two seconds: Explorer adds
/// elements by the thousand, and each one must not cost a look at the disk.
fn dumping() -> bool {
    static SEEN: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match *seen {
        Some((at, on)) if at.elapsed() < std::time::Duration::from_secs(2) => on,
        _ => {
            let on = std::env::var_os("VANTA_SHELL_TREE").is_some()
                || crate::util::notes_dir().join("vanta-tree.on").exists();
            *seen = Some((std::time::Instant::now(), on));
            on
        }
    }
}

/// The elements in `queue` and everything above each of them: all a rule
/// looks at to decide whether it matches. Copied out for a styling run in
/// place of the whole tree.
fn with_ancestors(
    nodes: &std::collections::HashMap<u64, Node>,
    queue: &[u64],
) -> std::collections::HashMap<u64, Node> {
    let mut out = std::collections::HashMap::new();
    for &handle in queue {
        let mut at = handle;
        for _ in 0..512 {
            if at == 0 || out.contains_key(&at) {
                break;
            }
            let Some(node) = nodes.get(&at) else { break };
            out.insert(at, node.clone());
            at = node.parent;
        }
    }
    out
}

#[derive(Clone)]
struct Node {
    ty: String,
    name: String,
    parent: u64,
    depth: u32,
}

/// The rules, read again when VANTA asks.
pub(crate) static RULES: Mutex<Vec<Rule>> = Mutex::new(Vec::new());

/// The rules that have set something since they were read (by their
/// lines), and when that list or the rules last changed.
static MATCHED: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);
static CHANGED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// How long the tree is given to settle before the rules that matched
/// nothing are reported.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Reads `HKCU\Software\VANTA\Shell\Rules` (every rule VANTA wants, one
/// per line) and starts the count of what they match over.
pub(crate) fn load_rules() {
    crate::util::log_again();
    let rules = parse_rules(&crate::util::rules_text());
    *RULES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = rules;
    *MATCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    *CHANGED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
}

/// A rule set a property on an element.
fn note_match(rule: &Rule) {
    let new = MATCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_with(Default::default)
        .insert(rule.line.clone());
    if new {
        *CHANGED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::time::Instant::now());
    }
}

/// The lines of `rules` that are not in `matched`, one per line.
pub(crate) fn unmatched_lines(
    rules: &[Rule],
    matched: &std::collections::HashSet<String>,
) -> String {
    let mut out: Vec<&str> = Vec::new();
    for r in rules {
        if !matched.contains(&r.line) && !out.contains(&r.line.as_str()) {
            out.push(&r.line);
        }
    }
    out.join("\n")
}

/// Once the tree has settled: tells VANTA which rules matched no element
/// (`Unmatched`, one per line), so an option that does nothing on this
/// build of Windows is shown as such instead of looking on. Called a few
/// times a second.
pub(crate) fn report_unmatched() {
    {
        let mut changed = CHANGED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match *changed {
            Some(t) if t.elapsed() >= SETTLE => *changed = None,
            _ => return,
        }
    }
    let rules = RULES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let matched = MATCHED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_default();
    let lines = unmatched_lines(&rules, &matched);
    if !lines.is_empty() {
        log(&format!("styler: matched nothing:\n{lines}"));
    }
    // Only Explorer can write to VANTA's key.
    if crate::util::home() == crate::util::Home::Explorer {
        reg_set_text("Unmatched", &lines);
    }
}

fn part_matches(vts: &IVisualTreeService, handle: u64, node: &Node, part: &Part) -> bool {
    if !type_matches(&node.ty, &part.ty) {
        return false;
    }
    if !part.name.is_empty() && node.name != part.name {
        return false;
    }
    match &part.filter {
        None => true,
        Some((k, v)) => property_info(vts, handle, k).is_some_and(|(_, _, now, _)| now == *v),
    }
}

fn rule_matches(
    vts: &IVisualTreeService,
    nodes: &std::collections::HashMap<u64, Node>,
    handle: u64,
    rule: &Rule,
) -> bool {
    let Some(node) = nodes.get(&handle) else {
        return false;
    };
    let Some((last, before)) = rule.chain.split_last() else {
        return false;
    };
    if !part_matches(vts, handle, node, last) {
        return false;
    }
    // The earlier parts, from the nearest up, along the ancestors.
    let mut want = before.iter().rev();
    let mut next = want.next();
    let mut at = node.parent;
    let mut steps = 0;
    // Whether the part being looked for must be the very next one up.
    let mut very_next = last.direct;
    while let Some(p) = next {
        if at == 0 || steps > 200 {
            return false;
        }
        let Some(n) = nodes.get(&at) else {
            return false;
        };
        if part_matches(vts, at, n, p) {
            very_next = p.direct;
            next = want.next();
        } else if very_next {
            return false;
        }
        at = n.parent;
        steps += 1;
    }
    true
}

/// The XAML element behind a handle.
fn element_of(diag: &IXamlDiagnostics, handle: u64) -> Option<crate::hover::Element> {
    let mut p = std::ptr::null_mut();
    // SAFETY: an out pointer; the result is owned (wrapped below).
    let hr = unsafe { diag.GetIInspectableFromHandle(handle, &mut p) };
    if hr.is_err() || p.is_null() {
        return None;
    }
    // SAFETY: an owned interface pointer from the call above.
    let insp = unsafe { windows::core::IInspectable::from_raw(p) };
    crate::hover::Element::of(&insp)
}

/// `… | HoverScale=1.25`: the element grows while the pointer is over the
/// ancestor the rule's first part names (or over itself, when the rule has
/// one part).
fn hover_rule(
    diag: Option<&IXamlDiagnostics>,
    nodes: &std::collections::HashMap<u64, Node>,
    handle: u64,
    rule: &Rule,
) -> bool {
    let Some(diag) = diag else {
        return false;
    };
    let Ok(scale) = rule.value.parse::<f32>() else {
        return false;
    };
    let mut source = handle;
    if rule.chain.len() > 1 {
        let first = &rule.chain[0];
        let mut at = nodes.get(&handle).map_or(0, |n| n.parent);
        let mut found = None;
        for _ in 0..200 {
            let Some(n) = nodes.get(&at) else { break };
            if type_matches(&n.ty, &first.ty) && (first.name.is_empty() || n.name == first.name) {
                found = Some(at);
                break;
            }
            at = n.parent;
        }
        let Some(found) = found else {
            return false;
        };
        source = found;
    }
    let (Some(source), Some(target)) = (element_of(diag, source), element_of(diag, handle)) else {
        return false;
    };
    crate::hover::add(handle, &source, &target, scale.clamp(1.0, 1.6))
}

/// Applies every matching rule to one element; returns what was set.
fn style_element(
    vts: &IVisualTreeService,
    diag: Option<&IXamlDiagnostics>,
    nodes: &std::collections::HashMap<u64, Node>,
    rules: &[Rule],
    handle: u64,
) -> Vec<Applied> {
    let mut set = Vec::new();
    for rule in rules {
        if !rule_matches(vts, nodes, handle, rule) {
            continue;
        }
        // Not a property of XAML's: the engine's own growing under the
        // pointer.
        if rule.prop == "HoverScale" {
            if hover_rule(diag, nodes, handle, rule) {
                log(&format!(
                    "styler: HoverScale set on {}#{}",
                    nodes[&handle].ty, nodes[&handle].name
                ));
                note_match(rule);
            }
            continue;
        }
        let Some((index, value_type, now, source)) = property_info(vts, handle, &rule.prop) else {
            log(&format!("styler: no property {} here", rule.prop));
            continue;
        };
        let Some(v) = make_value(vts, diag, &value_type, &rule.value) else {
            continue;
        };
        // Glass takes the place of a material of Windows' own: what that
        // was is said once, to compare the two when they differ on screen.
        if let (Source::LocalObject(object), true) =
            (source, crate::values::compound(&rule.value).is_some())
        {
            log(&format!(
                "styler: {} was ({})",
                rule.prop,
                crate::values::describe_brush(vts, object)
            ));
        }
        // What Windows had put there itself, if it is an object: held
        // before the rule's value takes its place.
        let before_object = match (source, diag) {
            (Source::LocalObject(object), Some(diag)) => {
                let mut p = std::ptr::null_mut();
                // SAFETY: an out pointer; the result is owned (wrapped
                // below).
                let hr = unsafe { diag.GetIInspectableFromHandle(object, &mut p) };
                (hr.is_ok() && !p.is_null())
                    // SAFETY: an owned interface pointer from the call.
                    .then(|| unsafe { windows::core::IInspectable::from_raw(p) })
            }
            _ => None,
        };
        // SAFETY: handles from this service.
        let hr = unsafe { vts.SetProperty(handle, v, index) };
        if hr.is_ok() {
            log(&format!(
                "styler: {} ({value_type}) set on {}#{}",
                rule.prop, nodes[&handle].ty, nodes[&handle].name
            ));
            set.push(Applied {
                handle,
                index,
                before: (source == Source::LocalPlain && is_plain(&value_type))
                    .then(|| (value_type.clone(), now)),
                before_object: before_object.clone(),
            });
            note_match(rule);
        } else {
            log(&format!("styler: set {} failed 0x{:08x}", rule.prop, hr.0));
        }
    }
    set
}

/// Styles the queued elements of engine `idx` on its XAML thread, through
/// that thread's own dispatcher (after the tree change has finished).
fn schedule_styling(idx: usize) {
    let (post, diag) = {
        let guard = ENGINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(e) = guard.get(idx) else {
            return;
        };
        (e.post, e.diag.clone())
    };
    if post != 0 {
        use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
        // SAFETY: the engine's own window on that thread; if it is gone
        // the message goes nowhere.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(HWND(post as *mut std::ffi::c_void)),
                STYLE_MESSAGE,
                WPARAM(idx),
                LPARAM(0),
            )
        };
        return;
    }
    let Some(dispatcher) = core_dispatcher(diag.as_ref()) else {
        return;
    };
    let handler = windows::UI::Core::DispatchedHandler::new(move || {
        style_now(idx);
        Ok(())
    });
    let _ = dispatcher.RunAsync(windows::UI::Core::CoreDispatcherPriority::Low, &handler);
}

/// Styles the queued elements of engine `idx`: called on its XAML thread.
fn style_now(idx: usize) {
    {
        let _ = std::panic::catch_unwind(|| {
            let rules = RULES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let growing = crate::hover::handles();
            let (vts, diag, nodes, queue, cleared, reset, alive) = {
                let mut guard = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(e) = guard.get_mut(idx) else { return };
                e.queued = false;
                let reset = std::mem::take(&mut e.reset);
                let cleared = if reset {
                    std::mem::take(&mut e.applied)
                } else {
                    Vec::new()
                };
                let queue = std::mem::take(&mut e.queue);
                // Only what the rules will look at leaves the lock: the
                // queued elements and what is above them, not the tree.
                let nodes = with_ancestors(&e.nodes, &queue);
                let alive: std::collections::HashSet<u64> = growing
                    .into_iter()
                    .filter(|h| e.nodes.contains_key(h))
                    .collect();
                (
                    e.vts.clone(),
                    e.diag.clone(),
                    nodes,
                    queue,
                    cleared,
                    reset,
                    alive,
                )
            };
            if reset {
                crate::hover::clear();
            } else {
                crate::hover::prune(|h| alive.contains(&h));
            }
            for a in cleared {
                let before = match (&a.before_object, diag.as_ref()) {
                    (Some(object), Some(diag)) => {
                        let mut h = 0u64;
                        // SAFETY: a live object and an out value.
                        let hr = unsafe { diag.GetHandleFromIInspectable(object.as_raw(), &mut h) };
                        (hr.is_ok() && h != 0).then_some(h)
                    }
                    _ => a
                        .before
                        .as_ref()
                        .and_then(|(ty, text)| make_value(&vts, diag.as_ref(), ty, text)),
                };
                // SAFETY: a handle and index set before.
                unsafe {
                    match before {
                        Some(v) => {
                            if vts.SetProperty(a.handle, v, a.index).is_err() {
                                let _ = vts.ClearProperty(a.handle, a.index);
                            }
                        }
                        None => {
                            let _ = vts.ClearProperty(a.handle, a.index);
                        }
                    }
                }
            }
            let mut set = Vec::new();
            for h in queue {
                if nodes.contains_key(&h) {
                    set.extend(style_element(&vts, diag.as_ref(), &nodes, &rules, h));
                }
            }
            if let Some(e) = ENGINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_mut(idx)
            {
                // What was there before the first rule is what is kept: a
                // second styling of the same element sees the rule's value.
                for a in set {
                    if !e
                        .applied
                        .iter()
                        .any(|b| b.handle == a.handle && b.index == a.index)
                    {
                        e.applied.push(a);
                    }
                }
            }
        });
    }
}

/// Clears everything set by rules and applies the current rules again
/// to every element: on each XAML thread, through its dispatcher.
pub(crate) fn restyle_all() {
    load_rules();
    let count = {
        let mut guard = ENGINES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for e in guard.iter_mut() {
            e.reset = true;
            e.queue = e.nodes.keys().copied().collect();
            e.queued = true;
        }
        guard.len()
    };
    for i in 0..count {
        schedule_styling(i);
    }
}

/// What Windows tells of every change in a XAML thread's tree.
#[implement(IVisualTreeServiceCallback2)]
pub(crate) struct Watcher {
    /// Which engine (XAML thread) this watcher reports for.
    pub(crate) idx: usize,
}

impl IVisualTreeServiceCallback2_Impl for Watcher_Impl {
    unsafe fn OnElementStateChanged(&self, _: u64, _: i32, _: PCWSTR) -> HRESULT {
        S_OK
    }
}

impl IVisualTreeServiceCallback_Impl for Watcher_Impl {
    unsafe fn OnVisualTreeChange(
        &self,
        _relation: ParentChildRelation,
        element: VisualElement,
        mutation: i32,
    ) -> HRESULT {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // The rules: remember the element, style it if one matches.
            let mut schedule = false;
            {
                let mut guard = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(e) = guard.get_mut(self.idx) {
                    if mutation == 0 {
                        let depth = e.nodes.get(&_relation.parent).map_or(0, |p| p.depth + 1);
                        let ty = text(element.type_name);
                        let nm = text(element.name);
                        if dumping() {
                            tree_log(&format!("{}{ty}#{nm}", "  ".repeat(depth as usize)));
                        }
                        e.nodes.insert(
                            element.handle,
                            Node {
                                ty,
                                name: nm,
                                parent: _relation.parent,
                                depth,
                            },
                        );
                        // Styled a moment later on this thread, never
                        // inside the tree's own change.
                        let has_rules = !RULES
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .is_empty();
                        if has_rules {
                            e.queue.push(element.handle);
                            if !e.queued {
                                e.queued = true;
                                schedule = true;
                            }
                        }
                    } else {
                        // Windows reports only the top of a subtree that
                        // goes: everything under it goes too (a handle
                        // left behind would point at a freed element).
                        let gone = element.handle;
                        let mut dead: std::collections::HashSet<u64> =
                            std::iter::once(gone).collect();
                        for &h in e.nodes.keys() {
                            let mut at = h;
                            for _ in 0..256 {
                                let Some(n) = e.nodes.get(&at) else { break };
                                if n.parent == gone {
                                    dead.insert(h);
                                    break;
                                }
                                if n.parent == 0 {
                                    break;
                                }
                                at = n.parent;
                            }
                        }
                        e.nodes.retain(|h, _| !dead.contains(h));
                        e.applied.retain(|a| !dead.contains(&a.handle));
                        e.queue.retain(|h| !dead.contains(h));
                    }
                }
            }
            if schedule {
                schedule_styling(self.idx);
            }
            if mutation == 0 && _relation.parent == 0 {
                let mut guard = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(e) = guard.get_mut(self.idx) {
                    if !e.roots.contains(&element.handle) {
                        e.roots.push(element.handle);
                        log(&format!(
                            "root[{}]: {} {}",
                            self.idx,
                            text(element.type_name),
                            text(element.name)
                        ));
                    }
                }
            }
            let name = text(element.name);
            static FIRST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let ty = text(element.type_name);
            if (ty.starts_with("Taskbar.") || !name.is_empty())
                && FIRST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 400
            {
                log(&format!("tree[{}] m{mutation}: {ty} {name}", self.idx));
            }
            // The taskbar is there: VANTA can see the engine reached it.
            if mutation == 0 && name == "TaskbarFrame" {
                mark_found();
            }
        }));
        S_OK
    }
}

#[cfg(test)]
mod tests {
    use super::{unmatched_lines, with_ancestors, Node};
    use crate::rules::parse_rules;

    #[test]
    fn a_styling_run_takes_the_queued_elements_and_what_is_above_them() {
        let node = |parent: u64, depth: u32| Node {
            ty: "T".into(),
            name: String::new(),
            parent,
            depth,
        };
        // 1 > 2 > 3, and 1 > 4 > 5 beside it.
        let nodes: std::collections::HashMap<u64, Node> = [
            (1, node(0, 0)),
            (2, node(1, 1)),
            (3, node(2, 2)),
            (4, node(1, 1)),
            (5, node(4, 2)),
        ]
        .into_iter()
        .collect();
        let got = with_ancestors(&nodes, &[3]);
        let mut keys: Vec<u64> = got.keys().copied().collect();
        keys.sort_unstable();
        assert_eq!(keys, vec![1, 2, 3]);
        // An element that is gone, or a parent that loops, ends the walk.
        assert!(with_ancestors(&nodes, &[9]).is_empty());
        let looped: std::collections::HashMap<u64, Node> =
            [(1, node(2, 0)), (2, node(1, 0))].into_iter().collect();
        assert_eq!(with_ancestors(&looped, &[1]).len(), 2);
    }

    #[test]
    fn a_rule_that_set_nothing_is_reported_once() {
        let rules = parse_rules(
            "Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=Transparent\n\
             Taskbar.NoSuchElement#Nope | Opacity=0.5\n\
             Taskbar.NoSuchElement#Nope | Opacity=0.5\n",
        );
        let matched = std::iter::once(rules[0].line.clone()).collect();
        assert_eq!(
            unmatched_lines(&rules, &matched),
            "Taskbar.NoSuchElement#Nope | Opacity=0.5"
        );
        let all = rules.iter().map(|r| r.line.clone()).collect();
        assert_eq!(unmatched_lines(&rules, &all), "");
    }
}
