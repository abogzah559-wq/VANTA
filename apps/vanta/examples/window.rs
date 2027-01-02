//! Development only: a plain window for the bar's tests, titled by its
//! first argument and filled with the colour of its second (`RRGGBB`).
//! Copies of it under other names are other apps to the bar: the tests of
//! `04` S1.5 hover across ten of them.
//!
//! A third argument makes it fill the main screen (`04` S1.10): `full`, a
//! borderless window as a game or a video in full screen shows; `exclusive`,
//! the same in DXGI's exclusive full screen once it is in front (its title
//! then ends in " exclusive"); `own`, an ordinary window in the screen's own
//! pixels.
//!
//! [`FILL_WITH`] gives it another colour, painted when it next shows;
//! [`HANG`] stops it answering.
#![allow(unsafe_code)]

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Texture2D, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_PRESENT, DXGI_SWAP_CHAIN_DESC,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, EndPaint, FillRect, InvalidateRect, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, LoadCursorW, PeekMessageW, PostQuitMessage, RegisterClassW,
    SetWindowTextW, TranslateMessage, CW_USEDEFAULT, IDC_ARROW, MSG, PM_REMOVE, SM_CXSCREEN,
    SM_CYSCREEN, WINDOW_EX_STYLE, WM_APP, WM_DESTROY, WM_PAINT, WM_QUIT, WNDCLASSW,
    WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};

static mut FILL: u32 = 0x00_80_80_80;
/// Its fill from now on: the message's first number, in GDI's order.
const FILL_WITH: u32 = WM_APP + 1;
/// It does not answer from now on, as a program that hangs.
const HANG: u32 = WM_APP + 2;

extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: this thread's own window; the paint structure lives through
    // the paint.
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut r = Default::default();
                let _ = GetClientRect(hwnd, &mut r);
                let brush = CreateSolidBrush(COLORREF(FILL));
                FillRect(dc, &r, brush);
                let _ = windows::Win32::Graphics::Gdi::DeleteObject(brush.into());
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            FILL_WITH => {
                FILL = wparam.0 as u32;
                let _ = InvalidateRect(Some(hwnd), None, true);
                LRESULT(0)
            }
            HANG => loop {
                std::thread::park();
            },
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

fn main() -> windows::core::Result<()> {
    let mut args = std::env::args().skip(1);
    let title = args.next().unwrap_or_default();
    if let Some(rgb) = args.next().and_then(|c| u32::from_str_radix(&c, 16).ok()) {
        // GDI's order: blue, green, red.
        let bgr = ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF);
        // SAFETY: set once, before the window exists.
        unsafe { FILL = bgr };
    }
    let how = args.next().unwrap_or_default();
    let full = how == "full" || how == "exclusive";
    // SAFETY: the class lives for the process; the window is this thread's.
    unsafe {
        if full || how == "own" {
            // The screen in its own pixels, as a game sees it.
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let instance = GetModuleHandleW(None)?;
        let class = w!("VantaTestWindow");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        });
        let (style, x, y, width, height) = if full {
            (
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            )
        } else {
            (
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                480,
                320,
            )
        };
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            &HSTRING::from(title.as_str()),
            style,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        if how == "exclusive" {
            return exclusive(hwnd, &title);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// DXGI's exclusive full screen on `hwnd` once it is in front: it presents
/// its fill each frame, and its title says when it is exclusive.
///
/// # Safety
/// `hwnd` is this thread's window.
unsafe fn exclusive(hwnd: HWND, title: &str) -> windows::core::Result<()> {
    let mut device = None;
    let mut context = None;
    // SAFETY: the outputs live through the call.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let (Some(device), Some(context)) = (device, context) else {
        return Err(windows::core::Error::from_thread());
    };
    // SAFETY: a plain factory.
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
    let desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        OutputWindow: hwnd,
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH.0 as u32,
    };
    let mut chain = None;
    // SAFETY: the description and output live through the call.
    unsafe { factory.CreateSwapChain(&device, &desc, &mut chain).ok()? };
    let Some(chain) = chain else {
        return Err(windows::core::Error::from_thread());
    };
    // SAFETY: set before the window existed and never again.
    let bgr = unsafe { FILL };
    let colour = [
        (bgr & 0xFF) as f32 / 255.0,
        ((bgr >> 8) & 0xFF) as f32 / 255.0,
        ((bgr >> 16) & 0xFF) as f32 / 255.0,
        1.0,
    ];
    let mut on = false;
    let mut msg = MSG::default();
    loop {
        // SAFETY: this thread's messages, the swap chain's own buffer and
        // view.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    let _ = chain.SetFullscreenState(false, None);
                    return Ok(());
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !on && GetForegroundWindow() == hwnd {
                on = chain.SetFullscreenState(true, None).is_ok();
                if on {
                    SetWindowTextW(hwnd, &HSTRING::from(format!("{title} exclusive")))?;
                }
            }
            let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut view = None;
            device.CreateRenderTargetView(&buffer, None, Some(&mut view))?;
            if let Some(view) = view {
                context.ClearRenderTargetView(&view, &colour);
            }
            let _ = chain.Present(1, DXGI_PRESENT(0));
        }
    }
}
