fn main() {
    #[cfg(windows)]
    if std::env::var_os(RESOURCE).is_some() {
        return compile_resource();
    }

    // The versions the Status window names, read from Cargo.lock at build
    // time so they can never go stale.
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    let lock = std::fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    for (krate, var) in [
        ("sysinfo", "TZT_RIG_SYSINFO_VERSION"),
        ("wmi", "TZT_RIG_WMI_VERSION"),
    ] {
        println!(
            "cargo:rustc-env={var}={}",
            lock_version(&lock, krate).unwrap_or("unknown")
        );
    }

    #[cfg(windows)]
    link_resource();
}

/// Set for this program's second run, which only makes the resource.
#[cfg(windows)]
const RESOURCE: &str = "VANTA_BUILD_RESOURCE";

/// The icon, the version and the manifest for this package's programs
/// alone. What `winres` prints would give them to every program that uses
/// this library, and the installer has its own: it runs where cargo does
/// not hear it, and the link is asked for here.
#[cfg(windows)]
fn link_resource() {
    let own = std::env::current_exe().expect("this program's own path");
    let made = std::process::Command::new(own)
        .env(RESOURCE, "1")
        .output()
        .expect("this program runs again");
    assert!(
        made.status.success(),
        "failed to embed Windows resources: {}",
        String::from_utf8_lossy(&made.stderr)
    );
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    println!("cargo:rustc-link-arg={out}\\resource.lib");
}

#[cfg(windows)]
fn compile_resource() {
    let mut res = winres::WindowsResource::new();
    res.set_icon("../../assets/icon.ico");
    res.set("ProductName", "VANTA");
    res.set("FileDescription", "VANTA");
    res.set("CompanyName", "3zT");
    res.set("InternalName", "vanta");
    res.set_manifest(MANIFEST);
    res.compile().expect("failed to embed Windows resources");
}

/// Windows' newer heap (Windows 10 2004 and later; others ignore it). The
/// older one keeps what a page of settings used once the page is gone: after
/// ten rounds of every page it held 133 MB for 58 in use, this one 90. And
/// each screen's own scale, for every window and thread: Windows gives the
/// others a scaled screen's sizes as if it were smaller, and stretches them.
/// `windowsSettings` itself stays in asm.v3's namespace: in another Windows
/// passes over all it holds.
#[cfg(windows)]
const MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
        <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
        <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
</application>
</assembly>
"#;

/// The version of `krate` in Cargo.lock (the first entry if several).
fn lock_version<'a>(lock: &'a str, krate: &str) -> Option<&'a str> {
    let name = format!("name = \"{krate}\"");
    let mut lines = lock.lines();
    lines.by_ref().find(|l| l.trim() == name)?;
    let version = lines.next()?.trim().strip_prefix("version = \"")?;
    version.strip_suffix('"')
}
