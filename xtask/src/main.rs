mod check_build;
#[cfg(windows)]
#[path = "../../crates/vanta-ui/tests/common/desktop_guard.rs"]
#[allow(unused_macros)]
mod desktop_guard;
mod frames;
mod i18n;
mod icon;
mod installer;
mod ledger_check;
mod measure;
mod no_trace;
mod notes;
mod present;
mod release;
mod soak;
mod soak_app;
mod themes;
mod ui_lint;
mod verify_clean;
mod video;

use std::{
    env,
    path::{Path, PathBuf},
    process::{exit, Command},
};

fn main() {
    let task = env::args().nth(1).unwrap_or_default();
    let result = match task.as_str() {
        "build" => task_build(),
        "test" => task_test(),
        "clippy" => task_clippy(),
        "fmt" => task_fmt(false),
        "fmt-check" => task_fmt(true),
        "setup" => task_setup(),
        "verify" => task_verify(),
        "notices" => task_notices(),
        "package" => installer::task_package(),
        "check-build" => check_build::task_check_build(),
        "update-key" => release::task_update_key(),
        "sign-update" => release::task_sign_update(),
        "release-notes" => notes::task_release_notes(),
        "measure" => measure::task_measure(&env::args().skip(2).collect::<Vec<_>>()),
        "i18n-check" => i18n::task_i18n_check(),
        "no-trace" => no_trace::task_no_trace(&env::args().skip(2).collect::<Vec<_>>()),
        // `--sources`: without the Gallery's tests, which show windows.
        "ui-lint" if env::args().any(|a| a == "--sources") => ui_lint::check_sources(),
        "ui-lint" => ui_lint::task_ui_lint(),
        "ledger-check" => ledger_check::task_ledger_check(),
        "icon" => icon::task_icon(&env::args().skip(2).collect::<Vec<_>>()),
        "video" => video::task_video(&env::args().skip(2).collect::<Vec<_>>()),
        "present" => present::task_present(&env::args().skip(2).collect::<Vec<_>>()),
        "soak" => soak::task_soak(&env::args().skip(2).collect::<Vec<_>>()),
        "verify-clean" => verify_clean::task_verify_clean(&env::args().skip(2).collect::<Vec<_>>()),
        "themes" => themes::task_themes(&env::args().skip(2).collect::<Vec<_>>()),
        _ => {
            eprintln!("Unknown task: `{task}`");
            eprintln!("Available tasks:");
            eprintln!("  build      — build every release binary");
            eprintln!("  test       — run the Rust tests");
            eprintln!("  clippy     — clippy with -D warnings");
            eprintln!("  fmt        — format the Rust code (modifies files)");
            eprintln!("  fmt-check  — check the Rust formatting without modifying");
            eprintln!("  setup      — install lefthook git hooks (run once after cloning)");
            eprintln!("  verify     — full pipeline (tests + clippy + fmt-check + audit)");
            eprintln!("  notices    — regenerate THIRD-PARTY-NOTICES.txt (needs cargo-about)");
            eprintln!("  package    — pack the release build into VANTA's own installer, with its checksum");
            eprintln!("  check-build — the release build is fit to ship: all files, no DLL outside Windows, sizes");
            eprintln!("  update-key — print the update signing public key (TZT_RIG_UPDATE_KEY)");
            eprintln!("  sign-update <latest.json> — sign the installer entry of a manifest");
            eprintln!("  release-notes <version> [--app] — a release's text: its highlights and its section of CHANGELOG.md (--app: for the app's update sheet, in Arabic too)");
            eprintln!("  measure    — what VANTA's processes cost the PC (CPU, wake-ups, memory, GPU, disk)");
            eprintln!("  measure --frames [--run <program>...] — whether what moves on screen keeps the display's refresh");
            eprintln!("  i18n-check — the strings in locales/: same keys and values in every language, all used");
            eprintln!("  no-trace [--words <file>] [--range <revs>] — words that must not be published, in files, commits and tags");
            eprintln!("  ui-lint [--sources] — strings from locales/, no colour, radius, spacing or font size outside the design tokens, the Gallery's names, clipped text and golden images");
            eprintln!("  ledger-check — no registry write outside vanta-core's change ledger");
            eprintln!(
                "  icon [--trace <png>] — draw the app and tray icons from assets/brand/eagle.svg"
            );
            eprintln!("  present [--seconds <n>] [--cover] [--d3d12] [--no-pointer] [--fps <n>] — a stand-in game: a full-screen flip-model window, to check present modes");
            eprintln!("  soak capture [--hours <h>] [--drive <folder>] [--saves <minutes>] — whether the recorder stays the same size while a replay is armed");
            eprintln!("  soak app [--hours <h>] [--exe <vanta.exe>] [--round <s>] [--explorer <min>] [--sleep <min>] [--sound <min>] [--out <file>] — the installed app kept busy for hours: whether it stays up and the same size (it restarts Explorer: a virtual machine or a spare PC)");
            eprintln!("  verify-clean snapshot <file> | compare <file> [--kept] — whether VANTA, taken off, left Windows as it was (in a virtual machine)");
            eprintln!("  video <file> --out <folder> [--from <ms>] [--to <ms>] — every frame of a video as a picture, timed");
            eprintln!("  themes [--only <id>] [--frames <n>] — the tests' sample themes into apps/vanta/fixtures/themes/; --personal <file> [--media <folder>]: the local-only media as one theme file");
            exit(1);
        }
    };
    if let Err(e) = result {
        eprintln!("\nxtask failed: {e}");
        exit(1);
    }
}

