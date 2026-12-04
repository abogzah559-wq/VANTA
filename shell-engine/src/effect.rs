//! The window effect behind the taskbar: what shows through once its XAML
//! background is see-through (clear, blur or acrylic), or Windows' own.
use crate::util::{reg_text, wide};
use std::ffi::c_void;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW};

/// The look chosen in VANTA: normal, clear, blur or acrylic.
pub(crate) fn style() -> String {
    reg_text("TaskbarStyle").unwrap_or_else(|| "normal".into())
}

pub(crate) fn see_through(style: &str) -> bool {
    matches!(style, "clear" | "blur" | "acrylic")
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
pub(crate) fn apply_accent(style: &str) {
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
        let Some(f) = GetProcAddress(m, windows::core::s!("SetWindowCompositionAttribute")) else {
            return;
        };
        let set: SetWca = std::mem::transmute(f);
        let mut found: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(each), LPARAM(&mut found as *mut Vec<HWND> as isize));
        if state == 0 {
            // Windows' own look: the taskbar is asked to lay its own
            // backdrop again (an empty effect would draw it black on
            // Windows 11).
            for h in found {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(h),
                    0x0320, // WM_DWMCOLORIZATIONCOLORCHANGED
                    windows::Win32::Foundation::WPARAM(0),
                    LPARAM(0),
                );
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(h),
                    0x031A, // WM_THEMECHANGED
                    windows::Win32::Foundation::WPARAM(0),
                    LPARAM(0),
                );
            }
            return;
        }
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

/// Lays the chosen window effect (the XAML itself is styled by rules).
pub(crate) fn apply_chosen() {
    let style = style();
    let on = see_through(&style);
    apply_accent(if on { &style } else { "normal" });
}
