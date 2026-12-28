use super::*;

const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

#[test]
fn installed_web_app_arguments_are_distinct_from_profiles_and_url_text() {
    let app = "abcdefghijklmnopabcdefghijklmnop";
    for arguments in [
        format!("--profile-directory=Default --app-id={app}"),
        format!("--profile-directory=\"Profile 1\" \"--app-id={app}\""),
        format!("--app-id={}", app.to_ascii_uppercase()),
        format!(
            "--app-id={app} --profile-directory=Default --app-launch-source=4 --source-shortcut-location=desktop"
        ),
    ] {
        assert!(web_app_arguments(&arguments), "rejected {arguments}");
    }
    for arguments in [
        "--profile-directory=Default".to_owned(),
        format!("https://example.com/?--app-id={app}"),
        format!("--title=--app-id={app}"),
        "--app-id=".into(),
        "--app-id=invalid".into(),
        "--app-id=zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz".into(),
        format!("--app-id={app} --app-id={app}"),
        format!("--app-id={app}\0"),
        "x".repeat(MAX_TEXT + 1),
        format!("{} --app-id={app}", "--extra ".repeat(16)),
    ] {
        assert!(!web_app_arguments(&arguments));
    }
}

fn profile(directory: &str) -> Profile {
    Profile {
        executable: CHROME.to_lowercase(),
        aumid: format!("Chrome.{directory}"),
        directory: directory.into(),
        user_data: String::new(),
    }
}

#[test]
fn profile_ids_separate_profiles_and_survive_round_trip() {
    let personal = profile("Default");
    let work = profile("Profile 1");
    assert_ne!(personal.id(), work.id());
    assert_eq!(Profile::parse(&personal.id()), Some(personal));
    assert_eq!(Profile::parse(&work.id()), Some(work));
}

#[test]
fn unicode_and_custom_user_data_relaunch_without_switch_injection() {
    let command = format!(
        "{} --profile-directory={} --user-data-dir={}",
        quote(CHROME),
        quote("Work 日本語"),
        quote("C:\\Profiles & work\\")
    );
    let Some(profile) = Profile::from_command(CHROME, "Chrome.Work", &command) else {
        panic!("valid custom profile rejected")
    };
    let reconstructed = format!("{} {}", quote(&profile.executable), profile.arguments());
    assert_eq!(
        Profile::from_command(&profile.executable, profile.aumid(), &reconstructed),
        Some(profile.clone())
    );
    assert_eq!(Profile::parse(&profile.id()), Some(profile));
}

#[test]
fn desktop_provenance_does_not_change_profile_identity_or_relaunch() {
    let normal = profile("Profile 1");
    let command = format!(
        "{} {} --source-shortcut-location=desktop",
        quote(CHROME),
        normal.arguments()
    );
    let Some(desktop) = Profile::from_command(CHROME, normal.aumid(), &command) else {
        panic!("valid desktop profile rejected")
    };
    assert_eq!(desktop.id(), normal.id());
    assert!(!desktop.arguments().contains("source-shortcut"));
}

#[test]
fn reject_other_programs_web_apps_guest_and_unsafe_launch_destinations() {
    for command in [
        r#""C:\Windows\System32\cmd.exe" --profile-directory=Default"#.to_string(),
        format!(
            "{} --profile-directory=Default --app-id=abcdef",
            quote(CHROME)
        ),
        format!("{} --profile-directory=Default --guest", quote(CHROME)),
        format!("{} --profile-directory=Default --incognito", quote(CHROME)),
        format!(
            "{} --profile-directory=Default --remote-debugging-port=9222",
            quote(CHROME)
        ),
        format!(
            "{} --profile-directory=Default https://example.com",
            quote(CHROME)
        ),
        format!(
            "{} --profile-directory=Default --profile-directory=Other",
            quote(CHROME)
        ),
        format!("{} --profile-directory=../Default", quote(CHROME)),
        format!(
            r#"{} --profile-directory=Default --user-data-dir="\\server\share""#,
            quote(CHROME)
        ),
    ] {
        assert!(
            Profile::from_command(CHROME, "Chrome", &command).is_none(),
            "accepted {command}"
        );
    }
    assert!(Profile::from_command(
        r"C:\Browser\firefox.exe",
        "Firefox",
        r#""C:\Browser\firefox.exe" --profile-directory=Default"#
    )
    .is_none());
    assert!(Profile::parse("vanta:browser-profile:zz/00/00/").is_none());
    assert!(icon_location(r"\\server\icon.ico,0").is_none());
    assert!(icon_location(r"C:\icon.ico:stream,0").is_none());
}

