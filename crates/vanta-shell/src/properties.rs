//! An app's "Properties", as Windows' own taskbar shows them: of the
//! shortcut it is pinned with, and without one of its program.
//!
//! Windows' File Explorer shows them, asked through its own objects
//! (`Shell.Application`): what other programs add to those pages is loaded
//! there and not here, and they stay when VANTA goes.

// `allow(unsafe_code)`: File Explorer and the packages are asked through COM
// and Win32, with no safe wrapper.
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use windows::core::{Interface, BSTR, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, E_FAIL};
use windows::Win32::Storage::Packaging::Appx::{
    GetPackagePathByFullName, GetPackagesByPackageFamily,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
    ShellWindows, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};

use crate::tracker::{self, APPS_FOLDER};
use crate::{browser_profiles, pins};

/// The file whose properties the app `id` has: its shortcut, or else its
/// program; `running` is a program that runs as it, if one does.
///
/// Requires COM to be initialized on the calling thread.
#[must_use]
pub fn file_of(id: &str, running: Option<String>) -> Option<PathBuf> {
    if tracker::is_shortcut(id) {
        return Some(PathBuf::from(id));
    }
    let link = pins::shortcut_for_program(id).map(PathBuf::from);
    let program = || {
        if let Some(aumid) = id.strip_prefix(APPS_FOLDER) {
            return running.map(PathBuf::from).or_else(|| packaged(aumid));
        }
        if browser_profiles::is_profile(id) {
            return browser_profiles::program(id).map(|p| PathBuf::from(p.as_ref()));
        }
        Some(PathBuf::from(id))
    };
    link.or_else(program).filter(|file| file.exists())
}

/// The program of the packaged app `aumid` (`family!application`).
fn packaged(aumid: &str) -> Option<PathBuf> {
    let (family, application) = aumid.split_once('!')?;
    let folder = installed(family)?;
    let manifest = std::fs::read_to_string(folder.join("AppxManifest.xml")).ok()?;
    Some(folder.join(executable(&manifest, application)?))
}

/// The program a package's `manifest` names for `application`.
fn executable(manifest: &str, application: &str) -> Option<String> {
    let attribute = |tag: &str, name: &str| {
        let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        tag[at..].split('"').next().map(str::to_owned)
    };
    manifest
        .split("<Application")
        .skip(1)
        // Not `<Applications>`.
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .filter_map(|rest| rest.split('>').next())
        .map(|tag| tag.replace(['\r', '\n', '\t'], " "))
        .find(|tag| attribute(tag, "Id").is_some_and(|id| id == application))
        .and_then(|tag| attribute(&tag, "Executable"))
}

/// Where the package `family` is installed for this user.
fn installed(family: &str) -> Option<PathBuf> {
    let family = HSTRING::from(family);
    // SAFETY: each call is asked for its sizes first and then given buffers
    // of those; the names it gives point into `text`, which outlives them.
    unsafe {
        let (mut count, mut len) = (0u32, 0u32);
        let asked = GetPackagesByPackageFamily(&family, &mut count, None, &mut len, None);
        if asked != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut text = vec![0u16; len as usize];
        GetPackagesByPackageFamily(
            &family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut len,
            Some(PWSTR(text.as_mut_ptr())),
        )
        .ok()
        .ok()?;
        let full = PCWSTR(names.first()?.0);
        let mut len = 0u32;
        let _ = GetPackagePathByFullName(full, &mut len, None);
        let mut path = vec![0u16; len as usize];
        let read = GetPackagePathByFullName(full, &mut len, Some(PWSTR(path.as_mut_ptr())));
        (read == ERROR_SUCCESS).then(|| {
            let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
            PathBuf::from(String::from_utf16_lossy(&path[..len]))
        })
    }
}

