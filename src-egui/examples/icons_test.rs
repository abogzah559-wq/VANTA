//! Development only: puts each look on the test shortcuts on the desktop
//! (names containing "VANTA icon test"), checks the shortcut points at the
//! made icon, then puts it back.
use tzt_rig::desktop_icons::{self, Choice, Saved};
use tzt_rig::icon_looks::{Look, Mode};

fn main() {
    let apps: Vec<_> = desktop_icons::scan(Saved::default().places())
        .into_iter()
        .filter(|a| a.name.contains("VANTA icon test"))
        .collect();
    println!("test apps: {}", apps.len());
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    for mode in [Mode::Dark, Mode::Clear, Mode::Tinted, Mode::Original] {
        let mut saved = Saved::default();
        for a in &apps {
            saved.apps.insert(
                a.key.clone(),
                Choice::Look(Look {
                    mode,
                    ..Look::default()
                }),
            );
        }
        let n = desktop_icons::apply(&saved, &apps);
        println!("{mode:?}: changed {n}");
        for a in &apps {
            println!("  {} -> {:?}", a.name, desktop_icons::where_icon(&a.key));
            std::thread::sleep(std::time::Duration::from_millis(800));
            if let Some(img) = desktop_icons::shown(&a.key) {
                let _ = img.save(format!("{out}/shown-{}-{mode:?}.png", a.name));
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
