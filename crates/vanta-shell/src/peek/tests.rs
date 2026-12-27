use super::*;
use windows::Win32::UI::WindowsAndMessaging::HWND_TOPMOST;

struct Owned(HWND);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the test's own window.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

#[test]
fn hover_dwell_has_one_attempt_and_cancels_on_exit_or_target_change() {
    let start = Instant::now();
    let mut dwell = Dwell::default();
    assert!(dwell.target(Some(1), start));
    assert_eq!(dwell.due_at(), Some(start + DWELL));
    assert_eq!(dwell.due(start + DWELL / 2), None);
    assert!(!dwell.target(Some(1), start + DWELL / 2));
    assert_eq!(dwell.due(start + DWELL), Some(1));
    assert_eq!(dwell.due_at(), None);
    // A failed or successful attempt must do no more work while stationary.
    assert_eq!(dwell.due(start + DWELL * 100), None);
    assert!(dwell.target(Some(2), start + DWELL));
    assert_eq!(dwell.due(start + DWELL), None);
    assert!(dwell.target(None, start + DWELL));
    assert_eq!(dwell.due_at(), None);
    assert_eq!(dwell.due(start + DWELL * 100), None);
    assert!(dwell.target(Some(2), start + DWELL * 100));
    assert_eq!(dwell.due(start + DWELL * 101), Some(2));
}

#[test]
fn minimized_placement_uses_its_own_monitor_work_area_and_tool_window_coordinates() {
    for info in [
        MONITORINFO {
            rcMonitor: RECT {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080,
            },
            rcWork: RECT {
                left: -1880,
                top: 30,
                right: 0,
                bottom: 1040,
            },
            ..Default::default()
        },
        MONITORINFO {
            rcMonitor: RECT {
                left: 0,
                top: -1200,
                right: 1600,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: -1170,
                right: 1600,
                bottom: 0,
            },
            ..Default::default()
        },
    ] {
        let normal = RECT {
            left: info.rcMonitor.left + 100,
            top: info.rcMonitor.top + 100,
            right: info.rcMonitor.left + 900,
            bottom: info.rcMonitor.top + 700,
        };
        assert_eq!(workspace_rect(normal, info, true), normal);
        let rect = workspace_rect(normal, info, false);
        assert_eq!(
            rect.left - normal.left,
            info.rcWork.left - info.rcMonitor.left
        );
        assert_eq!(rect.top - normal.top, info.rcWork.top - info.rcMonitor.top);
        assert_eq!(rect.right - rect.left, normal.right - normal.left);
    }
}

#[test]
#[ignore = "Own offscreen windows/DWM only; no user input, app activation or window changes"]
fn native_peek_releases_its_window_and_thumbnail_without_touching_sources() -> Result<()> {
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetGuiResources, GR_GDIOBJECTS, GR_USEROBJECTS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowRect, ShowWindow, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
        WS_OVERLAPPEDWINDOW,
    };
    // SAFETY: the test's own windows, destroyed by `Owned`.
    let source = Owned(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("VANTA peek test"),
            WS_OVERLAPPEDWINDOW,
            -32000,
            -32000,
            400,
            280,
            None,
            None,
            None,
            None,
        )?
    });
    // SAFETY: as above.
    let picker = Owned(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("STATIC"),
            w!("VANTA picker test"),
            WS_POPUP,
            -32000,
            -31500,
            216,
            152,
            None,
            None,
            None,
            None,
        )?
    });
    // SAFETY: the test's own windows.
    unsafe {
        let _ = ShowWindow(source.0, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(picker.0, SW_SHOWNOACTIVATE);
    }
    let rect = RECT {
        left: -32000,
        top: -32000,
        right: -31600,
        bottom: -31720,
    };
    drop(Preview::at(source.0 .0 as isize, picker.0, rect)?);
    // SAFETY: plain queries of this process.
    let resources = || unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
        )
    };
    let baseline = resources();
    for minimized in [false, true] {
        if minimized {
            // SAFETY: the test's own window.
            unsafe {
                let _ = ShowWindow(source.0, SW_SHOWMINNOACTIVE);
            }
        }
        let mut before = RECT::default();
        // SAFETY: the rectangle lives through the call.
        unsafe {
            GetWindowRect(source.0, &mut before)?;
        }
        for _ in 0..12 {
            let preview = Preview::at(source.0 .0 as isize, picker.0, rect)?;
            let hwnd = preview.hwnd;
            // SAFETY: plain queries.
            unsafe {
                assert!(IsWindowVisible(hwnd).as_bool());
                assert_eq!(
                    GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0,
                    WS_EX_NOACTIVATE.0
                );
                assert_ne!(GetForegroundWindow(), hwnd);
                assert_eq!(IsIconic(source.0).as_bool(), minimized);
            }
            let mut current = RECT::default();
            // SAFETY: the rectangle lives through the call.
            unsafe {
                GetWindowRect(source.0, &mut current)?;
            }
            assert_eq!(current, before);
            // SAFETY: the stand-in's own procedure, with a message it answers
            // without its arguments.
            let hit = unsafe { proc(hwnd, WM_NCHITTEST, WPARAM(0), LPARAM(0)) };
            assert_eq!(hit, LRESULT(HTTRANSPARENT as isize));
            drop(preview);
            // SAFETY: a plain query.
            assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        }
    }
    let after = resources();
    assert!(
        after.0 <= baseline.0 + 1,
        "USER handles grew: {baseline:?} -> {after:?}"
    );
    assert!(
        after.1 <= baseline.1 + 1,
        "GDI handles grew: {baseline:?} -> {after:?}"
    );
    // A closed HWND must fail cleanly and never activate another window.
    let raw = source.0;
    drop(source);
    assert!(Preview::show(raw.0 as isize, picker.0, None).is_err());
    Ok(())
}

