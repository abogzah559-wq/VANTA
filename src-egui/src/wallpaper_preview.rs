//! The picture background, live, while it is framed or darkened.
//!
//! Handing Windows a new picture takes a moment and makes it fade the whole
//! desktop, so it can't follow a hand on a slider. While the framing or the
//! darkening moves, one window per screen sits behind the desktop icons and
//! draws the original picture cut and darkened as it is now; once the hand
//! stops, the finished picture goes to Windows (`picture_dim`) and these
//! windows go away when Windows shows it — the same pixels, so nothing
//! blinks.
//!
//! The windows live on a thread of their own with its own message loop; the
//! app only sends it what to show.

#![allow(unsafe_code)]

use std::sync::{mpsc, Arc, Mutex, OnceLock};

/// A picture, decoded once, as Windows draws it (BGRA, top row first).
pub struct Source {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Source {
    pub fn from_image(img: &image::DynamicImage) -> Self {
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        let mut bgra = rgba.into_raw();
        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        Self {
            width,
            height,
            bgra,
        }
    }
}

/// What one screen shows.
#[derive(Clone)]
pub struct Frame {
    /// The screen, in desktop pixels: left, top, right, bottom.
    pub screen: [i32; 4],
    pub source: Arc<Source>,
    /// The part of the picture shown, 0–1: left, top, right, bottom.
    pub crop: [f32; 4],
    /// How dark, 0 (as it is) to 0.9.
    pub dim: f32,
}

enum Msg {
    Show(Vec<Frame>),
    Hide,
}

struct Link {
    tx: mpsc::Sender<Msg>,
    thread: u32,
}

fn link() -> Option<&'static Mutex<Link>> {
    static LINK: OnceLock<Option<Mutex<Link>>> = OnceLock::new();
    LINK.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let (id_tx, id_rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("wallpaper-preview".into())
            .spawn(move || win::run(&rx, &id_tx))
            .ok()?;
        let thread = id_rx.recv().ok()?;
        Some(Mutex::new(Link { tx, thread }))
    })
    .as_ref()
}

fn send(msg: Msg) {
    let Some(link) = link() else {
        return;
    };
    let l = link
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.tx.send(msg).is_ok() {
        win::wake(l.thread);
    }
}

/// Shows these frames now (replacing what was shown).
pub fn show(frames: Vec<Frame>) {
    send(Msg::Show(frames));
}

/// Takes the preview away.
pub fn hide() {
    send(Msg::Hide);
}

#[cfg(windows)]
mod win {
    use super::{Frame, Msg, Source};
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::{mpsc, Arc};
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        AlphaBlend, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        CreateDIBSection, DeleteDC, DeleteObject, EndPaint, InvalidateRect, SelectObject,
        SetBrushOrgEx, SetStretchBltMode, StretchBlt, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, BLENDFUNCTION, COLORONCOLOR, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT,
        SRCCOPY,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, IsWindow, PostThreadMessageW, RegisterClassW, ShowWindow, TranslateMessage,
        CS_HREDRAW, CS_VREDRAW, MSG, SW_SHOWNOACTIVATE, WM_APP, WM_ERASEBKGND, WM_NCHITTEST,
        WM_PAINT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const WAKE: u32 = WM_APP + 7;
    const HTTRANSPARENT: isize = -1;

    /// A picture copied once into a bitmap GDI can draw from.
    struct Bitmap {
        dc: HDC,
        bmp: HBITMAP,
        old: HGDIOBJ,
        w: i32,
        h: i32,
    }