#[test]
fn chromium_browsers_use_the_same_public_contract_when_available() {
    for executable in [
        r"C:\Browser\msedge.exe",
        r"C:\Browser\brave.exe",
        r"C:\Browser\vivaldi.exe",
        r"C:\Browser\chromium.exe",
    ] {
        let command = format!("{} --profile-directory=Default", quote(executable));
        let Some(profile) = Profile::from_command(executable, "Browser.Default", &command) else {
            panic!("valid browser profile rejected")
        };
        assert_eq!(
            program(&profile.id()).as_deref(),
            Some(executable.to_lowercase().as_str())
        );
    }
}

/// Nothing is known of a profile yet: it has its browser's name, and only
/// one beside the default is told apart.
#[test]
fn a_profile_nothing_is_known_of_has_its_browser_s_name() {
    let name = |directory: &str| looks(&profile(directory).id(), None).map(|l| l.name);
    assert_eq!(name("Default").as_deref(), Some("Google Chrome"));
    assert_eq!(
        name("Profile 7").as_deref(),
        Some("Google Chrome — Profile 7")
    );
    assert_eq!(looks(CHROME, None), None);
}

/// The bar reads a profile's icon again when it changed, not at every look
/// at its window.
#[test]
fn a_profile_changes_only_when_its_name_or_icon_does() {
    let id = profile("Changes fixture").id();
    let told = |name: &str| {
        remember(Visual {
            id: id.clone(),
            name: name.into(),
            icon: String::new(),
        });
        metadata().lock().is_ok_and(|mut m| {
            let at = m.changed.iter().position(|c| *c == id);
            at.map(|at| m.changed.remove(at)).is_some()
        })
    };
    assert!(told("Home"));
    assert!(!told("Home"));
    assert!(told("Work"));
}