fn project_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask has no parent directory")
        .to_path_buf()
}

/// A release build of one program. Rust takes the C runtime from a DLL that
/// a new Windows does not have; here it is linked in.
fn release(manifest: &str) -> Result<(), String> {
    run(Command::new("cargo")
        .args(["build", "--release", "--manifest-path", manifest])
        .env("RUSTFLAGS", "-C target-feature=+crt-static"))
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd
        .current_dir(project_root())
        .status()
        .map_err(|e| format!("failed to spawn `{cmd:?}`: {e}"))?;
    if !status.success() {
        return Err(format!("`{cmd:?}` exited with {status}"));
    }
    Ok(())
}

fn task_build() -> Result<(), String> {
    release("apps/vanta/Cargo.toml")?;
    release("apps/vanta-guard/Cargo.toml")?;
    release("apps/vanta-setup/Cargo.toml")?;
    release("apps/vanta-fps/Cargo.toml")?;
    release("apps/vanta-capture/Cargo.toml")?;
    // The microphone's effect, loaded by Windows' audio engine.
    release("crates/vanta-apo/Cargo.toml")?;
    // The Windows 11 shell engine, loaded into Explorer by the app.
    release("shell-engine/Cargo.toml")?;
    // The installer packs it next to the exes (#649).
    task_notices()
}

fn task_test() -> Result<(), String> {
    for manifest in CRATES {
        run(Command::new("cargo").args(["test", "--manifest-path", manifest]))?;
    }
    Ok(())
}

/// Every crate: what `test`, `verify`, `clippy` and `fmt` cover, libraries
/// first. The guard before the app: the app's tests start the guard it
/// built.
const CRATES: [&str; 18] = [
    "crates/vanta-audio/Cargo.toml",
    "crates/vanta-denoise/Cargo.toml",
    "crates/vanta-apo/Cargo.toml",
    "crates/vanta-core/Cargo.toml",
    "crates/vanta-shell/Cargo.toml",
    "crates/vanta-health/Cargo.toml",
    "crates/vanta-inside/Cargo.toml",
    "crates/vanta-ui/Cargo.toml",
    "crates/vanta-fps/Cargo.toml",
    "apps/vanta-fps/Cargo.toml",
    "crates/vanta-capture/Cargo.toml",
    "apps/vanta-capture/Cargo.toml",
    "apps/vanta-hook/Cargo.toml",
    "apps/vanta-guard/Cargo.toml",
    "shell-engine/Cargo.toml",
    "apps/vanta/Cargo.toml",
    "apps/vanta-setup/Cargo.toml",
    "xtask/Cargo.toml",
];

fn task_clippy() -> Result<(), String> {
    for manifest in CRATES {
        run(Command::new("cargo").args([
            "clippy",
            "--manifest-path",
            manifest,
            "--",
            "-D",
            "warnings",
        ]))?;
    }
    Ok(())
}

fn task_fmt(check: bool) -> Result<(), String> {
    for manifest in CRATES {
        let mut cmd = Command::new("cargo");
        cmd.args(["fmt", "--manifest-path", manifest]);
        if check {
            cmd.args(["--", "--check"]);
        }
        run(&mut cmd)?;
    }
    Ok(())
}

