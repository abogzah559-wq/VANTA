fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("../../assets/icon.ico");
        res.set("ProductName", "VANTA");
        res.set("FileDescription", "VANTA Setup");
        res.set("CompanyName", "3zT");
        res.set("InternalName", "vanta-setup");
        res.set_manifest(MANIFEST);
        res.compile().expect("failed to embed Windows resources");
        // It runs with administrator rights out of the downloads folder,
        // where any page may have put a "dwmapi.dll": what it is linked
        // with comes from Windows' own folder alone
        // (LOAD_LIBRARY_SEARCH_SYSTEM32), before its first line runs.
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        // What those are linked with themselves is still looked for beside
        // the program first (d3d11.dll brings dxgi.dll). So they are loaded
        // when they are first used, after `only_windows_libraries`.
        // `cargo xtask check-build` looks for both.
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
        for dll in LATER {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{dll}");
        }
    }
}

/// Windows' libraries that are not loaded at the start: every one it does
/// not keep ready itself (its "known DLLs").
#[cfg(windows)]
const LATER: [&str; 8] = [
    "cabinet.dll",
    "coremessaging.dll",
    "d2d1.dll",
    "d3d11.dll",
    "dwmapi.dll",
    "dwrite.dll",
    "powrprof.dll",
    "uiautomationcore.dll",
];

/// Started with the person's own rights: what needs more asks for it when
/// it is needed (Windows would otherwise take a "setup" for one that needs
/// them from its start). The heap and the screens' scale are the app's
/// (`apps/vanta/build.rs`).
#[cfg(windows)]
const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
    </requestedPrivileges></security>
</trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
</compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
        <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
        <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
</application>
</assembly>
"#;
