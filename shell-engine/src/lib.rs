//! VANTA's taskbar look on Windows 11.
//!
//! Windows 11 draws its taskbar with XAML inside Explorer, so no setting
//! from outside reaches its background. Windows' own XAML diagnostics
//! (the interface developer tools use) can: VANTA asks Windows to load this
//! library into Explorer as a diagnostics tool; it watches the taskbar's
//! tree and gives its background rectangle the chosen brush — clear, blur
//! or acrylic — and clears it again for the normal look.
//!
//! Safe by design: it only sets or clears one property of two rectangles;
//! every call that fails is skipped; nothing panics across the boundary.
//! The look is read from `HKCU\Software\VANTA\Shell\TaskbarStyle`, and the
//! event `Local\VantaShellStyle` asks for it to be read again.

#![allow(unsafe_code, non_snake_case, linker_messages)]

/// The diagnostics tool's class id (ours).
pub const CLSID_TAP: u128 = 0x5b2a_6c1e_9d0f_4b7a_8f3e_2c4d_6e8a_1b90;

/// The event that makes a loaded engine read the look again.
pub const STYLE_EVENT: &str = "Local\\VantaShellStyle";

/// The message that makes the hooked taskbar thread start the engine.
pub const LOAD_MESSAGE: &str = "VantaShellLoad";

/// Exists once the engine has found the taskbar's background.
pub const FOUND_EVENT: &str = "Local\\VantaShellFound";

/// Where the look is kept.
pub const KEY: &str = r"Software\VANTA\Shell";

#[cfg(windows)]
mod xaml {
    //! The parts of Windows' XAML diagnostics interface (xamlOM.h) this
    //! engine uses; the `windows` crate doesn't carry them.
    #![allow(non_camel_case_types, dead_code)]
    use windows::core::{BOOL, BSTR};

    /// A BSTR the caller keeps (read, never freed here).
    pub type BorrowedBstr = *const u16;

    #[repr(C)]
    pub struct SourceInfo {
        pub file_name: BorrowedBstr,
        pub line: u32,
        pub column: u32,
        pub char_position: u32,
        pub hash: BorrowedBstr,
    }

    #[repr(C)]
    pub struct ParentChildRelation {
        pub parent: u64,
        pub child: u64,
        pub child_index: u32,
    }

    #[repr(C)]
    pub struct VisualElement {
        pub handle: u64,
        pub src_info: SourceInfo,
        pub type_name: BorrowedBstr,
        pub name: BorrowedBstr,
        pub num_children: u32,
    }

    /// Strings in these two are ours to free (dropped as BSTRs).
    #[repr(C)]
    pub struct PropertyChainSource {
        pub handle: u64,
        pub target_type: BSTR,
        pub name: BSTR,
        pub source: i32,
        pub src_file: BSTR,
        pub src_line: u32,
        pub src_column: u32,
        pub src_char: u32,
        pub src_hash: BSTR,
    }

    #[repr(C)]
    pub struct PropertyChainValue {
        pub index: u32,
        pub type_name: BSTR,
        pub declaring_type: BSTR,
        pub value_type: BSTR,
        pub item_type: BSTR,
        pub value: BSTR,
        pub overridden: BOOL,
        pub metadata_bits: i64,
        pub property_name: BSTR,
        pub property_chain_index: u32,
    }

    /// The text of a borrowed BSTR.
    pub fn text(b: BorrowedBstr) -> String {
        if b.is_null() {
            return String::new();
        }
        // SAFETY: a BSTR keeps its byte length just before its first
        // character, and stays alive for the call it came with.
        unsafe {
            let bytes = *(b.cast::<u8>().sub(4).cast::<u32>());
            String::from_utf16_lossy(std::slice::from_raw_parts(b, bytes as usize / 2))
        }
    }
}