    impl Drop for Bitmap {
        fn drop(&mut self) {
            // SAFETY: objects created in `bitmap`, released once here.
            unsafe {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bmp.into());
                let _ = DeleteDC(self.dc);
            }
        }
    }

    fn dib(w: i32, h: i32) -> BITMAPINFO {
        BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                // Negative: the top row first.
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn bitmap(src: &Source) -> Option<Bitmap> {
        let (w, h) = (src.width as i32, src.height as i32);
        if w <= 0 || h <= 0 || src.bgra.len() < (w * h * 4) as usize {
            return None;
        }
        // SAFETY: a memory DC and a DIB section of exactly w*h*4 bytes, into
        // which the pixels are copied; both freed by `Bitmap`'s drop.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = dib(w, h);
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            std::ptr::copy_nonoverlapping(
                src.bgra.as_ptr(),
                bits.cast::<u8>(),
                (w * h * 4) as usize,
            );
            let old = SelectObject(dc, bmp.into());
            Some(Bitmap { dc, bmp, old, w, h })
        }
    }

    /// One black pixel, stretched over the picture to darken it.
    fn black() -> Option<Bitmap> {
        bitmap(&Source {
            width: 1,
            height: 1,
            bgra: vec![0, 0, 0, 255],
        })
    }

    struct Shown {
        frame: Frame,
        bitmap: Rc<Bitmap>,
    }

    thread_local! {
        static SHOWN: std::cell::RefCell<HashMap<isize, Shown>> =
            std::cell::RefCell::new(HashMap::new());
        static BLACK: Option<Bitmap> = black();
    }

    pub fn wake(thread: u32) {
        // SAFETY: a plain message to our own thread's queue.
        unsafe {
            let _ = PostThreadMessageW(thread, WAKE, WPARAM(0), LPARAM(0));
        }
    }

    fn paint(hwnd: HWND) {
        // SAFETY: the window's own paint cycle; every GDI object made here
        // is released before returning.
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (cw, ch) = (rc.right - rc.left, rc.bottom - rc.top);
            SHOWN.with(|shown| {
                let shown = shown.borrow();
                let Some(s) = shown.get(&(hwnd.0 as isize)) else {
                    return;
                };
                // Drawn off screen, then copied in one go: no half-drawn frame.
                let mem = CreateCompatibleDC(Some(hdc));
                let canvas = CreateCompatibleBitmap(hdc, cw.max(1), ch.max(1));
                let old = SelectObject(mem, canvas.into());
                // Fast while it moves; the finished picture is smooth anyway.
                SetStretchBltMode(mem, COLORONCOLOR);
                let _ = SetBrushOrgEx(mem, 0, 0, None);
                let b = &s.bitmap;
                let c = s.frame.crop;
                let sx = (c[0] * b.w as f32).round() as i32;
                let sy = (c[1] * b.h as f32).round() as i32;
                let sw = (((c[2] - c[0]) * b.w as f32).round() as i32).max(1);
                let sh = (((c[3] - c[1]) * b.h as f32).round() as i32).max(1);
                let _ = StretchBlt(mem, 0, 0, cw, ch, Some(b.dc), sx, sy, sw, sh, SRCCOPY);
                let alpha = (s.frame.dim.clamp(0.0, 0.9) * 255.0).round() as u8;
                if alpha > 0 {
                    BLACK.with(|k| {
                        if let Some(k) = k {
                            let blend = BLENDFUNCTION {
                                BlendOp: AC_SRC_OVER as u8,
                                BlendFlags: 0,
                                SourceConstantAlpha: alpha,
                                AlphaFormat: 0,
                            };
                            let _ = AlphaBlend(mem, 0, 0, cw, ch, k.dc, 0, 0, 1, 1, blend);
                        }
                    });
                }
                let _ = BitBlt(hdc, 0, 0, cw, ch, Some(mem), 0, 0, SRCCOPY);
                SelectObject(mem, old);
                let _ = DeleteObject(canvas.into());
                let _ = DeleteDC(mem);
            });
            let _ = EndPaint(hwnd, &ps);
        }
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            // Painted whole every time; no white flash first.
            WM_ERASEBKGND => LRESULT(1),
            // The desktop under it keeps every click.
            WM_NCHITTEST => LRESULT(HTTRANSPARENT),
            // SAFETY: the default handling for everything else.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn make_window(screen: [i32; 4]) -> Option<HWND> {
        // SAFETY: a class registered once on this thread (a second
        // registration fails harmlessly) and a plain popup window.
        unsafe {
            let inst = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(proc),
                hInstance: inst.into(),
                lpszClassName: w!("VantaWallpaperPreview"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                w!("VantaWallpaperPreview"),
                w!("VANTA wallpaper preview"),
                WS_POPUP,
                screen[0],
                screen[1],
                screen[2] - screen[0],
                screen[3] - screen[1],
                None,
                None,
                Some(inst.into()),
                None,
            )
            .ok()?;
            if !crate::win32_wallpaper::attach(hwnd.0 as isize) {
                let _ = DestroyWindow(hwnd);
                return None;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(hwnd)
        }
    }

    pub fn run(rx: &mpsc::Receiver<Msg>, id: &mpsc::Sender<u32>) {
        // SAFETY: plain thread query.
        let _ = id.send(unsafe { GetCurrentThreadId() });
        // One window per screen (by its rectangle), and the bitmaps of the
        // pictures in use, kept while the same picture stays.
        let mut windows: HashMap<[i32; 4], HWND> = HashMap::new();
        let mut bitmaps: Vec<(Arc<Source>, Rc<Bitmap>)> = Vec::new();
        let mut msg = MSG::default();
        // SAFETY: this thread's own message loop.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            if msg.hwnd.is_invalid() && msg.message == WAKE {
                // Only the latest wish matters.
                let Some(last) = rx.try_iter().last() else {
                    continue;
                };
                match last {
                    Msg::Hide => {
                        for (_, hwnd) in windows.drain() {
                            // SAFETY: windows this thread made.
                            unsafe {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                        SHOWN.with(|s| s.borrow_mut().clear());
                        bitmaps.clear();
                    }
                    Msg::Show(frames) => {
                        // Screens no longer shown go.
                        let keep: Vec<[i32; 4]> = frames.iter().map(|f| f.screen).collect();
                        windows.retain(|screen, hwnd| {
                            // SAFETY: a window this thread made, or one
                            // Explorer took down with its own (IsWindow).
                            let alive = unsafe { IsWindow(Some(*hwnd)) }.as_bool();
                            if !keep.contains(screen) || !alive {
                                // SAFETY: as above.
                                unsafe {
                                    let _ = DestroyWindow(*hwnd);
                                }
                                SHOWN.with(|s| s.borrow_mut().remove(&(hwnd.0 as isize)));
                                return false;
                            }
                            true
                        });
                        bitmaps
                            .retain(|(src, _)| frames.iter().any(|f| Arc::ptr_eq(src, &f.source)));
                        for frame in frames {
                            let bm =
                                match bitmaps.iter().find(|(s, _)| Arc::ptr_eq(s, &frame.source)) {
                                    Some((_, b)) => Rc::clone(b),
                                    None => {
                                        let Some(b) = bitmap(&frame.source) else {
                                            continue;
                                        };
                                        let b = Rc::new(b);
                                        bitmaps.push((Arc::clone(&frame.source), Rc::clone(&b)));
                                        b
                                    }
                                };
                            let hwnd = match windows.get(&frame.screen) {
                                Some(h) => *h,
                                None => {
                                    let Some(h) = make_window(frame.screen) else {
                                        continue;
                                    };
                                    windows.insert(frame.screen, h);
                                    h
                                }
                            };
                            SHOWN.with(|s| {
                                s.borrow_mut()
                                    .insert(hwnd.0 as isize, Shown { frame, bitmap: bm });
                            });
                            // SAFETY: our window; repainted whole.
                            unsafe {
                                let _ = InvalidateRect(Some(hwnd), None, false);
                            }
                        }
                    }
                }
                continue;
            }
            // SAFETY: standard dispatch of this thread's messages.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(not(windows))]
mod win {
    use super::Msg;
    use std::sync::mpsc;
    pub fn wake(_: u32) {}
    pub fn run(rx: &mpsc::Receiver<Msg>, id: &mpsc::Sender<u32>) {
        let _ = id.send(0);
        while rx.recv().is_ok() {}
    }
}