fn task_setup() -> Result<(), String> {
    if Command::new("lefthook").arg("--version").status().is_err() {
        println!("lefthook not found — installing via winget...");
        if run(Command::new("winget").args([
            "install",
            "--id",
            "evilmartians.lefthook",
            "-e",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]))
        .is_ok()
        {
            println!("Installed. Open a new terminal and run `cargo xtask setup` again.");
            return Ok(());
        }
        return Err("Could not install lefthook automatically.\n\
             Install manually and re-run:\n\
             \n  winget install evilmartians.lefthook\
             \n  scoop install lefthook"
            .to_owned());
    }
    run(Command::new("lefthook").arg("install"))?;
    println!("Git hooks installed.");
    Ok(())
}

fn task_verify() -> Result<(), String> {
    println!("── Cargo.lock version ──────────────────────────────────────────");
    check_cargo_lock_version()?;

    // One run says all that fails, not the first of it alone.
    let mut failed = Vec::new();
    for manifest in CRATES {
        let name = manifest.trim_end_matches("/Cargo.toml");
        println!(
            "── test: {name} {}",
            "─".repeat(58usize.saturating_sub(name.len()))
        );
        let test = ["test", "--no-fail-fast", "--manifest-path", manifest];
        if run(Command::new("cargo").args(test)).is_err() {
            failed.push(name);
        }
    }
    if !failed.is_empty() {
        return Err(format!("tests failed in {}", failed.join(", ")));
    }

    println!("── ui-lint: strings, tokens ─────────────────────────────────────");
    ui_lint::check_sources()?;

    println!("── ledger-check: registry writes ───────────────────────────────");
    ledger_check::task_ledger_check()?;

    println!("── clippy ──────────────────────────────────────────────────────");
    task_clippy()?;

    println!("── fmt check ───────────────────────────────────────────────────");
    task_fmt(true)?;

    println!("── audit: Rust dependencies ────────────────────────────────────");
    let advisories = check_rust_advisories()?;

    println!("── third-party notices ─────────────────────────────────────────");
    let notices = check_notices()?;

    let skipped: Vec<&str> = [
        (advisories, "the Rust dependencies' advisories (cargo-deny)"),
        (notices, "the Rust licences (cargo-about)"),
    ]
    .into_iter()
    .filter(|(checked, _)| !checked)
    .map(|(_, what)| what)
    .collect();
    if skipped.is_empty() {
        println!("── all checks passed ───────────────────────────────────────────");
    } else {
        println!(
            "── the checks made passed; NOT checked: {} ──",
            skipped.join(", ")
        );
    }
    Ok(())
}

/// The licence texts the installer ships (#649). Generated by every build
/// into `target/`, never committed, so it can't go stale when Dependabot
/// moves a crate.
const NOTICES: &str = "target/THIRD-PARTY-NOTICES.txt";

const CARGO_ABOUT_HINT: &str =
    "cargo install cargo-about --version 0.9.2 --locked --features cli (the version CI pins)";

const NOTICES_HEADER: &str = "\
VANTA - third-party notices