#[cfg(windows)]
mod engine {
    use super::xaml::{
        text, BorrowedBstr, ParentChildRelation, PropertyChainSource, PropertyChainValue,
        VisualElement,
    };
    use super::{CLSID_TAP, KEY, STYLE_EVENT};
    use std::ffi::c_void;
    use std::sync::Mutex;
    use windows::core::interface;
    use windows::core::{implement, Interface, Ref, BOOL, BSTR, GUID, HRESULT, PCWSTR};
    use windows::Win32::Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOTIMPL, E_POINTER, HINSTANCE, HWND,
        LPARAM, S_FALSE, S_OK, WAIT_TIMEOUT,
    };
    use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory, IClassFactory_Impl};
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW};

    // The XAML diagnostics interfaces (xamlOM.h), declared here so their
    // methods are callable here.
    #[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
    unsafe trait IVisualTreeServiceCallback: windows::core::IUnknown {
        unsafe fn OnVisualTreeChange(
            &self,
            relation: ParentChildRelation,
            element: VisualElement,
            mutation: i32,
        ) -> HRESULT;
    }

    /// The second callback: newer XAML gives the whole tree to watchers
    /// that also take element state changes.
    #[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
    unsafe trait IVisualTreeServiceCallback2: IVisualTreeServiceCallback {
        unsafe fn OnElementStateChanged(
            &self,
            element: u64,
            state: i32,
            context: PCWSTR,
        ) -> HRESULT;
    }

    #[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
    unsafe trait IVisualTreeService: windows::core::IUnknown {
        unsafe fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
        unsafe fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
        unsafe fn GetEnums(&self, count: *mut u32, enums: *mut *mut c_void) -> HRESULT;
        unsafe fn CreateInstance(
            &self,
            type_name: BorrowedBstr,
            value: BorrowedBstr,
            instance: *mut u64,
        ) -> HRESULT;
        unsafe fn GetPropertyValuesChain(
            &self,
            instance: u64,
            source_count: *mut u32,
            sources: *mut *mut PropertyChainSource,
            property_count: *mut u32,
            values: *mut *mut PropertyChainValue,
        ) -> HRESULT;
        unsafe fn SetProperty(&self, instance: u64, value: u64, property_index: u32) -> HRESULT;
        unsafe fn ClearProperty(&self, instance: u64, property_index: u32) -> HRESULT;
    }

    #[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
    unsafe trait IXamlDiagnostics: windows::core::IUnknown {
        unsafe fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
        unsafe fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
        unsafe fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
        unsafe fn GetIInspectableFromHandle(&self, handle: u64, out: *mut *mut c_void) -> HRESULT;
        unsafe fn GetHandleFromIInspectable(&self, object: *mut c_void, out: *mut u64) -> HRESULT;
    }

    /// A taskbar rectangle we style, and its "Fill" property's index.
    #[derive(Clone, Copy)]
    struct Target {
        handle: u64,
        fill: u32,
        /// WinUI (Microsoft.UI.Xaml) rather than the system XAML.
        winui: bool,
    }

    struct Engine {
        vts: IVisualTreeService,
        diag: Option<IXamlDiagnostics>,
        targets: Vec<Target>,
        /// The roots Windows reported (the tree's tops, one per XAML island).
        roots: Vec<u64>,
        /// Every element so far: its type, name and parent (for rules).
        nodes: std::collections::HashMap<u64, Node>,
        /// What the rules set: element and property, to clear again.
        applied: Vec<(u64, u32)>,
        /// New elements waiting to be styled, and whether a run is asked for.
        queue: Vec<u64>,
        queued: bool,
        /// Clear what the rules set before the next run (they changed).
        reset: bool,
    }

    // SAFETY: the diagnostics interface is free-threaded (it is built for
    // tools in other processes); every use is behind the mutex.
    unsafe impl Send for Engine {}

    /// One per XAML thread in Explorer: each gets its own site, and the
    /// taskbar lives on one of them.
    static ENGINES: Mutex<Vec<Engine>> = Mutex::new(Vec::new());
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// A line in `%TEMP%\vanta-shell.log`, for when the look doesn't show.
    fn log(line: &str) {
        use std::io::Write;
        let path = std::env::temp_dir().join("vanta-shell.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
            let _ = std::fs::remove_file(&path);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }

    /// A line of the tree dump (`%TEMP%\\vanta-tree.log`), made only while
    /// `%TEMP%\\vanta-tree.on` exists (for writing looks).
    fn tree_log(line: &str) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("vanta-tree.log"))
        {
            let _ = writeln!(f, "{line}");
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// The look chosen in VANTA: normal, clear, blur or acrylic.
    fn style() -> String {
        let key = wide(KEY);
        let name = wide("TaskbarStyle");
        let mut buf = [0u16; 32];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: a sized buffer and its byte size.
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size as *mut u32),
            )
        }
        .is_ok();
        if !ok {
            return "normal".into();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&buf[..end])
    }

    fn see_through(style: &str) -> bool {
        matches!(style, "clear" | "blur" | "acrylic")
    }

    /// Adds a background rectangle as a target and gives it the look.
    fn add_target(e: &mut Engine, handle: u64, winui: bool) -> bool {
        let Some(fill) = property_index(&e.vts, handle, "Fill") else {
            return false;
        };
        let t = Target {
            handle,
            fill,
            winui,
        };
        e.targets.retain(|x| x.handle != t.handle);
        e.targets.push(t);
        mark_found();
        if see_through(&style()) {
            apply_xaml(&e.vts, &[t], true);
        }
        true
    }

    /// The index of property `name` on element `handle`.
    fn property_index(vts: &IVisualTreeService, handle: u64, name: &str) -> Option<u32> {
        let mut source_count = 0u32;
        let mut sources: *mut PropertyChainSource = std::ptr::null_mut();
        let mut count = 0u32;
        let mut values: *mut PropertyChainValue = std::ptr::null_mut();
        // SAFETY: out arrays allocated by the call, read and freed here;
        // each element is moved out so its strings are freed too.
        unsafe {
            vts.GetPropertyValuesChain(
                handle,
                &mut source_count,
                &mut sources,
                &mut count,
                &mut values,
            )
            .ok()
            .ok()?;
            let mut found = None;
            for i in 0..count as usize {
                let v = std::ptr::read(values.add(i));
                if found.is_none() && v.property_name == name {
                    found = Some(v.index);
                }
            }
            for i in 0..source_count as usize {
                drop(std::ptr::read(sources.add(i)));
            }
            CoTaskMemFree(Some(values.cast()));
            CoTaskMemFree(Some(sources.cast()));
            found
        }
    }

    /// A see-through brush, made fresh for each target.
    fn clear_brush(vts: &IVisualTreeService, winui: bool) -> Option<u64> {
        let ty = BSTR::from(if winui {
            "Microsoft.UI.Xaml.Media.SolidColorBrush"
        } else {
            "Windows.UI.Xaml.Media.SolidColorBrush"
        });
        let val = BSTR::from("#00000000");
        let mut h = 0u64;
        // SAFETY: both strings alive for the call; the BSTRs are lent.
        unsafe {
            vts.CreateInstance(
                std::mem::transmute_copy(&ty),
                std::mem::transmute_copy(&val),
                &mut h,
            )
        }
        .ok()
        .ok()?;
        Some(h)
    }

    /// Lets VANTA see that the taskbar was found (a named event kept open
    /// for the life of Explorer).
    fn mark_found() {
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if DONE.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return;
        }
        let name = wide(super::FOUND_EVENT);
        // SAFETY: a named event of our own, never closed on purpose.
        let _ = unsafe { CreateEventW(None, true, true, PCWSTR(name.as_ptr())) };
    }

    /// Makes the taskbar's own XAML background see-through, or gives it back.
    fn apply_xaml(vts: &IVisualTreeService, targets: &[Target], on: bool) {
        for t in targets {
            // SAFETY: handles from this service; failures are skipped.
            unsafe {
                if !on {
                    let _ = vts.ClearProperty(t.handle, t.fill);
                } else if let Some(b) = clear_brush(vts, t.winui) {
                    let hr = vts.SetProperty(t.handle, b, t.fill);
                    log(&format!("set fill 0x{:08x}", hr.0));
                } else {
                    log("no brush");
                }
            }
        }
    }

    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        colour: u32,
        animation: u32,
    }

    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }

    type SetWca = unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL;

    /// The window effect behind the taskbar (what shows through once its
    /// XAML background is see-through).
    fn apply_accent(style: &str) {
        let (state, colour) = match style {
            "clear" => (2u32, 0x0000_0000u32),
            // Windows 11 draws the plain blur (3) black: acrylic with a
            // barely-there tint is the blur.
            "blur" => (4, 0x1010_1010),
            "acrylic" => (4, 0x9914_1010),
            _ => (0, 0),
        };
        let user32 = wide("user32.dll");
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            let mut name = [0u16; 64];
            // SAFETY: a window from EnumWindows and a sized buffer.
            let n = unsafe { GetClassNameW(h, &mut name) } as usize;
            let class = String::from_utf16_lossy(&name[..n]);
            if class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd" {
                // SAFETY: l is the Vec passed below, alive for the walk.
                unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            }
            true.into()
        }
        // SAFETY: user32 is loaded in every GUI process; the export is
        // looked up by name and only called if present, with sized data.
        unsafe {
            let Ok(m) = GetModuleHandleW(PCWSTR(user32.as_ptr())) else {
                return;
            };
            let Some(f) = GetProcAddress(m, windows::core::s!("SetWindowCompositionAttribute"))
            else {
                return;
            };
            let set: SetWca = std::mem::transmute(f);
            let mut found: Vec<HWND> = Vec::new();
            let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut Vec<HWND> as isize));
            for h in found {
                let mut a = Accent {
                    state,
                    flags: 2,
                    colour,
                    animation: 0,
                };
                let mut d = CompositionData {
                    attribute: 19,
                    data: (&mut a as *mut Accent).cast(),
                    size: std::mem::size_of::<Accent>(),
                };
                let _ = set(h, &mut d);
            }
        }
    }

    /// Gives the taskbar the chosen look (or its own back).
    // ── Styler: rules from VANTA give XAML elements new property values ──
    //
    // A rule is one line: `selector | Property=Value`. The selector is one
    // or more parts joined by ` > `: the last part is the element itself,
    // each earlier part one of its ancestors (in that order, any depth).
    // A part is `Type#Name[Property=Value]`, every piece optional; a type
    // matches by its full name or its last part(s) (`TaskListButton`
    // matches `Taskbar.TaskListButton`).

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Part {
        pub(crate) ty: String,
        pub(crate) name: String,
        pub(crate) filter: Option<(String, String)>,
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Rule {
        pub(crate) chain: Vec<Part>,
        pub(crate) prop: String,
        pub(crate) value: String,
    }

    pub(crate) fn parse_part(s: &str) -> Option<Part> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let (head, filter) = match s.find('[') {
            Some(i) if s.ends_with(']') => {
                let inner = &s[i + 1..s.len() - 1];
                let (k, v) = inner.split_once('=')?;
                (&s[..i], Some((k.trim().to_owned(), v.trim().to_owned())))
            }
            _ => (s, None),
        };
        let (ty, name) = match head.split_once('#') {
            Some((t, n)) => (t.trim(), n.trim()),
            None => (head.trim(), ""),
        };
        Some(Part {
            ty: ty.to_owned(),
            name: name.to_owned(),
            filter,
        })
    }

    pub(crate) fn parse_rules(text: &str) -> Vec<Rule> {
        let mut out = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let Some((sel, set)) = line.rsplit_once('|') else {
                continue;
            };
            let Some((prop, value)) = set.split_once('=') else {
                continue;
            };
            let chain: Option<Vec<Part>> = sel.split(" > ").map(parse_part).collect();
            let Some(chain) = chain.filter(|c| !c.is_empty()) else {
                continue;
            };
            out.push(Rule {
                chain,
                prop: prop.trim().to_owned(),
                value: value.trim().to_owned(),
            });
        }
        out
    }

    pub(crate) fn type_matches(full: &str, want: &str) -> bool {
        want.is_empty() || full == want || full.ends_with(&format!(".{want}"))
    }

    #[derive(Clone)]
    struct Node {
        ty: String,
        name: String,
        parent: u64,
        depth: u32,
    }

    /// The rules, read again when VANTA asks.
    static RULES: Mutex<Vec<Rule>> = Mutex::new(Vec::new());

    /// `HKCU\Software\VANTA\Shell\Rules`: every rule VANTA wants, one per line.
    fn read_rules() -> Vec<Rule> {
        let key = wide(KEY);
        let name = wide("Rules");
        let mut size = 0u32;
        // SAFETY: a size query (no buffer).
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size as *mut u32),
            )
        }
        .is_ok();
        if !ok || size < 2 {
            return Vec::new();
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        let mut size2 = (buf.len() * 2) as u32;
        // SAFETY: a sized buffer and its byte size.
        let ok = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size2 as *mut u32),
            )
        }
        .is_ok();
        if !ok {
            return Vec::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        parse_rules(&String::from_utf16_lossy(&buf[..end]))
    }

    /// The index and the value type of property `name` on `handle`, and its
    /// current value as text.
    fn property_info(
        vts: &IVisualTreeService,
        handle: u64,
        name: &str,
    ) -> Option<(u32, String, String)> {
        let mut source_count = 0u32;
        let mut sources: *mut PropertyChainSource = std::ptr::null_mut();
        let mut count = 0u32;
        let mut values: *mut PropertyChainValue = std::ptr::null_mut();
        // SAFETY: as in `property_index`.
        unsafe {
            vts.GetPropertyValuesChain(
                handle,
                &mut source_count,
                &mut sources,
                &mut count,
                &mut values,
            )
            .ok()
            .ok()?;
            let mut found = None;
            for i in 0..count as usize {
                let v = std::ptr::read(values.add(i));
                let pname = v.property_name.to_string();
                let hit = pname == name
                    || pname.ends_with(&format!(".{name}"))
                    || name.ends_with(&format!(".{pname}"));
                if found.is_none() && hit {
                    let ty = v.type_name.to_string();
                    let ty = if ty.is_empty() || ty == "Windows.Foundation.Object" {
                        v.value_type.to_string()
                    } else {
                        ty
                    };
                    found = Some((v.index, ty, v.value.to_string()));
                }
            }
            for i in 0..source_count as usize {
                drop(std::ptr::read(sources.add(i)));
            }
            CoTaskMemFree(Some(values.cast()));
            CoTaskMemFree(Some(sources.cast()));
            found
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
            Some((k, v)) => property_info(vts, handle, k).is_some_and(|(_, _, now)| now == *v),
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
        let (last, before) = rule.chain.split_last().expect("a rule has a part");
        if !part_matches(vts, handle, node, last) {
            return false;
        }
        // The earlier parts, from the nearest up, along the ancestors.
        let mut want = before.iter().rev();
        let mut next = want.next();
        let mut at = node.parent;
        let mut steps = 0;
        while let Some(p) = next {
            if at == 0 || steps > 200 {
                return false;
            }
            let Some(n) = nodes.get(&at) else {
                return false;
            };
            if part_matches(vts, at, n, p) {
                next = want.next();
            }
            at = n.parent;
            steps += 1;
        }
        true
    }

    /// A value of `value_type` from text. Plain numbers, switches and text
    /// are boxed by Windows itself and handed over by handle; everything
    /// else (enums, brushes, thickness…) is made by the diagnostics from
    /// its XAML text (an abstract brush becomes a solid one).
    fn make_value(
        vts: &IVisualTreeService,
        diag: Option<&IXamlDiagnostics>,
        value_type: &str,
        value: &str,
    ) -> Option<u64> {
        let short = value_type.rsplit('.').next().unwrap_or(value_type);
        // Plain values the diagnostics make from text by their short name
        // (a full name for a number crashes Explorer's XAML on 24H2).
        let _ = diag;
        let value_type = match short {
            "Double" | "Single" | "Int32" | "Boolean" | "String" => short,
            _ => value_type,
        };
        if matches!(short, "Object" | "") {
            log(&format!("styler: unknown type for \"{value}\""));
            return None;
        }
        let ty = if value_type.ends_with(".Brush") {
            value_type.replace(".Brush", ".SolidColorBrush")
        } else {
            value_type.to_owned()
        };
        let ty = BSTR::from(ty.as_str());
        let val = BSTR::from(value);
        let mut h = 0u64;
        // SAFETY: both strings alive for the call; the BSTRs are lent.
        let hr = unsafe {
            vts.CreateInstance(
                std::mem::transmute_copy(&ty),
                std::mem::transmute_copy(&val),
                &mut h,
            )
        };
        if hr.is_err() {
            log(&format!(
                "styler: no {ty} from \"{value}\" (0x{:08x})",
                hr.0
            ));
            return None;
        }
        Some(h)
    }

    /// Applies every matching rule to one element; returns what was set.
    fn style_element(
        vts: &IVisualTreeService,
        diag: Option<&IXamlDiagnostics>,
        nodes: &std::collections::HashMap<u64, Node>,
        rules: &[Rule],
        handle: u64,
    ) -> Vec<(u64, u32)> {
        let mut set = Vec::new();
        for rule in rules {
            if !rule_matches(vts, nodes, handle, rule) {
                continue;
            }
            let Some((index, value_type, _)) = property_info(vts, handle, &rule.prop) else {
                log(&format!("styler: no property {} here", rule.prop));
                continue;
            };
            let Some(v) = make_value(vts, diag, &value_type, &rule.value) else {
                continue;
            };
            // SAFETY: handles from this service.
            let hr = unsafe { vts.SetProperty(handle, v, index) };
            if hr.is_ok() {
                log(&format!(
                    "styler: {} ({value_type}) set on {}#{}",
                    rule.prop, nodes[&handle].ty, nodes[&handle].name
                ));
                set.push((handle, index));
            } else {
                log(&format!("styler: set {} failed 0x{:08x}", rule.prop, hr.0));
            }
        }
        set
    }

    /// Styles the queued elements of engine `idx` on its XAML thread, through
    /// that thread's own dispatcher (after the tree change has finished).
    fn schedule_styling(idx: usize) {
        let dispatcher = {
            let guard = ENGINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(d) = guard.get(idx).and_then(|e| e.diag.clone()) else {
                return;
            };
            let mut p = std::ptr::null_mut();
            // SAFETY: an out pointer; the result is owned (wrapped below).
            let hr = unsafe { d.GetDispatcher(&mut p) };
            if hr.is_err() || p.is_null() {
                return;
            }
            // SAFETY: an owned interface pointer from the call above.
            let insp = unsafe { windows::core::IInspectable::from_raw(p) };
            let Ok(dispatcher) = insp.cast::<windows::UI::Core::CoreDispatcher>() else {
                return;
            };
            dispatcher
        };
        let handler = windows::UI::Core::DispatchedHandler::new(move || {
            let _ = std::panic::catch_unwind(|| {
                let rules = RULES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                let (vts, diag, nodes, queue, cleared) = {
                    let mut guard = ENGINES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let Some(e) = guard.get_mut(idx) else { return };
                    e.queued = false;
                    let cleared = if std::mem::take(&mut e.reset) {
                        std::mem::take(&mut e.applied)
                    } else {
                        Vec::new()
                    };
                    (
                        e.vts.clone(),
                        e.diag.clone(),
                        e.nodes.clone(),
                        std::mem::take(&mut e.queue),
                        cleared,
                    )
                };
                for (h, i) in cleared {
                    // SAFETY: a handle and index set before.
                    let _ = unsafe { vts.ClearProperty(h, i) };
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
                    e.applied.extend(set);
                }
            });
            Ok(())
        });
        let _ = dispatcher.RunAsync(windows::UI::Core::CoreDispatcherPriority::Low, &handler);
    }

    /// Clears everything set by rules and applies the current rules again
    /// to every element: on each XAML thread, through its dispatcher.
    fn restyle_all() {
        let rules = read_rules();
        *RULES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = rules;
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

    fn apply_all(engines: &[Engine]) {
        let style = style();
        let on = see_through(&style);
        for e in engines {
            apply_xaml(&e.vts, &e.targets, on);
        }
        apply_accent(if on { &style } else { "normal" });
    }

    #[implement(IVisualTreeServiceCallback2)]
    struct Watcher {
        /// Which engine (XAML thread) this watcher reports for.
        idx: usize,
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
                            if std::env::var_os("VANTA_SHELL_TREE").is_some()
                                || std::path::Path::new(&std::env::temp_dir().join("vanta-tree.on"))
                                    .exists()
                            {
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
                            e.nodes.remove(&element.handle);
                            e.applied.retain(|(h, _)| *h != element.handle);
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
                    && FIRST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 4000
                {
                    log(&format!("tree[{}] m{mutation}: {ty} {name}", self.idx));
                }
                // (The whole tree comes with the second callback: no walk.)
                if name != "BackgroundFill" && name != "BackgroundStroke" {
                    return;
                }
                if !text(element.type_name).ends_with("Rectangle") {
                    return;
                }
                let mut guard = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(e) = guard.get_mut(self.idx) else {
                    return;
                };
                if mutation == 0 {
                    let winui = text(element.type_name).starts_with("Microsoft.");
                    let ok = add_target(e, element.handle, winui);
                    log(&format!("target {name}: {ok}"));
                } else {
                    e.targets.retain(|x| x.handle != element.handle);
                }
            }));
            S_OK
        }
    }

    /// What Windows loads: the tool that gets the diagnostics site.
    #[implement(IObjectWithSite)]
    struct Tap;

    impl IObjectWithSite_Impl for Tap_Impl {
        fn SetSite(&self, site: Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
            let Some(site) = site.as_ref() else {
                return Ok(());
            };
            // SAFETY: no arguments.
            let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
            log(&format!("engine: site given on os thread {tid}"));
            let vts: IVisualTreeService = match site.cast() {
                Ok(v) => v,
                Err(e) => {
                    log(&format!("engine: no visual tree service ({e})"));
                    return Err(e);
                }
            };
            let idx = {
                let mut all = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if all.iter().any(|e| e.vts.as_raw() == vts.as_raw()) {
                    // This thread is already watched.
                    return Ok(());
                }
                all.push(Engine {
                    vts: vts.clone(),
                    diag: match site.cast::<IXamlDiagnostics>() {
                        Ok(d) => Some(d),
                        Err(e) => {
                            log(&format!("engine: no diagnostics interface ({e})"));
                            None
                        }
                    },
                    targets: Vec::new(),
                    roots: Vec::new(),
                    nodes: std::collections::HashMap::new(),
                    applied: Vec::new(),
                    queue: Vec::new(),
                    queued: false,
                    reset: false,
                });
                all.len() - 1
            };
            // (Walking down from the roots when the engine arrives late hung
            // the taskbar's thread in VisualTreeHelper on 26H2: not done; the
            // engine is loaded while Explorer builds the taskbar instead.)
            let _ = idx;
            // Advising from the XAML thread itself would deadlock.
            struct SendVts(IVisualTreeService);
            // SAFETY: free-threaded, see `Engine`.
            unsafe impl Send for SendVts {}
            let v = SendVts(vts);
            std::thread::spawn(move || {
                let v = v;
                *RULES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = read_rules();
                let cb: IVisualTreeServiceCallback2 = Watcher { idx }.into();
                // SAFETY: a live service and our callback (it holds its
                // own reference).
                let hr = unsafe { v.0.AdviseVisualTreeChange(cb.as_raw()) };
                log(&format!("engine: advise 0x{:08x}", hr.0));
                std::mem::forget(cb);
                // One thread answers VANTA for every XAML thread.
                if STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    return;
                }
                // Then: read the look again whenever VANTA asks.
                let name = wide(STYLE_EVENT);
                // SAFETY: a named auto-reset event of our own.
                let Ok(ev) = (unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) })
                else {
                    return;
                };
                // Explorer puts its own window effect back now and then
                // (Start opening, a theme change), so it is laid again a
                // few times a second as well as when asked.
                loop {
                    // SAFETY: our event handle.
                    let r = unsafe { WaitForSingleObject(ev, 250) };
                    if r == WAIT_TIMEOUT {
                        let s = style();
                        if see_through(&s) {
                            apply_accent(&s);
                        }
                        continue;
                    }
                    if r.0 != 0 {
                        break;
                    }
                    // A copy, so the lock is free while the calls run (they
                    // reach Explorer's XAML thread, which takes the lock in
                    // the callback).
                    let copy: Vec<Engine> = ENGINES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .iter()
                        .map(|e| Engine {
                            vts: e.vts.clone(),
                            diag: None,
                            targets: e.targets.clone(),
                            roots: Vec::new(),
                            nodes: std::collections::HashMap::new(),
                            applied: Vec::new(),
                            queue: Vec::new(),
                            queued: false,
                            reset: false,
                        })
                        .collect();
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply_all(&copy)));
                    let _ = std::panic::catch_unwind(restyle_all);
                }
            });
            Ok(())
        }

        fn GetSite(&self, _riid: *const GUID, ppv: *mut *mut c_void) -> windows::core::Result<()> {
            if !ppv.is_null() {
                // SAFETY: the caller's out pointer.
                unsafe { *ppv = std::ptr::null_mut() };
            }
            Err(E_NOTIMPL.into())
        }
    }

    #[implement(IClassFactory)]
    struct Factory;

    impl IClassFactory_Impl for Factory_Impl {
        fn CreateInstance(
            &self,
            outer: Ref<'_, windows::core::IUnknown>,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> windows::core::Result<()> {
            if !outer.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            if ppv.is_null() || riid.is_null() {
                return Err(E_POINTER.into());
            }
            let tap: IObjectWithSite = Tap.into();
            // SAFETY: the caller's out pointer and interface id.
            unsafe { tap.query(riid, ppv).ok() }
        }

        fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
            Ok(())
        }
    }

    /// COM's entry: the factory for our tool.
    ///
    /// # Safety
    /// COM calls it with valid or null pointers, which are checked.
    #[no_mangle]
    pub unsafe extern "system" fn DllGetClassObject(
        clsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        if clsid.is_null() || riid.is_null() || ppv.is_null() {
            return E_POINTER;
        }
        // SAFETY: checked non-null above.
        if unsafe { *clsid } != GUID::from_u128(CLSID_TAP) {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let f: IClassFactory = Factory.into();
        // SAFETY: the caller's out pointer and interface id.
        unsafe { f.query(riid, ppv) }
    }

    type InitXamlDiag =
        unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

    /// Starts XAML diagnostics with this library as the tool, from the
    /// thread that calls it (the taskbar's own, through the hook below).
    /// False when the thread has no XAML yet (asked again later).
    /// Explorer has one XAML diagnostics core: started once, from any thread.
    static DIAG_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn start_here() -> bool {
        if DIAG_STARTED.load(std::sync::atomic::Ordering::Acquire) {
            return true;
        }
        use windows::Win32::System::LibraryLoader::{
            GetModuleFileNameW, GetModuleHandleExW, LoadLibraryW,
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
        };
        use windows::Win32::System::Threading::GetCurrentProcessId;
        // SAFETY: our own module, found from an address inside it and kept
        // loaded for good (Explorer holds the engine from now on); the
        // export looked up by name and only called if present.
        unsafe {
            let mut me = windows::Win32::Foundation::HMODULE::default();
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                PCWSTR(start_here as *const () as *const u16),
                &mut me,
            )
            .is_err()
            {
                log("hook: can't pin");
                return true;
            }
            let mut path = [0u16; 1024];
            let n = GetModuleFileNameW(Some(me), &mut path) as usize;
            if n == 0 {
                return true;
            }
            let path: Vec<u16> = path[..n].iter().copied().chain(Some(0)).collect();
            let lib = wide("Windows.UI.Xaml.dll");
            let Ok(m) = LoadLibraryW(PCWSTR(lib.as_ptr())) else {
                log("hook: no Windows.UI.Xaml.dll");
                return true;
            };
            let Some(f) = GetProcAddress(m, windows::core::s!("InitializeXamlDiagnosticsEx"))
            else {
                log("hook: no diagnostics export");
                return true;
            };
            let init: InitXamlDiag = std::mem::transmute(f);
            for k in 1..=20 {
                let name = wide(&format!("VisualDiagConnection{k}"));
                let empty = wide("");
                let r = init(
                    PCWSTR(name.as_ptr()),
                    GetCurrentProcessId(),
                    PCWSTR(empty.as_ptr()),
                    PCWSTR(path.as_ptr()),
                    GUID::from_u128(CLSID_TAP),
                    PCWSTR::null(),
                );
                log(&format!(
                    "hook: start {k} on os thread {}: 0x{:08x}",
                    windows::Win32::System::Threading::GetCurrentThreadId(),
                    r.0
                ));
                // ERROR_NOT_FOUND on the first name: this thread has no
                // XAML (yet). Every other name may reach another XAML core
                // of Explorer: all are tried.
                if r.0 as u32 == 0x8007_0490 {
                    if k == 1 {
                        return false;
                    }
                    break;
                }
                if r.is_ok() {
                    DIAG_STARTED.store(true, std::sync::atomic::Ordering::Release);
                }
            }
            true
        }
    }

    /// The hook VANTA sets on the taskbar's thread: on VANTA's message it
    /// starts the engine there, once.
    ///
    /// # Safety
    /// Called by Windows as a WH_CALLWNDPROC hook.
    #[no_mangle]
    pub unsafe extern "system" fn VantaCallWndHook(
        code: i32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        use windows::Win32::UI::WindowsAndMessaging::{
            CallNextHookEx, RegisterWindowMessageW, CWPSTRUCT,
        };
        thread_local! {
            static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        if code >= 0 && lparam.0 != 0 {
            // SAFETY: for WH_CALLWNDPROC, lparam points at a CWPSTRUCT.
            let msg = unsafe { (*(lparam.0 as *const CWPSTRUCT)).message };
            let name = wide(super::LOAD_MESSAGE);
            // SAFETY: a NUL-terminated name.
            let ours = unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) };
            if msg == ours && !DONE.with(std::cell::Cell::get) {
                let started = std::panic::catch_unwind(start_here).unwrap_or(true);
                DONE.with(|d| d.set(started));
            }
        }
        // SAFETY: passes the call on, as every hook must.
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Kept loaded: Explorer may ask again at any time.
    #[no_mangle]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        S_FALSE
    }

    #[no_mangle]
    pub extern "system" fn DllMain(_: HINSTANCE, _: u32, _: *mut c_void) -> BOOL {
        true.into()
    }
}

