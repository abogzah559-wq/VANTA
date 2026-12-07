mod installer;
mod release;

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
        "installer" => installer::task_installer(),
        "update-key" => release::task_update_key(),
        "sign-update" => release::task_sign_update(),
        _ => {
            eprintln!("Unknown task: `{task}`");
            eprintln!("Available tasks:");
            eprintln!("  build      — build every release binary");
            eprintln!("  test       — run Rust tests (backend + egui)");
            eprintln!("  clippy     — clippy with -D warnings");
            eprintln!("  fmt        — format the Rust code (modifies files)");
            eprintln!("  fmt-check  — check the Rust formatting without modifying");
            eprintln!("  setup      — install lefthook git hooks (run once after cloning)");
            eprintln!("  verify     — full pipeline (tests + clippy + fmt-check + audit)");
            eprintln!("  notices    — regenerate THIRD-PARTY-NOTICES.txt (needs cargo-about)");
            eprintln!("  installer  — pack the release build into VANTA's own installer");
            eprintln!("  update-key — print the update signing public key (TZT_RIG_UPDATE_KEY)");
            eprintln!("  sign-update <latest.json> — sign the installer entry of a manifest");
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
    run(Command::new("cargo").args([
        "build",
        "--release",
        "--manifest-path",
        "src-egui/Cargo.toml",
    ]))?;
    run(Command::new("cargo").args([
        "build",
        "--release",
        "--manifest-path",
        "fps-service/Cargo.toml",
    ]))?;
    run(Command::new("cargo").args([
        "build",
        "--release",
        "--manifest-path",
        "capture/Cargo.toml",
    ]))?;
    // The Windows 11 shell engine, loaded into Explorer by the app.
    run(Command::new("cargo").args([
        "build",
        "--release",
        "--manifest-path",
        "shell-engine/Cargo.toml",
    ]))?;
    // The installer packs it next to the exes (#649).
    task_notices()
}

fn task_test() -> Result<(), String> {
    run(Command::new("cargo").args(["test", "--manifest-path", "tzt-core/Cargo.toml"]))?;
    run(Command::new("cargo").args(["test", "--manifest-path", "fps-service/Cargo.toml"]))?;
    run(Command::new("cargo").args(["test", "--manifest-path", "capture/Cargo.toml"]))?;
    run(Command::new("cargo").args(["test", "--manifest-path", "src-egui/Cargo.toml"]))?;
    Ok(())
}

fn task_clippy() -> Result<(), String> {
    for manifest in [
        "tzt-core/Cargo.toml",
        "fps-service/Cargo.toml",
        "capture/Cargo.toml",
        "shell-engine/Cargo.toml",
        "src-egui/Cargo.toml",
        "xtask/Cargo.toml",
    ] {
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
    for manifest in [
        "tzt-core/Cargo.toml",
        "fps-service/Cargo.toml",
        "capture/Cargo.toml",
        "shell-engine/Cargo.toml",
        "src-egui/Cargo.toml",
        "xtask/Cargo.toml",
    ] {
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

    println!("── test: tzt-core ──────────────────────────────────────");
    run(Command::new("cargo").args(["test", "--manifest-path", "tzt-core/Cargo.toml"]))?;

    println!("── test: fps-service ───────────────────────────────────────────");
    run(Command::new("cargo").args(["test", "--manifest-path", "fps-service/Cargo.toml"]))?;

    println!("── test: capture ───────────────────────────────────────────────");
    run(Command::new("cargo").args(["test", "--manifest-path", "capture/Cargo.toml"]))?;

    println!("── test: src-egui ──────────────────────────────────────────────");
    run(Command::new("cargo").args(["test", "--manifest-path", "src-egui/Cargo.toml"]))?;

    println!("── clippy ──────────────────────────────────────────────────────");
    task_clippy()?;

    println!("── fmt check ───────────────────────────────────────────────────");
    task_fmt(true)?;

    println!("── audit: Rust dependencies ────────────────────────────────────");
    check_rust_advisories()?;

    println!("── third-party notices ─────────────────────────────────────────");
    check_notices()?;

    println!("── all checks passed ───────────────────────────────────────────");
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

VANTA itself is MIT-licensed (LICENSE, https://github.com/abogzah559-wq/3zT-Rig).
It includes the open-source components below, each with its licence text.
";

/// Header + the CPU sensor modules (`build/notices/pawnio.txt`, kept by
/// hand) + the Rust crates' licences from cargo-about. Fails on a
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
        "--manifest-path",
        "src-egui/Cargo.toml",
        "-o",
        "target/rust-notices.txt",
        "build/notices/about.hbs",
    ]))?;
    let rust = std::fs::read_to_string(&rust_file).map_err(|e| e.to_string())?;
    let pawnio = std::fs::read_to_string(root.join("build/notices/pawnio.txt"))
        .map_err(|e| format!("build/notices/pawnio.txt: {e}"))?;
    Ok(format!("{NOTICES_HEADER}\n{pawnio}\n{rust}").replace("\r\n", "\n"))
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
/// with a hint locally, like cargo-deny.
fn check_notices() -> Result<(), String> {
    if !cargo_about_installed() {
        if env::var_os("CI").is_some() {
            return Err("cargo-about is not installed (required in CI)".to_string());
        }
        println!(
            "cargo-about not installed — Rust licences not checked. Install: {CARGO_ABOUT_HINT}"
        );
        return Ok(());
    }
    task_notices()
}

/// `cargo deny check advisories` against RustSec (#224; config in
/// `deny.toml`). Required in CI; skipped with a hint
/// locally when cargo-deny isn't installed, so verify still runs.
fn check_rust_advisories() -> Result<(), String> {
    let installed = Command::new("cargo")
        .args(["deny", "--version"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !installed {
        if env::var_os("CI").is_some() {
            return Err("cargo-deny is not installed (required in CI)".to_string());
        }
        println!("cargo-deny not installed — skipped. Install: cargo install cargo-deny --locked");
        return Ok(());
    }
    run(Command::new("cargo").args(["deny", "check", "advisories"]))
}

/// The workspace `Cargo.lock` must carry the same `tzt-rig-app` version as
/// `src-egui/Cargo.toml`. `release-please` (`release-type: simple`) bumps the
/// manifest but not the lockfile, so a stale value can slip onto `main` and
/// re-dirty every contributor's working tree on the next `cargo` run. The
/// release workflow now syncs it into the release PR; this is the backstop.
fn check_cargo_lock_version() -> Result<(), String> {
    let root = project_root();

    let cargo_toml_path = root.join("src-egui/Cargo.toml");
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
        .skip_while(|line| line.trim() != r#"name = "tzt-rig-app""#)
        .nth(1)
        .and_then(|line| line.split('"').nth(1))
        .ok_or_else(|| {
            format!(
                "no `tzt-rig-app` package entry found in {}",
                lock_path.display()
            )
        })?;

    if lock_version != app_version {
        return Err(format!(
            "Cargo.lock tzt-rig-app version ({lock_version}) does not match \
             src-egui/Cargo.toml version ({app_version}) — run `cargo build` and commit Cargo.lock"
        ));
    }

    Ok(())
}
