fn main() {
    // The versions the Status window names, read from Cargo.lock at build
    // time so they can never go stale.
    println!("cargo:rerun-if-changed=../Cargo.lock");
    let lock = std::fs::read_to_string("../Cargo.lock").unwrap_or_default();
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
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("../assets/icon.ico");
        res.set("ProductName", "VANTA");
        res.set("FileDescription", "VANTA");
        res.set("CompanyName", "3zT");
        res.set("InternalName", "vanta");
        res.compile().expect("failed to embed Windows resources");
    }
}

/// The version of `krate` in Cargo.lock (the first entry if several).
fn lock_version<'a>(lock: &'a str, krate: &str) -> Option<&'a str> {
    let name = format!("name = \"{krate}\"");
    let mut lines = lock.lines();
    lines.by_ref().find(|l| l.trim() == name)?;
    let version = lines.next()?.trim().strip_prefix("version = \"")?;
    version.strip_suffix('"')
}