/// The side VANTA runs: loads the engine into Explorer, and asks it to read
/// the look again.
#[cfg(windows)]
pub mod host {
    use super::{KEY, STYLE_EVENT};
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    /// The process that owns the taskbar.
    pub fn explorer_pid() -> Option<u32> {
        let class = wide("Shell_TrayWnd");
        // SAFETY: a class name; the window may be gone (then None).
        let hwnd = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }.ok()?;
        let mut pid = 0u32;
        // SAFETY: a window handle just found.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        (pid != 0).then_some(pid)
    }

    /// Stores the look for the engine.
    pub fn set_style(style: &str) -> bool {
        use winreg_lite::set;
        set(KEY, "TaskbarStyle", style)
    }

    /// Loads the engine (`dll`, a full path) into Explorer. Each attempt
    /// uses a new connection name, as Windows wants.
    pub fn inject(dll: &std::path::Path) -> Result<u32, String> {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            RegisterWindowMessageW, SendMessageTimeoutW, SetWindowsHookExW, UnhookWindowsHookEx,
            HOOKPROC, SMTO_ABORTIFHUNG, WH_CALLWNDPROC,
        };
        let class = wide("Shell_TrayWnd");
        // SAFETY: a class name; the window may be gone.
        let tray = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR::null()) }
            .map_err(|_| "the taskbar isn't there")?;
        let mut pid = 0u32;
        // SAFETY: a window handle just found.
        let tid = unsafe { GetWindowThreadProcessId(tray, Some(&mut pid)) };
        if tid == 0 {
            return Err("the taskbar isn't there".into());
        }
        let path = wide(&dll.to_string_lossy());
        let msg_name = wide(super::LOAD_MESSAGE);
        // Every thread with a window in the taskbar: its XAML may run on a
        // thread of its own, and only that thread's engine sees it.
        let targets: Vec<(u32, windows::Win32::Foundation::HWND)> = vec![(tid, tray)];
        unsafe extern "system" fn each(
            h: windows::Win32::Foundation::HWND,
            l: LPARAM,
        ) -> windows::core::BOOL {
            // SAFETY: l is the Vec below, alive for the walk.
            let v = unsafe { &mut *(l.0 as *mut Vec<(u32, windows::Win32::Foundation::HWND)>) };
            // SAFETY: a window from the walk.
            let t = unsafe { GetWindowThreadProcessId(h, None) };
            if t != 0 && !v.iter().any(|(x, _)| *x == t) {
                v.push((t, h));
            }
            true.into()
        }
        // Every window of Explorer, top-level and inside: the taskbar's XAML
        // can live on a thread of its own, with a window of its own.
        struct Walk {
            pid: u32,
            found: Vec<(u32, windows::Win32::Foundation::HWND)>,
        }
        unsafe extern "system" fn top(
            h: windows::Win32::Foundation::HWND,
            l: LPARAM,
        ) -> windows::core::BOOL {
            // SAFETY: l is the Walk below, alive for the walk.
            let w = unsafe { &mut *(l.0 as *mut Walk) };
            let mut p = 0u32;
            // SAFETY: a window from the walk.
            unsafe { GetWindowThreadProcessId(h, Some(&mut p)) };
            if p == w.pid {
                // SAFETY: as above.
                let t = unsafe { GetWindowThreadProcessId(h, None) };
                if t != 0 && !w.found.iter().any(|(x, _)| *x == t) {
                    w.found.push((t, h));
                }
                // SAFETY: the callback only touches `w.found`.
                let _ = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::EnumChildWindows(
                        Some(h),
                        Some(each),
                        LPARAM(&mut w.found as *mut _ as isize),
                    )
                };
            }
            true.into()
        }
        let mut walk = Walk {
            pid,
            found: targets,
        };
        // SAFETY: the callback only touches `walk`, alive for the call.
        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::EnumWindows(
                Some(top),
                LPARAM(&mut walk as *mut Walk as isize),
            )
        };
        let targets = walk.found;
        // SAFETY: our own library, loaded here only to hand Windows its hook;
        // each hook is taken away once its thread has run it.
        unsafe {
            let module = LoadLibraryW(PCWSTR(path.as_ptr()))
                .map_err(|e| format!("can't open the engine ({e})"))?;
            let proc = GetProcAddress(module, windows::core::s!("VantaCallWndHook"))
                .ok_or("the engine has no hook")?;
            let proc: HOOKPROC = Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(
                    i32,
                    WPARAM,
                    LPARAM,
                ) -> windows::Win32::Foundation::LRESULT,
            >(proc));
            let msg = RegisterWindowMessageW(PCWSTR(msg_name.as_ptr()));
            {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(std::env::temp_dir().join("vanta-shell.log"))
                {
                    let list: Vec<u32> = targets.iter().map(|(t, _)| *t).collect();
                    let _ = writeln!(f, "host: hooking threads {list:?}");
                }
            }
            for (thread, window) in targets {
                let Ok(hook) = SetWindowsHookExW(WH_CALLWNDPROC, proc, Some(module.into()), thread)
                else {
                    continue;
                };
                let mut out = 0usize;
                SendMessageTimeoutW(
                    window,
                    msg,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    10_000,
                    Some(&mut out),
                );
                let _ = UnhookWindowsHookEx(hook);
            }
        }
        // The engine answers once it runs on the taskbar's thread; until
        // Explorer has built its taskbar it can't, and the caller tries
        // again later.
        for _ in 0..20 {
            if refresh() {
                return Ok(pid);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err("the taskbar isn't ready yet".into())
    }

    /// True once a loaded engine has found the taskbar's background.
    pub fn found() -> bool {
        use windows::Win32::System::Threading::SYNCHRONIZATION_SYNCHRONIZE;
        let name = wide(super::FOUND_EVENT);
        // SAFETY: opens the engine's event by name, if it exists.
        match unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
            Ok(ev) => {
                // SAFETY: our handle, closed so the event lives only with
                // the engine.
                let _ = unsafe { windows::Win32::Foundation::CloseHandle(ev) };
                true
            }
            Err(_) => false,
        }
    }

    /// Loads the engine and makes sure it reaches the taskbar: the engine
    /// only sees the taskbar while Explorer builds it, so when it is loaded
    /// into a taskbar already built it finds nothing — then Explorer starts
    /// over once and the engine is loaded as it builds the taskbar again.
    /// `restart` starts Explorer over (VANTA's own way).
    pub fn load_and_reach(dll: &std::path::Path, restart: impl Fn()) -> Result<u32, String> {
        let pid = inject(dll)?;
        for i in 0..60 {
            if found() {
                return Ok(pid);
            }
            // Arrived after the taskbar was built: a button that comes and
            // goes gives the engine a new element to start its walk from.
            if i == 10 {
                poke_taskbar();
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        restart();
        let start = std::time::Instant::now();
        let mut last = String::new();
        while start.elapsed() < std::time::Duration::from_secs(40) {
            match explorer_pid() {
                Some(p) if p != pid => match inject(dll) {
                    Ok(p) => {
                        // Explorer builds the taskbar a little after its
                        // XAML is up: give it time.
                        // The taskbar's XAML may come up on a thread that
                        // had no window yet: every new thread gets the hook.
                        for i in 0..250 {
                            if found() {
                                return Ok(p);
                            }
                            if i % 5 == 4 {
                                let _ = inject(dll);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        return Err("the engine didn't find the taskbar".into());
                    }
                    Err(e) => last = e,
                },
                _ => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        Err(format!("the taskbar didn't come back in time ({last})"))
    }

    /// Shows a window with a taskbar button for a moment, off screen, so
    /// the taskbar makes (and drops) a button.
    pub fn poke_taskbar() {
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
            RegisterClassW, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNOACTIVATE,
            WNDCLASSW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW,
        };
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // SAFETY: the default handling for our own window.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let class = wide("VantaTaskbarPoke");
        let title = wide("VANTA");
        // SAFETY: our own class and window, destroyed below; messages for it
        // are pumped meanwhile.
        unsafe {
            let Ok(module) = GetModuleHandleW(PCWSTR::null()) else {
                return;
            };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module.into(),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let Ok(h) = CreateWindowExW(
                WS_EX_APPWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                -32000,
                -32000,
                10,
                10,
                None,
                None,
                Some(module.into()),
                None,
            ) else {
                return;
            };
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_millis(900) {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            let _ = DestroyWindow(h);
        }
    }

    /// Tells a loaded engine to read the look again.
    pub fn refresh() -> bool {
        let name = wide(STYLE_EVENT);
        // SAFETY: opens the engine's event by name, if it exists.
        match unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(name.as_ptr())) } {
            // SAFETY: our handle, closed right after: a handle left open
            // would keep the event (and a dead engine) alive here.
            Ok(ev) => unsafe {
                let ok = SetEvent(ev).is_ok();
                let _ = windows::Win32::Foundation::CloseHandle(ev);
                ok
            },
            Err(_) => false,
        }
    }

    /// A REG_SZ under HKCU, without another crate.
    mod winreg_lite {
        use windows::core::PCWSTR;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, REG_SZ,
        };

        pub fn set(key: &str, name: &str, value: &str) -> bool {
            let k: Vec<u16> = key.encode_utf16().chain(Some(0)).collect();
            let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let v: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
            let mut h = HKEY::default();
            // SAFETY: strings alive for the calls; the key closed after.
            unsafe {
                if RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), &mut h).is_err() {
                    return false;
                }
                let bytes = std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), v.len() * 2);
                let ok = RegSetValueExW(h, PCWSTR(n.as_ptr()), None, REG_SZ, Some(bytes)).is_ok();
                let _ = RegCloseKey(h);
                ok
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::engine::{parse_rules, type_matches};

    #[test]
    fn rules_are_read() {
        let r = parse_rules(
            "// a comment\n\
             Taskbar.TaskbarBackground > Rectangle#BackgroundFill | Fill=#80FF0000\n\
             ExperienceToggleButton#LaunchListButton[AutomationProperties.AutomationId=StartButton] | Visibility=Collapsed\n\
             nonsense\n",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].chain.len(), 2);
        assert_eq!(r[0].chain[1].name, "BackgroundFill");
        assert_eq!(r[0].value, "#80FF0000");
        assert_eq!(
            r[1].chain[0].filter,
            Some((
                "AutomationProperties.AutomationId".into(),
                "StartButton".into()
            ))
        );
        assert!(type_matches("Taskbar.TaskListButton", "TaskListButton"));
        assert!(!type_matches("Taskbar.TaskListButtonX", "TaskListButton"));
    }
}
