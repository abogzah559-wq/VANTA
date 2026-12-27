//! A choice among the apps, in a group of the Capture page: whose sound is
//! left out (`05` C3), whom the instant replay is for (C5), who is recorded
//! without being asked for (C6), which games are captured from inside (C7).
//!
//! A row with a switch for each app that [`super::capture_apps`] lists, and
//! one for an app that is not listed, whose program the user chooses. The
//! apps are read only while they are asked for; the page is made again when
//! there is another to list.

use std::rc::Rc;

use vanta_core::settings::Settings;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::picture::Picture;
use vanta_ui::Poster;
use windows::core::Result;

use super::capture_apps::{self, App, Follows, Of};
use super::capture_page::{save, saved, Spots};
use crate::file_dialog::{self, FileDialog, Owner};
use crate::i18n::{tr, trf};

/// An app's icon, DIPs.
const PICTURE: f32 = 32.0;

/// What is chosen, and how it is asked for.
pub(super) struct Choice {
    pub of: Of,
    /// The apps are asked for with these settings.
    pub asked: fn(&Settings) -> bool,
    /// Where the settings keep the programs chosen.
    pub kept: fn(&mut Settings) -> &mut Vec<String>,
    /// Whether a switch that is on has its app among those.
    pub on_is_kept: bool,
    /// What a row says with its switch on, and off.
    pub says: [&'static str; 2],
    /// The row for one that is not listed: its name, the one it is known
    /// by, which no other row of the page has, and what it says.
    pub other: &'static str,
    pub another: &'static str,
    pub caption: &'static str,
    /// The title of the dialog that asks for its program.
    pub title: &'static str,
    /// Whether an app is one to choose at all.
    pub may: fn(&App) -> bool,
    /// Asks the user before an app (its program, its name) is chosen, and
    /// then calls [`Choice::add`].
    pub first: Option<fn(&str, &str)>,
}

/// The rows of a [`Choice`].
pub(super) struct Rows {
    choice: &'static Choice,
    pub apps: Vec<(App, SettingRow, Toggle)>,
    another: SettingRow,
    add: Button,
    /// The apps are followed while they are listed.
    _watch: Option<Follows>,
}

impl Choice {
    /// Keeps the app at `path` among those chosen, or takes it out.
    pub fn keep(&self, s: &mut Settings, path: &str, kept: bool) {
        let all = (self.kept)(s);
        all.retain(|p| !capture_apps::same(p, path));
        if kept {
            all.push(path.to_owned());
        }
    }

    /// The user pointed out the app whose program is `path`.
    pub fn choose(&self, path: &str) {
        match self.first {
            Some(first) => first(path, &capture_apps::name_of(path)),
            None => self.add(path),
        }
    }

    /// The app whose program is `path` is chosen too; the page lists it.
    pub fn add(&self, path: &str) {
        save(|s| self.keep(s, path, true));
        super::capture_page::again();
    }

    /// The apps are asked for now, or no more: a switch or a list over
    /// them changed.
    pub fn asked_again(&self) {
        if (self.asked)(&saved()) {
            super::capture_page::again();
        }
    }

    /// The apps to choose from, while they are asked for.
    fn listed(&self) -> Option<Vec<App>> {
        let mut s = saved();
        (self.asked)(&s).then(|| {
            let mut apps = capture_apps::listed(self.of, (self.kept)(&mut s));
            apps.retain(self.may);
            apps
        })
    }

    /// An app that was not listed is there, or one's icon was read.
    fn follow(&self, shown: &[String]) {
        let now = self.listed().unwrap_or_default();
        if !now.iter().map(App::told).eq(shown.iter().cloned()) {
            super::capture_page::again();
        }
    }

