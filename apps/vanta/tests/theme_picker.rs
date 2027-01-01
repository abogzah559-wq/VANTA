//! The theme picker (`07` P9, `04` S6) on the Overlay page, in the app
//! itself: a data folder of the test's own, the settings window off the
//! screen. The user's files are made by the tests; no dialog opens.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;
#[path = "support/samples.rs"]
mod samples;

use std::path::{Path, PathBuf};

use vanta::home::{overlay_page, pages, theme, theme_crop, theme_picker};
use vanta::i18n::{tr, trf};
use vanta_core::settings::Settings;
use vanta_core::theme::Kind;
use vanta_ui::widgets::{Role, Widget};

use page_lab::*;

const PAGE: &str = "Overlay";

fn open(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
    let lab = Lab::new(what, pages::overlay(), overlay_page::content(), change);
    assert!(
        lab.until(20, || theme_picker::pictured(PAGE)),
        "every card shows its theme"
    );
    lab
}

/// A picture of the user's in the test's folder: a light half and a dark
/// one.
fn picture(lab: &Lab, name: &str) -> PathBuf {
    let path = lab.dir.join(name);
    image::RgbImage::from_fn(640, 360, |x, y| {
        if x < 320 {
            image::Rgb([20, 30, 90])
        } else {
            image::Rgb([240, 235, (y / 2) as u8])
        }
    })
    .save(&path)
    .unwrap();
    path
}

/// Takes the sample theme `id` in, before the app starts.
fn taken_in(id: &str) {
    samples::theme(&vanta_core::paths::data_dir().unwrap(), id);
}