VANTA itself is MIT-licensed (LICENSE, https://github.com/abogzah559-wq/VANTA).
It includes the open-source components below, each with its licence text.
";

/// Header + the CPU sensor modules (`build/notices/pawnio.txt`), the
/// bundled fonts (`build/notices/fonts.txt`), icons
/// (`build/notices/icons.txt`) and noise models
/// (`build/notices/models.txt`), all kept by hand + the licences of the Rust
/// crates in every program of the workspace from cargo-about. Fails on a
/// licence `build/notices/about.toml` doesn't accept.
fn notices_text() -> Result<String, String> {
    let root = project_root();
    // To a file: cargo-about refuses stdout under PowerShell (encoding).
    let rust_file = root.join("target/rust-notices.txt");
    run(Command::new("cargo").args([
        "about",
        "generate",
        "-c",
        "build/notices/about.toml",
        "--workspace",
        "-o",
        "target/rust-notices.txt",
        "build/notices/about.hbs",
    ]))?;
    let rust = std::fs::read_to_string(&rust_file).map_err(|e| e.to_string())?;
    let pawnio = std::fs::read_to_string(root.join("build/notices/pawnio.txt"))
        .map_err(|e| format!("build/notices/pawnio.txt: {e}"))?;
    let fonts = std::fs::read_to_string(root.join("build/notices/fonts.txt"))
        .map_err(|e| format!("build/notices/fonts.txt: {e}"))?;
    let icons = std::fs::read_to_string(root.join("build/notices/icons.txt"))
        .map_err(|e| format!("build/notices/icons.txt: {e}"))?;
    let models = std::fs::read_to_string(root.join("build/notices/models.txt"))
        .map_err(|e| format!("build/notices/models.txt: {e}"))?;
    Ok(
        format!("{NOTICES_HEADER}\n{pawnio}\n{fonts}\n{icons}\n{models}\n{rust}")
            .replace("\r\n", "\n"),
    )
}

fn cargo_about_installed() -> bool {
    Command::new("cargo")
        .args(["about", "--version"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn task_notices() -> Result<(), String> {
    if !cargo_about_installed() {
        return Err(format!("cargo-about is not installed: {CARGO_ABOUT_HINT}"));
    }
    std::fs::write(project_root().join(NOTICES), notices_text()?).map_err(|e| e.to_string())?;
    println!("Wrote {NOTICES}.");
    Ok(())
}

/// What can break the notices before a release: a Rust licence
/// `about.toml` doesn't accept. Needs cargo-about: required in CI, skipped
/// with a hint locally, like cargo-deny. Whether it was checked.
fn check_notices() -> Result<bool, String> {
    if !cargo_about_installed() {
        if env::var_os("CI").is_some() {
            return Err("cargo-about is not installed (required in CI)".to_string());
        }
        println!(
            "cargo-about not installed — Rust licences not checked. Install: {CARGO_ABOUT_HINT}"
        );
        return Ok(false);
    }
    task_notices()?;
    Ok(true)
}

/// `cargo deny check advisories` against RustSec (#224; config in
/// `deny.toml`). Required in CI; skipped with a hint
/// locally when cargo-deny isn't installed, so verify still runs. Whether
/// it was checked.
fn check_rust_advisories() -> Result<bool, String> {
    let installed = Command::new("cargo")
        .args(["deny", "--version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !installed {
        if env::var_os("CI").is_some() {
            return Err("cargo-deny is not installed (required in CI)".to_string());
        }
        println!("cargo-deny not installed — skipped. Install: cargo install cargo-deny --locked");
        return Ok(false);
    }
    run(Command::new("cargo").args(["deny", "check", "advisories"]))?;
    Ok(true)
}

/// The workspace `Cargo.lock` must carry the same `vanta` version as
/// `apps/vanta/Cargo.toml`. `release-please` (`release-type: simple`) bumps the
/// manifest but not the lockfile, so a stale value can slip onto `main` and
/// re-dirty every contributor's working tree on the next `cargo` run. The
/// release workflow now syncs it into the release PR; this is the backstop.
fn check_cargo_lock_version() -> Result<(), String> {
    let root = project_root();

    let cargo_toml_path = root.join("apps/vanta/Cargo.toml");
    let cargo_toml = std::fs::read_to_string(&cargo_toml_path)
        .map_err(|e| format!("failed to read {}: {e}", cargo_toml_path.display()))?;
    let app_version = cargo_toml
        .lines()
        .find(|line| line.trim_start().starts_with("version ="))
        .and_then(|line| line.split('"').nth(1))
        .ok_or_else(|| {
            format!(
                "no `version = \"...\"` line found in {}",
                cargo_toml_path.display()
            )
        })?;

    let lock_path = root.join("Cargo.lock");
    let lock = std::fs::read_to_string(&lock_path)
        .map_err(|e| format!("failed to read {}: {e}", lock_path.display()))?;
    // In every `[[package]]` block Cargo writes `version` on the line right
    // after `name`, so take the first `version` line following our package name.
    let lock_version = lock
        .lines()
        .skip_while(|line| line.trim() != r#"name = "vanta""#)
        .nth(1)
        .and_then(|line| line.split('"').nth(1))
        .ok_or_else(|| format!("no `vanta` package entry found in {}", lock_path.display()))?;

    if lock_version != app_version {
        return Err(format!(
            "Cargo.lock vanta version ({lock_version}) does not match \
             apps/vanta/Cargo.toml version ({app_version}) — run `cargo build` and commit Cargo.lock"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A crate added to the workspace is tested, linted and formatted with
    /// the rest.
    #[test]
    fn every_crate_of_the_workspace_is_checked() {
        let toml = std::fs::read_to_string(project_root().join("Cargo.toml")).unwrap();
        let members = toml
            .split_once("members = [")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(list, _)| list)
            .expect("the workspace names its members");
        let mut members: Vec<String> = members
            .split('"')
            .skip(1)
            .step_by(2)
            .map(|m| format!("{m}/Cargo.toml"))
            .collect();
        members.sort();
        let mut checked = CRATES.to_vec();
        checked.sort_unstable();
        assert_eq!(members, checked);
    }
}