#[test]
fn saved_cosmetic_metadata_cannot_select_another_profile() -> Result<(), Box<dyn std::error::Error>>
{
    let folder = std::env::temp_dir().join(format!(
        "vanta-profile-cache-{}-{}",
        std::process::id(),
        TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&folder)?;
    let id = profile("Isolated cache fixture").id();
    let wrong = Visual {
        id: profile("Other fixture").id(),
        name: "Other".into(),
        icon: "".into(),
    };
    fs::write(visual_path(&id, &folder), serde_json::to_vec(&wrong)?)?;
    assert!(visual(&id, &folder).is_none());
    let correct = Visual {
        id: id.clone(),
        name: "Work".into(),
        icon: "".into(),
    };
    remember(correct.clone());
    assert_eq!(visual(&id, &folder), Some(correct.clone()));
    assert_eq!(
        serde_json::from_slice::<Visual>(&fs::read(visual_path(&id, &folder))?)?,
        correct
    );
    fs::remove_dir_all(folder)?;
    Ok(())
}

#[test]
fn native_profile_shortcuts_keep_their_identity_after_the_source_is_removed(
) -> Result<(), Box<dyn std::error::Error>> {
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, StructuredStorage::PROPVARIANT, COINIT_APARTMENTTHREADED,
    };
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: pairs the `CoInitializeEx` below, on the same thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
    // SAFETY: COM on this test's thread, undone by `Apartment`.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _apartment = Apartment;
    let folder = std::env::temp_dir().join(format!(
        "vanta-profile-shortcut-{}-{}",
        std::process::id(),
        TEMPORARY.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&folder)?;
    // A TEMP may be spelled short (RUNNER~1). IShellLink::GetPath returns the
    // expanded target, as a running browser does. Prepare the same spelling
    // before deriving the expected ID; keep all identity assertions exact.
    let mut expanded = vec![0u16; MAX_TEXT];
    // SAFETY: `expanded` is ours and its length is given.
    let count = unsafe {
        windows::Win32::Storage::FileSystem::GetLongPathNameW(
            &HSTRING::from(folder.as_os_str()),
            Some(&mut expanded),
        )
    } as usize;
    if count == 0 || count >= expanded.len() {
        return Err("shortcut fixture's long path unavailable".into());
    }
    let folder = PathBuf::from(String::from_utf16(&expanded[..count])?);
    // Empty fixture is never executed; only its path's existence is checked.
    let executable = folder.join("chrome.exe");
    fs::write(&executable, [])?;
    let source = folder.join("Work profile.lnk");
    let picture = folder.join("Work profile.ico");
    fs::write(&picture, [])?;
    let program = executable.to_string_lossy();
    let command = format!(
        "{} --profile-directory={} --source-shortcut-location=desktop",
        quote(&program),
        quote("Profile 1")
    );
    let selected = Profile::from_command(&program, "Chrome.ShortcutFixture", &command)
        .ok_or("shortcut fixture")?;
    // SAFETY: a shell link object of this thread's apartment.
    let shell: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    // SAFETY: the link, its property store and its file are this test's own.
    unsafe {
        shell.SetPath(&HSTRING::from(executable.as_os_str()))?;
        shell.SetArguments(&HSTRING::from(format!(
            "{} --source-shortcut-location=desktop",
            selected.arguments()
        )))?;
        shell.SetIconLocation(&HSTRING::from(picture.as_os_str()), 0)?;
        let store: IPropertyStore = shell.cast()?;
        store.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(selected.aumid()))?;
        store.Commit()?;
        shell
            .cast::<IPersistFile>()?
            .Save(&HSTRING::from(source.as_os_str()), true)?;
    }
    assert_eq!(crate::pins::shortcut_id(&source), Some(selected.id()));
    assert_eq!(crate::pins::keep_shortcut(&source), Some(selected.id()));
    // What its window told since is not undone by reading the shortcut.
    let known = metadata()
        .lock()
        .map(|m| m.visuals.get(&selected.id()).cloned());
    let from_shortcut = known.ok().flatten().ok_or("known by its shortcut")?;
    remember(Visual {
        name: "Work - Chrome".into(),
        ..from_shortcut.clone()
    });
    assert_eq!(crate::pins::shortcut_id(&source), Some(selected.id()));
    assert_eq!(
        looks(&selected.id(), None).map(|l| l.name).as_deref(),
        Some("Work - Chrome")
    );
    remember(from_shortcut);
    fs::remove_file(&source)?;
    let restored = Profile::parse(&selected.id()).ok_or("persisted profile id")?;
    assert_eq!(restored.executable, program.to_lowercase());
    assert_eq!(restored.arguments(), "--profile-directory=\"Profile 1\"");
    assert!(crate::pins::launch_target(&restored.id()).is_none());

    // It looks as its shortcut said, also when only the saved record is left
    // (VANTA started again), and as its browser once the picture is gone.
    let id = selected.id();
    assert!(take_changed().contains(&id));
    let cache = folder.join("profiles");
    let shown = looks(&id, Some(&cache)).ok_or("a profile's looks")?;
    assert_eq!(shown.name, "Work profile");
    assert_eq!(shown.program, program.to_lowercase());
    assert_eq!(
        shown.icon,
        Some((picture.to_string_lossy().into_owned(), 0))
    );
    if let Ok(mut known) = metadata().lock() {
        known.visuals.remove(&id);
    }
    assert_eq!(looks(&id, Some(&cache)), Some(shown));
    fs::remove_file(&picture)?;
    let plain = looks(&id, Some(&cache)).ok_or("a profile's looks")?;
    assert_eq!(plain.icon, None);
    fs::remove_dir_all(folder)?;
    Ok(())
}
