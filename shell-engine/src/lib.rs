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

    /// Windows.UI.Xaml.Media.VisualTreeHelper's static side (only the
    /// tree walk is used; the first four keep their slots).
    #[interface("24B935E3-52C7-4141-8BAC-A73D06130569")]
    unsafe trait IVisualTreeHelperStatics: windows::core::IUnknown {
        // IInspectable's three, keeping their slots.
        unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
        unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
        unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
        unsafe fn FindElementsInHostCoordinatesPoint(
            &self,
            point: u64,
            subtree: *mut c_void,
            out: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn FindElementsInHostCoordinatesRect(
            &self,
            rect: *const c_void,
            subtree: *mut c_void,
            out: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn FindAllElementsInHostCoordinatesPoint(
            &self,
            point: u64,
            subtree: *mut c_void,
            hidden: u8,
            out: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn FindAllElementsInHostCoordinatesRect(
            &self,
            rect: *const c_void,
            subtree: *mut c_void,
            hidden: u8,
            out: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn GetChild(
            &self,
            reference: *mut c_void,
            index: i32,
            out: *mut *mut c_void,
        ) -> HRESULT;
        unsafe fn GetChildrenCount(&self, reference: *mut c_void, out: *mut i32) -> HRESULT;
        unsafe fn GetParent(&self, reference: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    }

    const IID_DEPENDENCY_OBJECT: GUID = GUID::from_u128(0x5c526665_f60e_4912_af59_5fe0680f089d);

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
        /// When the tree was last walked by hand (see `walk_for_targets`).
        walked: Option<std::time::Instant>,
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

    /// The value (as text) of property `name` on element `handle`.
    fn property_value(vts: &IVisualTreeService, handle: u64, name: &str) -> Option<String> {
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
                if found.is_none() && v.property_name == name {
                    found = Some(v.value.to_string());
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

    /// The taskbar's background rectangles, found by walking the XAML tree
    /// from `start` up to its root and down again. Needed when the engine
    /// arrives after the taskbar was built: Windows then reports only new
    /// elements, so any new one inside the taskbar leads to the rest.
    /// Runs on the XAML thread (the callback's).
    fn walk_for_targets(
        vts: &IVisualTreeService,
        diag: &IXamlDiagnostics,
        start: u64,
    ) -> Vec<(u64, String)> {
        use windows::core::{IInspectable, IUnknown};
        let mut found = Vec::new();
        // SAFETY: COM calls on this thread's XAML objects; every pointer
        // handed back is owned (wrapped, so released when dropped).
        unsafe {
            let Ok(statics) =
                windows::Win32::System::WinRT::RoGetActivationFactory::<IVisualTreeHelperStatics>(
                    &windows::core::HSTRING::from("Windows.UI.Xaml.Media.VisualTreeHelper"),
                )
            else {
                log("walk: no VisualTreeHelper");
                return found;
            };
            let mut p = std::ptr::null_mut();
            let hr = diag.GetIInspectableFromHandle(start, &mut p);
            if hr.is_err() || p.is_null() {
                log(&format!("walk: no object for the handle (0x{:08x})", hr.0));
                return found;
            }
            let obj = IUnknown::from_raw(p);
            let as_dep = |u: &IUnknown| -> Option<IUnknown> {
                let mut d = std::ptr::null_mut();
                u.query(&IID_DEPENDENCY_OBJECT, &mut d).ok().ok()?;
                (!d.is_null()).then(|| IUnknown::from_raw(d))
            };
            let Some(mut cur) = as_dep(&obj) else {
                log("walk: not a dependency object");
                return found;
            };
            log("walk: climbing");
            for _ in 0..200 {
                let mut parent = std::ptr::null_mut();
                if statics.GetParent(cur.as_raw(), &mut parent).is_err() || parent.is_null() {
                    break;
                }
                cur = IUnknown::from_raw(parent);
            }
            log("walk: at the root");
            let mut stack = vec![cur];
            let mut seen = 0;
            while let Some(o) = stack.pop() {
                seen += 1;
                if seen > 20_000 {
                    break;
                }
                if seen % 200 == 1 {
                    log(&format!("walk: {seen} so far, {} queued", stack.len()));
                }
                if let Ok(insp) = o.cast::<IInspectable>() {
                    let class = insp
                        .GetRuntimeClassName()
                        .map(|c| c.to_string())
                        .unwrap_or_default();
                    if seen < 40 {
                        log(&format!("walk: {class}"));
                    }
                    if class.ends_with(".Shapes.Rectangle") {
                        log("walk: a rectangle");
                        let mut h = 0u64;
                        if diag
                            .GetHandleFromIInspectable(insp.as_raw(), &mut h)
                            .is_ok()
                            && h != 0
                        {
                            if let Some(name) = property_value(vts, h, "Name") {
                                if name == "BackgroundFill" || name == "BackgroundStroke" {
                                    found.push((h, name));
                                }
                            }
                        }
                    }
                }
                let mut n = 0i32;
                if statics.GetChildrenCount(o.as_raw(), &mut n).is_err() {
                    continue;
                }
                for i in 0..n {
                    let mut c = std::ptr::null_mut();
                    if statics.GetChild(o.as_raw(), i, &mut c).is_ok() && !c.is_null() {
                        stack.push(IUnknown::from_raw(c));
                    }
                }
            }
            log(&format!("walk: {seen} elements, {} found", found.len()));
        }
        found
    }

    /// The walk asked for by the callback: engine and start element.
    static PENDING: Mutex<Option<(usize, u64)>> = Mutex::new(None);

    /// Runs the walk asked for by the callback, on the taskbar's thread.
    unsafe extern "system" fn walk_later(
        _: windows::Win32::Foundation::HWND,
        _: u32,
        id: usize,
        _: u32,
    ) {
        // SAFETY: our own thread timer.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id) };
        let _ = std::panic::catch_unwind(|| {
            let Some((idx, start)) = PENDING
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            else {
                return;
            };
            let (vts, diag) = {
                let guard = ENGINES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(e) = guard.get(idx) else { return };
                let Some(d) = e.diag.clone() else { return };
                (e.vts.clone(), d)
            };
            let found = walk_for_targets(&vts, &diag, start);
            let mut guard = ENGINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(e) = guard.get_mut(idx) {
                for (h, n) in found {
                    let ok = add_target(e, h, false);
                    log(&format!("target {n} (walk): {ok}"));
                }
            }
        });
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
    fn apply_all(engines: &[Engine]) {
        let style = style();
        let on = see_through(&style);
        for e in engines {
            apply_xaml(&e.vts, &e.targets, on);
        }
        apply_accent(if on { &style } else { "normal" });
    }

    #[implement(IVisualTreeServiceCallback)]
    struct Watcher {
        /// Which engine (XAML thread) this watcher reports for.
        idx: usize,
    }

    impl IVisualTreeServiceCallback_Impl for Watcher_Impl {
        unsafe fn OnVisualTreeChange(
            &self,
            _relation: ParentChildRelation,
            element: VisualElement,
            mutation: i32,
        ) -> HRESULT {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let name = text(element.name);
                static FIRST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let ty = text(element.type_name);
                if FIRST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12
                    || (ty.starts_with("Taskbar.")
                        && FIRST.load(std::sync::atomic::Ordering::Relaxed) < 60)
                {
                    // SAFETY: no arguments.
                    let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
                    log(&format!(
                        "tree[{}] on os thread {tid}: {} {}",
                        self.idx,
                        text(element.type_name),
                        name
                    ));
                }
                if name != "BackgroundFill" && name != "BackgroundStroke" {
                    // Arrived late: a new element leads to the taskbar.
                    // Only an element of the taskbar itself leads there.
                    if mutation != 0 || !ty.starts_with("Taskbar.") {
                        return;
                    }
                    let mut guard = ENGINES
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let Some(e) = guard.get_mut(self.idx) else {
                        return;
                    };
                    let due = e.targets.is_empty()
                        && e.walked.is_none_or(|t| t.elapsed().as_millis() > 500);
                    if !due || e.diag.is_none() {
                        return;
                    }
                    log(&format!("walk from {ty} {name}"));
                    e.walked = Some(std::time::Instant::now());
                    drop(guard);
                    // Not inside the tree's own change: a moment later, once
                    // the taskbar's thread is back in its message loop.
                    *PENDING
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((self.idx, element.handle));
                    // SAFETY: a thread timer; its callback runs on this thread.
                    unsafe {
                        windows::Win32::UI::WindowsAndMessaging::SetTimer(
                            None,
                            0,
                            80,
                            Some(walk_later),
                        )
                    };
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
                    walked: None,
                });
                all.len() - 1
            };
            // Advising from the XAML thread itself would deadlock.
            struct SendVts(IVisualTreeService);
            // SAFETY: free-threaded, see `Engine`.
            unsafe impl Send for SendVts {}
            let v = SendVts(vts);
            std::thread::spawn(move || {
                let v = v;
                let cb: IVisualTreeServiceCallback = Watcher { idx }.into();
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
                            walked: None,
                        })
                        .collect();
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply_all(&copy)));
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
    fn start_here() -> bool {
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
            for k in 1..=50 {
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
                // ERROR_NOT_FOUND: this thread has no XAML (yet).
                if r.0 as u32 == 0x8007_0490 {
                    return false;
                }
                if r.0 as u32 != 0x8007_00b7 {
                    break;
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
