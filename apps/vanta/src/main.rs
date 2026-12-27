#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! `vanta.exe`: the app (`vanta::home`), never elevated: started as
//! administrator it starts itself again without (`01` §4). With
//! `--elevated-task <sha-256> <path>` it is the elevated task
//! (`vanta::elevated`) and nothing else; with `--crash-dump <pid> <thread>
//! <exception> <file>` it writes a crashing VANTA's dump
//! (`vanta_core::crash::serve`) and nothing else; with `--microphone-back`
//! it takes its effect off the microphone (`vanta::microphone::give_back`)
//! and nothing else. A development build shows the UI
//! toolkit's Gallery instead with `--gallery [--lang ar|en] [--light]`.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

fn main() {
    #[cfg(windows)]
    {
        // `01` §10: every panic goes to the log; an exception nothing
        // handles leaves the crash files (`vanta_core::crash`).
        if let Some(dir) = vanta_core::paths::data_dir() {
            vanta_core::debug::install_panic_logger(&dir);
        }
        vanta_core::crash::install(&format!("VANTA {}", env!("CARGO_PKG_VERSION")));
        // A panic ends VANTA at once, as `panic = "abort"` would for this
        // program alone (the release profile also builds the Explorer
        // engine, whose panics must not end Explorer), after the crash
        // files. A guard, while one watches (`vanta::guarded`), gives
        // Windows back what VANTA held and starts it again.
        #[cfg(not(debug_assertions))]
        {
            let report = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                report(info);
                let _ = vanta_core::crash::write(
                    &format!("{info}"),
                    vanta_core::paths::data_dir().as_deref(),
                    None,
                );
                std::process::abort();
            }));
        }
        let mut all: Vec<String> = std::env::args().collect();
        if all.get(1).map(String::as_str) == Some(vanta_core::crash::DUMP_ARG) {
            std::process::exit(vanta_core::crash::serve(&all[2..]));
        }
        if all.get(1).map(String::as_str) == Some(vanta::elevated::ARG) {
            std::process::exit(vanta::elevated::serve(&all[2..]) as i32);
        }
        #[cfg(debug_assertions)]
        {
            let args: Vec<String> = std::env::args().collect();
            if let Some(i) = args.iter().position(|a| a == "--gallery") {
                let options = vanta::ui_gallery::Options::from_args(&args[i + 1..]);
                if let Err(e) = vanta::ui_gallery::run(options) {
                    eprintln!("gallery: {e}");
                    std::process::exit(1);
                }
                return;
            }
            if let Some(i) = args
                .iter()
                .position(|a| a == vanta::home::overlay_check::ARG)
            {
                let Some((subject, out, back)) = vanta::home::overlay_check::asked(&args[i + 1..])
                else {
                    eprintln!("self-test: which check?");
                    std::process::exit(2);
                };
                let ended = vanta::home::overlay_check::run(subject, out);
                if back {
                    vanta::backup::start_again();
                }
                if let Err(e) = ended {
                    eprintln!("self-test: {e}");
                    std::process::exit(1);
                }
                return;
            }
        }
        let down = vanta::elevated::goes_down(&all[1..], vanta::elevation::can_go_down());
        all.retain(|a| a != vanta::elevated::WENT_DOWN);
        if down {
            match vanta::elevated::restart_unelevated(&all[1..]) {
                Ok(()) => return,
                Err(e) => vanta::log::error("started as administrator, carrying on", &e),
            }
        }
        if all.get(1).map(String::as_str) == Some(vanta_core::guard::MICROPHONE_BACK) {
            std::process::exit(vanta::microphone::give_back());
        }
        let ran =
            vanta_ui::on_its_own_thread(|| vanta::home::run(&all[1..]).map_err(|e| e.to_string()));
        if let Err(e) = ran.map_err(|e| e.to_string()).flatten() {
            vanta::log::error("vanta", &e);
            std::process::exit(1);
        }
    }
}
