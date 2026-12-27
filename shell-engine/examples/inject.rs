//! Development only: loads a copy of the engine into the running Explorer
//! with the given look, waits, and prints what the engine logged.
//! `inject <vanta_shell_engine.dll> <clear|blur|acrylic|normal>`

fn main() {
    #[cfg(windows)]
    {
        let mut args = std::env::args().skip(1);
        let dll = std::path::PathBuf::from(args.next().expect("dll path"));
        let style = args.next().unwrap_or_else(|| "clear".into());
        // A fresh copy: a copy already in Explorer stays locked.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let copy = std::env::temp_dir().join(format!("vanta_shell_{stamp}.dll"));
        std::fs::copy(&dll, &copy).expect("copy");
        let log = std::env::temp_dir().join("vanta-shell.log");
        let _ = std::fs::remove_file(&log);
        vanta_shell_engine::host::set_style(&style);
        let early = args.next().is_some_and(|a| a == "--early");
        let started = std::time::Instant::now();
        let r = if early {
            // Explorer was just started: load the engine as it builds the
            // taskbar, trying until the taskbar's XAML is up.
            let mut r = Err(String::new());
            while started.elapsed() < std::time::Duration::from_secs(40) {
                r = vanta_shell_engine::host::inject(&copy);
                if vanta_shell_engine::host::found() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            r
        } else {
            vanta_shell_engine::host::inject(&copy)
        };
        println!("inject: {r:?} after {} ms", started.elapsed().as_millis());
        for _ in 0..80 {
            if vanta_shell_engine::host::found() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // The walk from the roots runs a moment after the engine starts.
        std::thread::sleep(std::time::Duration::from_secs(6));
        println!("found: {}", vanta_shell_engine::host::found());
        vanta_shell_engine::host::refresh();
        std::thread::sleep(std::time::Duration::from_millis(500));
        println!("{}", std::fs::read_to_string(&log).unwrap_or_default());
    }
}