/// Shows the properties of `file`: asks File Explorer, the one that is the
/// desktop. Off the UI thread, with COM initialized.
///
/// # Errors
/// When it could not.
pub fn show(file: &Path) -> windows::core::Result<()> {
    let (Some(folder), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(E_FAIL.into());
    };
    let text = |s: &std::ffi::OsStr| BSTR::from(s.to_string_lossy().as_ref());
    // SAFETY: COM calls on objects that live through them, each given what
    // it takes.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let mut window = 0;
        let (desktop, none) = (VARIANT::from(0i32), VARIANT::default());
        let found =
            windows.FindWindowSW(&desktop, &none, SWC_DESKTOP, &mut window, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = found
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view: IDispatch = browser
            .QueryActiveShellView()?
            .GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch = view.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        let item = shell
            .NameSpace(&VARIANT::from(text(folder.as_os_str())))?
            .ParseName(&text(name))?;
        item.InvokeVerb(&VARIANT::from(BSTR::from("properties")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_s_manifest_names_its_program() {
        let manifest = r#"<Package><Applications>
            <Application Id="Other" Executable="Other.exe" EntryPoint="x">
            </Application>
            <Application
                Executable="Notes\Notes.exe"
                Id="App">
            </Application></Applications></Package>"#;
        let of = |id| executable(manifest, id);
        assert_eq!(of("App").as_deref(), Some(r"Notes\Notes.exe"));
        assert_eq!(of("Other").as_deref(), Some("Other.exe"));
        assert_eq!(of("None"), None);
    }

    /// A program without a shortcut is itself; a shortcut is the shortcut;
    /// what is not there has none.
    #[test]
    fn an_app_s_file_is_its_shortcut_or_its_program() {
        let this = std::env::current_exe().unwrap();
        let id = tracker::normalize_id(&this.to_string_lossy());
        let found = file_of(&id, None).unwrap();
        assert_eq!(tracker::normalize_id(&found.to_string_lossy()), id);
        let link = r"C:\somewhere\app.lnk";
        assert_eq!(file_of(link, None), Some(PathBuf::from(link)));
        assert_eq!(file_of(r"c:\no-such-folder\x.exe", None), None);
    }

    /// File Explorer shows the properties of a program, a shortcut and a
    /// packaged app's program, in front. In the lab VM:
    /// `cargo test -p vanta-shell --lib vm_file_explorer -- --ignored`.
    #[test]
    #[ignore = "opens windows; run by hand in a VM"]
    fn vm_file_explorer_shows_the_properties() {
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
            PostMessageW, WM_CLOSE,
        };
        assert_eq!(std::env::var("VANTA_VM").as_deref(), Ok("1"), "VM only");
        // SAFETY: a new test thread enters COM; plain queries of windows, and
        // a message to the one the test had opened.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let owner = |w| {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                pid
            };
            let explorer = owner(GetShellWindow());
            let root = std::env::var("SystemRoot").unwrap();
            let start = std::env::var("ProgramData").unwrap();
            let start = PathBuf::from(start).join(r"Microsoft\Windows\Start Menu\Programs");
            let link = std::fs::read_dir(start)
                .unwrap()
                .filter_map(|e| Some(e.ok()?.path()))
                .find(|p| tracker::is_shortcut(&p.to_string_lossy()))
                .expect("a shortcut in the Start menu");
            let notes = "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App";
            let files = [
                PathBuf::from(format!(r"{root}\System32\charmap.exe")),
                link,
                packaged(notes).expect("Notepad's package"),
            ];
            for file in files {
                show(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
                let stem = file.file_stem().unwrap().to_string_lossy().to_lowercase();
                let at = Instant::now();
                let shown = loop {
                    let front = GetForegroundWindow();
                    let mut class = [0u16; 16];
                    let len = GetClassNameW(front, &mut class).max(0) as usize;
                    let title = tracker::title(front.0 as isize).to_lowercase();
                    if String::from_utf16_lossy(&class[..len]) == "#32770"
                        && owner(front) == explorer
                        && title.contains(&stem)
                    {
                        break front;
                    }
                    assert!(
                        at.elapsed() < Duration::from_secs(15),
                        "{}: in front is {title:?}",
                        file.display()
                    );
                    std::thread::sleep(Duration::from_millis(50));
                };
                println!("{}: {} ms", file.display(), at.elapsed().as_millis());
                PostMessageW(Some(shown), WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    /// Windows' own Settings is registered on every Windows.
    #[test]
    fn a_packaged_app_s_program_is_found() {
        let id =
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
        let Some(found) = packaged(id) else {
            eprintln!("no Settings here");
            return;
        };
        assert!(found.exists(), "{}", found.display());
    }
}