/// A sample's loop as a video file of the user's.
fn video(lab: &Lab, name: &str) -> PathBuf {
    use std::io::Read;
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/themes/ember.vantatheme");
    let media = theme::read_pack(&file).unwrap().themes.remove(0).media;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
    let mut bytes = Vec::new();
    zip.by_name(&media.file)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let path = lab.dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The themes the user added.
fn mine() -> Vec<theme::Found> {
    theme::all()
}

fn chosen() -> Vec<Option<String>> {
    theme_picker::cards(PAGE)
        .into_iter()
        .filter(|(_, tile)| tile.chosen())
        .map(|(id, _)| id)
        .collect()
}

/// Whether a toast showing on the page says `line`.
fn says(lab: &Lab, line: &str) -> bool {
    lab.elements()
        .iter()
        .any(|(a, _)| a.name.contains(line) || a.description.contains(line))
}

/// Adds `file` and waits for the editor.
fn add(lab: &Lab, file: &Path) {
    theme_picker::add(PAGE, file);
    assert!(
        lab.until(60, || theme_crop::parts().is_some()),
        "the editor opened"
    );
    lab.rest();
}

/// Presses the editor's button and waits until the theme is saved.
fn save(lab: &Lab, word: &str, done: impl Fn() -> bool + 'static) {
    lab.press(Role::Button, tr(word), VK_RETURN);
    assert!(lab.until(20, done), "saved");
    lab.rest();
}

#[test]
fn a_theme_is_chosen_from_its_card_and_none_takes_it_off() {
    let _only = common::exclusive();
    let lab = open("choose", |_| taken_in("ember"));
    let cards = theme_picker::cards(PAGE);
    let ids: Vec<Option<String>> = cards.iter().map(|(id, _)| id.clone()).collect();
    assert_eq!(ids, [None, Some("ember".to_owned())], "the user's alone");
    assert_eq!(chosen(), [None]);
    // Nothing is worn: the bar has none to take, nor is there one to edit.
    let bar = "Also on the VANTA bar";
    assert!(!lab.get(Role::Switch, bar).enabled);
    let edit = trf("{}, {}", &[&tr("Edit…"), &tr("Edit this theme")]);
    let off = lab.get(Role::Button, &edit);
    assert!(!off.enabled);
    assert_eq!(off.description, tr("Choose a theme of yours first."));

    let ember = theme::find("ember").unwrap().theme;
    lab.press(Role::Button, ember.name_in("en"), VK_RETURN);
    assert_eq!(lab.stored().themes.current.as_deref(), Some("ember"));
    assert_eq!(chosen(), [Some("ember".to_owned())]);
    // Worn by every surface: the stage's plate has it too.
    let stage = overlay_page::stage().unwrap();
    assert_eq!(stage.settings().themes.current.as_deref(), Some("ember"));
    assert!(lab.get(Role::Button, &edit).enabled);
    lab.press(Role::Switch, bar, VK_SPACE);
    assert!(lab.stored().themes.on_bar && lab.is_on(bar));

    lab.press(Role::Button, tr("None"), VK_RETURN);
    assert_eq!(lab.stored().themes.current, None);
    assert_eq!(chosen(), [None]);
    assert!(!lab.get(Role::Switch, bar).enabled);
}

#[test]
fn a_picture_is_framed_named_and_added_then_framed_again() {
    let _only = common::exclusive();
    let lab = open("picture", |_| {});
    let file = picture(&lab, "my desk.png");
    add(&lab, &file);
    assert!(mine().is_empty(), "not saved before the button is pressed");
    assert_eq!(lab.stored().themes.current, None);

    // The point that stays in view, by its keys; how close it is seen.
    let point = tr("Point that stays in view");
    let told = lab.get(Role::Slider, point).value;
    assert_eq!(
        told.as_deref(),
        Some("50 % from the left, 50 % from the top")
    );
    lab.press(Role::Slider, tr("Zoom"), VK_END);
    lab.press(Role::Slider, point, VK_HOME);
    let dark = theme_crop::looks();
    assert_eq!(dark.len(), 2, "the open island and the island at rest");
    lab.press(Role::Slider, point, VK_END);
    let light = theme_crop::looks();
    for (dark, light) in dark.iter().zip(&light) {
        assert!(
            light.scrim_alpha > dark.scrim_alpha,
            "the samples follow: the light side needs more of the scrim"
        );
    }
    let (focal, zoom) = theme_crop::parts().unwrap();
    assert_eq!(focal.at(), (1.0, 0.5));
    assert_eq!(zoom.value(), 400.0);

    // Its name is the file's until another is typed.
    let name = lab.get(Role::Edit, tr("Name"));
    assert_eq!(name.value.as_deref(), Some("my desk"));
    lab.focus(name.node);
    lab.key(VK_END);
    lab.type_in(" 2");
    save(&lab, "Add theme", || mine().len() == 1);
    let t = mine().remove(0).theme;
    assert_eq!(t.name_in("en"), "my desk 2");
    assert_eq!((t.focus, t.zoom), ([1.0, 0.5], 4.0));
    assert_eq!(t.media.kind, Kind::Image);
    assert_eq!(lab.stored().themes.current, Some(t.id.clone()));
    assert_eq!(chosen(), [Some(t.id.clone())]);
    assert!(theme_crop::parts().is_none() || lab.find(Role::Slider, point).is_none());
    assert!(lab.until(20, || theme_picker::pictured(PAGE)));

    // The same picture again is the same theme: nothing opens.
    lab.press(Role::Button, tr("None"), VK_RETURN);
    theme_picker::add(PAGE, &file);
    let id = t.id.clone();
    let dir = lab.dir.clone();
    assert!(lab.until(20, move || {
        vanta_core::settings::load_settings(&dir)
            .themes
            .current
            .as_ref()
            == Some(&id)
    }));
    lab.rest();
    assert!(says(&lab, "You have this theme already"));
    assert_eq!(mine().len(), 1);

    // Framed again: the file is written again, the theme is the same one.
    let edit = trf("{}, {}", &[&tr("Edit…"), &tr("Edit this theme")]);
    lab.press(Role::Button, &edit, VK_RETURN);
    let point_there = lab.ui.run_until(
        || theme_crop::parts().is_some_and(|(f, _)| f.at().0 == 1.0),
        std::time::Duration::from_secs(20),
    );
    assert!(point_there.unwrap(), "as it was saved");
    lab.rest();
    lab.press(Role::Slider, point, VK_HOME);
    save(&lab, "Save", || {
        mine().first().is_some_and(|f| f.theme.focus[0] == 0.0)
    });
    let again = mine().remove(0).theme;
    assert_eq!((again.id.as_str(), again.zoom), (t.id.as_str(), 4.0));
    assert_eq!(again.name_in("en"), "my desk 2");
    assert_eq!(lab.stored().themes.current, Some(t.id));
}

#[test]
fn closing_the_editor_adds_nothing() {
    let _only = common::exclusive();
    let lab = open("closed", |_| {});
    let file = picture(&lab, "sky.png");
    add(&lab, &file);
    lab.key(VK_ESCAPE);
    lab.rest();
    assert!(lab
        .find(Role::Slider, tr("Point that stays in view"))
        .is_none());
    assert!(mine().is_empty());
    assert_eq!(lab.stored().themes.current, None);
    // It opens anew the next time.
    add(&lab, &file);
}

#[test]
fn a_video_says_how_far_it_is_and_stops_when_asked() {
    let _only = common::exclusive();
    let lab = open("video", |_| {});
    let file = video(&lab, "waves.mp4");
    theme_picker::add(PAGE, &file);
    assert!(theme_picker::reading());
    // The button that chose it stops it.
    let row = |lab: &Lab| {
        lab.all(Role::Button)
            .into_iter()
            .find(|a| a.name == tr("Cancel"))
    };
    assert!(row(&lab).is_some());
    lab.press(Role::Button, tr("Cancel"), VK_RETURN);
    assert!(lab.until(20, || !theme_picker::reading()));
    lab.rest();
    assert!(theme_crop::parts().is_none(), "nothing to frame");
    assert!(row(&lab).is_none());

    add(&lab, &file);
    save(&lab, "Add theme", || mine().len() == 1);
    let t = mine().remove(0).theme;
    assert_eq!(t.media.kind, Kind::Video);
    assert_eq!((t.media.width, t.media.height), (640, 360));
    // Ready for the player before it is put on, which happens where the
    // surfaces are drawn.
    let taken = vanta_core::paths::local_dir().unwrap().join("themes");
    let taken = taken.join(&t.id).join(&t.media.file);
    let length = |path: &Path| std::fs::metadata(path).unwrap().len();
    assert_eq!(length(&taken), length(&file));
    assert_eq!(lab.stored().themes.current, Some(t.id));
}

#[test]
fn a_file_windows_cannot_show_is_said_so() {
    let _only = common::exclusive();
    let lab = open("unread", |_| {});
    let file = lab.dir.join("notes.png");
    std::fs::write(&file, b"nothing to see").unwrap();
    theme_picker::add(PAGE, &file);
    assert!(lab.until(20, || !theme_picker::reading()));
    lab.rest();
    assert!(says(&lab, "Windows can't open that file"));
    let file = lab.dir.join("bad.vantatheme");
    std::fs::write(&file, b"not a theme").unwrap();
    theme_picker::add(PAGE, &file);
    wait(&lab.ui, 500);
    lab.rest();
    assert!(says(&lab, "isn't a theme VANTA can read"));
    assert!(mine().is_empty());
    assert_eq!(lab.stored().themes.current, None);
}

#[test]
fn a_theme_removed_comes_back_with_undo_and_from_its_file() {
    let _only = common::exclusive();
    let lab = open("remove", |_| {});
    let file = picture(&lab, "hills.png");
    add(&lab, &file);
    save(&lab, "Add theme", || mine().len() == 1);
    assert!(lab.until(20, || theme_picker::pictured(PAGE)));
    let t = mine().remove(0).theme;
    let out = lab.dir.join("out.vantatheme");
    theme::export(&t.id, &out).unwrap();

    let remove = trf("{}, {}", &[&tr("Remove"), &tr("Remove this theme")]);
    lab.press(Role::Button, &remove, VK_RETURN);
    lab.rest();
    assert!(mine().is_empty());
    assert_eq!(lab.stored().themes.current, None);
    assert_eq!(chosen(), [None]);
    assert!(!lab.get(Role::Button, &remove).enabled);
    let toaster = theme_picker::toaster(PAGE).unwrap();
    let undo = *toaster.showing().last().expect("it can be undone");
    toaster.act(undo);
    lab.rest();
    lab.rest();
    assert_eq!(mine().len(), 1);
    assert_eq!(lab.stored().themes.current, Some(t.id.clone()));
    assert_eq!(chosen(), [Some(t.id.clone())]);

    // Removed for good, then taken from the file it was exported to.
    lab.press(Role::Button, &remove, VK_RETURN);
    lab.rest();
    let toaster = theme_picker::toaster(PAGE).unwrap();
    for toast in toaster.showing() {
        toaster.dismiss(toast).unwrap();
    }
    lab.rest();
    assert!(mine().is_empty());
    // At once, or when a scanner that reads it lets it go.
    let kept = lab.dir.join("themes").join("removed");
    let none = move || std::fs::read_dir(&kept).unwrap().count() == 0;
    assert!(lab.until(12, none), "nothing is left of it");
    theme_picker::add(PAGE, &out);
    assert!(lab.until(20, || mine().len() == 1));
    lab.rest();
    assert_eq!(mine().remove(0).theme, t);
    assert_eq!(lab.stored().themes.current, Some(t.id));
}

/// The section and the editor in both languages and themes, in
/// `VANTA_SHOTS`'s folder (`VANTA_SHOTS_FEW`: two looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn theme_picker_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&look, |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.themes.current = Some("ember".into());
        taken_in("ember");
    });
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 300);
        let hwnd = lab.s.window().hwnd().unwrap();
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    let to = |node| {
        let scroll = lab.scroll();
        let view = lab.s.view().with_tree(|t| t.absolute(scroll.node()));
        let r = lab.rect(node);
        let offset = scroll.state().offset.1;
        let y = offset + r.y - view.unwrap().y - 96.0;
        scroll.scroll_to((0.0, y.max(0.0)), false);
        settle(&lab.ui);
    };
    write("top");
    to(theme_picker::cards(PAGE)[0].1.node());
    write("cards");
    let file = shot_picture(&lab);
    add(&lab, &file);
    write("editor");
    lab.press(Role::Slider, tr("Zoom"), VK_END);
    write("editor-close");
    save(&lab, "Add theme", || mine().len() == 2);
    assert!(lab.until(20, || theme_picker::pictured(PAGE)));
    to(lab.get(Role::Switch, tr("Also on the VANTA bar")).node);
    write("rows");
}

/// A picture as a user's own might be: a dusk drawn here.
fn shot_picture(lab: &Lab) -> PathBuf {
    let path = lab.dir.join("Dusk.png");
    image::RgbImage::from_fn(1280, 853, |x, y| {
        let (x, y) = (x as f32 / 1280.0, y as f32 / 853.0);
        let sun = ((x - 0.68).powi(2) + (y - 0.52).powi(2)).sqrt();
        let hill = 0.72 + 0.09 * (x * 7.0).sin() + 0.04 * (x * 19.0).cos();
        if y > hill {
            let d = 1.0 - (y - hill);
            return image::Rgb([(30.0 * d) as u8, (22.0 * d) as u8, (46.0 * d) as u8]);
        }
        if sun < 0.07 {
            return image::Rgb([255, 226, 160]);
        }
        let glow = (0.35 - sun).max(0.0) * 1.6;
        let c = |top: f32, low: f32| ((top + (low - top) * y) + glow * 120.0).min(255.0) as u8;
        image::Rgb([c(48.0, 236.0), c(36.0, 128.0), c(92.0, 96.0)])
    })
    .save(&path)
    .unwrap();
    path
}