    pub fn build(&'static self, b: &mut Builder, spots: &mut Spots) -> Result<Rows> {
        let cx = Rc::clone(b.cx());
        let look = (
            (PICTURE * cx.scale).round() as u32,
            cx.theme == vanta_ui::tokens::Theme::Light,
        );
        let listed = self.listed();
        let watch = listed.as_ref().and_then(|apps| {
            let shown = apps.iter().map(App::told).collect::<Vec<_>>();
            let kept = (self.kept)(&mut saved()).clone();
            let changed = move || self.follow(&shown);
            capture_apps::watch(&cx.ui, self.of, look, kept, changed)
        });

        let mut apps = Vec::new();
        for app in listed.unwrap_or_default() {
            let toggle = Toggle::new(&cx, b.tree(), "")?;
            toggle.on_change({
                let (path, name) = (app.path.clone(), app.name.clone());
                move |on| {
                    let kept = on == self.on_is_kept;
                    match self.first {
                        Some(first) if kept => first(&path, &name),
                        _ => save(|s| self.keep(s, &path, kept)),
                    }
                }
            });
            let picture = Picture::new(&cx, b.tree(), PICTURE);
            let trailing = Trailing::Toggle(toggle.clone());
            let row = SettingRow::new(&cx, b.tree(), None, &app.name, Some(" "), trailing)?
                .wrap(b.tree())
                .lead(b.tree(), &picture);
            picture.set_pixels(app.icon.clone())?;
            b.still(picture);
            apps.push((app, row, toggle));
        }

        let add = Button::new(&cx, b.tree(), tr("Choose…"), Variant::Secondary)?
            .named(&trf("{}, {}", &[&tr("Choose…"), &tr(self.another)]))
            .describe(tr(self.caption));
        add.on_invoke({
            let ui = Rc::downgrade(&cx.ui);
            move || {
                if let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) {
                    self.ask(poster);
                }
            }
        });
        let another = spots.row(b, self.another, vanta_ui::widgets::Widget::node(&add))?;
        another.set_text(tr(self.other), Some(tr(self.caption)))?;
        Ok(Rows {
            choice: self,
            apps,
            another,
            add,
            _watch: watch,
        })
    }

    /// Asks for an app's program, on a thread of its own (the dialog waits
    /// until it is closed).
    fn ask(&'static self, poster: Poster) {
        let owner = Owner::clicked();
        let named = std::thread::Builder::new().name("capture-app".into());
        let asks = move || {
            let ask = |d: FileDialog| {
                d.set_title(tr(self.title))
                    .add_filter(file_dialog::kind(tr("Programs")), &["exe"])
                    .pick_file()
            };
            if let Some(path) = file_dialog::over(owner, ask) {
                poster.post(move || self.choose(&path.to_string_lossy()));
            }
        };
        if let Err(e) = named.spawn(asks) {
            crate::log::error("capture page", &e);
        }
    }
}

impl Rows {
    /// The rows for the group, in order.
    pub fn all(&self) -> impl Iterator<Item = SettingRow> + '_ {
        let apps = self.apps.iter().map(|(_, row, _)| row.clone());
        apps.chain([self.another.clone()])
    }

    /// What the user chose the app at `path` with.
    pub fn control(&self, path: &str) -> vanta_ui::layout::NodeId {
        use vanta_ui::widgets::Widget;
        let its = |(app, _, _): &&(App, SettingRow, Toggle)| capture_apps::same(&app.path, path);
        let toggle = self.apps.iter().find(its);
        toggle.map_or_else(|| self.add.node(), |(_, _, t)| t.node())
    }

    /// Whether each of them shows, by the settings.
    pub fn shown(&self, s: &Settings) -> impl Iterator<Item = bool> {
        std::iter::repeat_n((self.choice.asked)(s), self.apps.len() + 1)
    }

    /// The button takes input.
    pub fn live(&self, b: &mut Builder) {
        b.live(self.add.clone());
    }

    /// The switches, as the settings have them.
    pub fn show(&self, s: &Settings) -> Result<()> {
        let mut s = s.clone();
        let kept = (self.choice.kept)(&mut s);
        for (app, row, toggle) in &self.apps {
            let is_kept = kept.iter().any(|p| capture_apps::same(p, &app.path));
            let on = is_kept == self.choice.on_is_kept;
            toggle.set_on(on)?;
            let [with, without] = self.choice.says;
            row.set_text(&app.name, Some(tr(if on { with } else { without })))?;
        }
        Ok(())
    }
}
