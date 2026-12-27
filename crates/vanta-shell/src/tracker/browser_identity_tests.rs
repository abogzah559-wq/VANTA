use super::*;
use windows::{
    core::w,
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_RelaunchCommand,
        System::Com::{
            CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT,
            COINIT_APARTMENTTHREADED,
        },
        UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetForegroundWindow, WS_POPUP},
    },
};

#[test]
fn late_browser_properties_refresh_identity_once_without_downgrading_on_missing_data(
) -> Result<(), Box<dyn std::error::Error>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: Balanced successful initialization on this test thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            // SAFETY: The test's own window, destroyed once.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }
    // Hidden owned window only; never opens a browser or activates user apps.
    // SAFETY: This test thread's own apartment, left by `Apartment`.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _apartment = Apartment;
    // SAFETY: A hidden window of the test's own, off screen.
    let window = Window(unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("VANTA late identity fixture"),
            WS_POPUP,
            -32000,
            -32000,
            1,
            1,
            None,
            None,
            None,
            None,
        )?
    });
    // SAFETY: Read-only query.
    let foreground = unsafe { GetForegroundWindow() };
    let program = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
    let hwnd = window.0 .0 as isize;
    let mut tracker = WindowTracker::default();
    tracker.app_ids.insert(hwnd, normalize_id(program));
    assert!(!tracker.refresh_browser(hwnd));
    // SAFETY: The property store of the test's own window.
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(window.0)? };
    let aumid = "Chrome.VantaLateIdentityFixture";
    let command = format!("\"{program}\" --profile-directory=\"Profile 1\"");
    // SAFETY: Writes only the test's own window's properties.
    unsafe {
        store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(aumid))?;
        store.SetValue(
            &PKEY_AppUserModel_RelaunchCommand,
            &PROPVARIANT::from(command.as_str()),
        )?;
    }
    let expected = crate::browser_profiles::Profile::from_command(program, aumid, &command)
        .ok_or("missing profile fixture")?
        .id();
    assert!(
        tracker.refresh_browser(hwnd),
        "late identity must request roster reconciliation"
    );
    assert_eq!(tracker.app_ids.get(&hwnd), Some(&expected));
    assert!(
        !tracker.refresh_browser(hwnd),
        "stable identity must not rebuild the roster"
    );
    // SAFETY: Clears the test's own window's property.
    unsafe {
        store.SetValue(&PKEY_AppUserModel_RelaunchCommand, &PROPVARIANT::default())?;
    }
    assert!(!tracker.refresh_browser(hwnd));
    assert_eq!(tracker.app_ids.get(&hwnd), Some(&expected));
    // SAFETY: Read-only query.
    assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    Ok(())
}