#[test]
#[ignore = "Briefly shows two small owned test windows and samples only their pixels; never activates user apps"]
fn native_peek_pixels_follow_the_source_without_a_capture_or_repaint_loop() -> Result<()> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::{
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{
                FillRect, GetDC, GetPixel, GetStockObject, MonitorFromPoint, ReleaseDC,
                BLACK_BRUSH, HBRUSH, MONITOR_DEFAULTTOPRIMARY, WHITE_BRUSH,
            },
        },
        UI::WindowsAndMessaging::{ShowWindow, WindowFromPoint, SW_SHOWNOACTIVATE, WINDOW_STYLE},
    };
    struct Dpi(DPI_AWARENESS_CONTEXT);
    impl Drop for Dpi {
        fn drop(&mut self) {
            // SAFETY: gives the thread back the awareness it had.
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
    // SAFETY: this thread's own awareness, given back by `Dpi`.
    let _dpi =
        Dpi(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) });
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure lives through the call.
    if !unsafe {
        GetMonitorInfoW(
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
            &mut info,
        )
    }
    .as_bool()
    {
        return Err(fail("monitor"));
    }
    let left = info.rcMonitor.left + 48;
    let top = info.rcMonitor.top + 80;
    // SAFETY: the test's own windows, destroyed by `Owned`.
    let source = Owned(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("STATIC"),
            w!(""),
            WS_POPUP | WINDOW_STYLE(6),
            left,
            top,
            100,
            70,
            None,
            None,
            None,
            None,
        )?
    });
    // SAFETY: as above.
    let picker = Owned(unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            left,
            top + 100,
            100,
            70,
            None,
            None,
            None,
            None,
        )?
    });
    // SAFETY: the test's own windows.
    unsafe {
        let _ = ShowWindow(source.0, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(picker.0, SW_SHOWNOACTIVATE);
    }
    let rect = RECT {
        left: left + 150,
        top,
        right: left + 250,
        bottom: top + 70,
    };
    // Test binaries can inherit STARTUPINFO(SW_HIDE). Unlike the first
    // ShowWindow call, SetWindowPos(SHOWWINDOW) cannot silently honor that
    // launch flag instead of showing our source.
    // SAFETY: the test's own window.
    unsafe {
        SetWindowPos(
            source.0,
            Some(HWND_TOPMOST),
            left,
            top,
            100,
            70,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )?;
    }
    // SAFETY: a plain query.
    assert!(unsafe { IsWindowVisible(source.0) }.as_bool());
    let _preview = Preview::at(source.0 .0 as isize, picker.0, rect)?;
    let sample = || {
        // SAFETY: the screen's DC, released at once.
        unsafe {
            let dc = GetDC(None);
            let color = GetPixel(dc, rect.left + 50, rect.top + 35);
            let _ = ReleaseDC(None, dc);
            color.0
        }
    };
    // Only repaint our own source; the same DWM relationship must deliver
    // both colors itself without an update call on the preview.
    for (brush, expected) in [(WHITE_BRUSH, 0x00ff_ffff), (BLACK_BRUSH, 0)] {
        // SAFETY: the test's own window's DC, released at once.
        unsafe {
            let dc = GetDC(Some(source.0));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 70,
                },
                HBRUSH(GetStockObject(brush).0),
            );
            let _ = ReleaseDC(Some(source.0), dc);
        }
        let until = Instant::now() + Duration::from_millis(500);
        loop {
            // SAFETY: waits for DWM's next frame.
            unsafe {
                DwmFlush()?;
            }
            if sample() == expected {
                break;
            }
            if Instant::now() >= until {
                // SAFETY: a plain query.
                let hit = unsafe {
                    WindowFromPoint(POINT {
                        x: left + 50,
                        y: top + 35,
                    })
                };
                panic!(
                    "preview pixels did not follow source: {:x} != {expected:x}; hit={hit:?} expected={:?}; pos={left},{top}",
                    sample(),
                    source.0
                );
            }
        }
    }
    Ok(())
}
