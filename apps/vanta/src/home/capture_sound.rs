//! The Capture page's "Audio" group (`05` C3): what of the PC's sound is
//! recorded, how loud, the microphone, and whether the two are kept in
//! tracks of their own.
//!
//! "Everything but some apps" lists the apps with a switch each
//! ([`super::capture_choice`]); one that begins to play while they are shown
//! is added to them.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_capture::listen::Listen;
use vanta_capture::sound::Voice;
use vanta_core::settings::Settings;
use vanta_shell::audio::{self, Endpoint, Watch};
use vanta_ui::layout::NodeId;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Range, Widget};
use windows::core::Result;

use super::capture_apps::{self, Of};
use super::capture_choice::{Choice, Rows};
use super::capture_page::{save, saved, Spots};
use crate::i18n::{tr, trf};

/// What of the PC's sound is recorded: the settings' word, its name and
/// what it means.
const KINDS: [(&str, &str, &str); 3] = [
    (
        "all",
        "All apps",
        "Games, calls and music: all that plays on Windows' default output.",
    ),
    (
        "game",
        "Only the game",
        "Nothing else is heard. A video of the whole screen has all apps.",
    ),
    (
        "but",
        "All but some",
        "Turn off the apps to leave out. An app that plays on another output than Windows' default one is not recorded.",
    ),
];

/// What a way of [`KINDS`] means while Windows' default output is `output`
/// (empty: it is not known yet).
fn kind_says(kind: usize, output: &str) -> String {
    match KINDS[kind].0 {
        "all" if !output.is_empty() => trf(
            "Games, calls and music: all that plays on {}, Windows' default output.",
            &[&output],
        ),
        _ => tr(KINDS[kind].2).to_owned(),
    }
}

/// How loud each is recorded, percent.
const LOUD: (f64, f64, f64) = (10.0, 200.0, 5.0);

/// The apps that are left out.
static LEFT_OUT: Choice = Choice {
    of: Of::Sound,
    asked: |s| s.capture_sound && KINDS[kind_of(s)].0 == "but",
    kept: |s| &mut s.capture_left_out,
    on_is_kept: false,
    says: ["Recorded", "Left out"],
    other: "Another app",
    another: "Another app",
    caption: "One that plays nothing now.",
    title: "Leave out an app",
    may: |_| true,
    first: None,
};

/// The microphone Windows uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mic {
    /// Windows did not say yet.
    Unread,
    None,
    Muted,
    /// Its name.
    There(String),
}

impl Mic {
    fn of(input: &Endpoint) -> Self {
        match input {
            Endpoint {
                available: false, ..
            } => Self::None,
            Endpoint { muted: true, .. } => Self::Muted,
            _ => Self::There(input.name.clone()),
        }
    }

    fn says(&self, on: bool) -> String {
        match self {
            Self::There(name) => trf("Your voice, from {}.", &[name]),
            Self::Muted if on => {
                tr("Muted in Windows now: until it isn't, your voice is not in the videos.").into()
            }
            Self::None => tr("Windows has none now. Once it does, your voice is recorded.").into(),
            _ => tr("Your voice, from the microphone Windows uses.").into(),
        }
    }
}

thread_local! {
    static FAKE_MIC: RefCell<Option<Mic>> = const { RefCell::new(None) };
}

/// Tests: the microphone is this one, and Windows is not asked.
pub fn use_fake_mic(mic: Option<Mic>) {
    FAKE_MIC.with(|f| *f.borrow_mut() = mic);
}

fn kind_of(s: &Settings) -> usize {
    let word = s.capture_listen.as_str();
    KINDS.iter().position(|(w, ..)| *w == word).unwrap_or(0)
}

/// What the recorder is asked to hear of the PC; `None`: nothing.
pub fn listen(s: &Settings) -> Option<Listen> {
    s.capture_sound.then(|| match KINDS[kind_of(s)].0 {
        "game" => Listen::Game,
        "but" => {
            let files = s.capture_left_out.iter();
            Listen::But(files.map(|p| capture_apps::file_of(p)).collect())
        }
        _ => Listen::Everything,
    })
}

/// How many sound tracks the videos have.
pub fn tracks(s: &Settings) -> u32 {
    match (s.capture_sound, s.capture_mic) {
        (false, false) => 0,
        (true, true) if s.capture_apart => 3,
        _ => 1,
    }
}

fn percent(v: f64) -> String {
    trf("{}%", &[&format!("{v:.0}")])
}

/// The group's controls, set again from the settings after each change.
pub struct Controls {
    cx: Rc<Context>,
    group: SettingGroup,
    pc: (SettingRow, Toggle),
    kind: (SettingRow, Select),
    apps: Rows,
    volume: (SettingRow, Slider),
    mic: (SettingRow, Toggle),
    heard: RefCell<Mic>,
    /// Windows' default output, by its name.
    output: RefCell<String>,
    mic_volume: (SettingRow, Slider),
    tracks: (SettingRow, Segmented),
    /// The two are followed.
    _watch: Option<Watch>,
}

impl Controls {
    pub fn show(&self, s: &Settings) -> Result<()> {
        let muted = crate::recorder_host::status().muted;
        self.pc.1.set_on(s.capture_sound)?;
        let says = if s.capture_sound && muted[Voice::Pc as usize] {
            tr("Muted in your videos by its shortcut now.")
        } else {
            tr(pc_words(s))
        };
        self.pc.0.set_text(tr("The PC's sound"), Some(says))?;
        let kind = kind_of(s);
        let (row, select) = &self.kind;
        select.set_chosen(Some(kind))?;
        let says = if KINDS[kind].0 == "but" && self.apps.apps.is_empty() {
            tr("No app plays now. Start one and it is here, or choose it.").to_owned()
        } else {
            kind_says(kind, &self.output.borrow())
        };
        row.set_text(tr("Apps in the recording"), Some(&says))?;
        self.apps.show(s)?;
        let volume = f64::from(s.capture_volume) * 100.0;
        self.volume.1.set_value(volume)?;
        let says = trf(
            "{}% in the recording; what you hear stays as it is.",
            &[&format!("{volume:.0}")],
        );
        self.volume.0.set_text(tr("The PC's volume"), Some(&says))?;
        self.mic.1.set_on(s.capture_mic)?;
        let says = if s.capture_mic && muted[Voice::Mic as usize] {
            tr("Muted in your videos by its shortcut now.").to_owned()
        } else {
            self.heard.borrow().says(s.capture_mic)
        };
        self.mic.0.set_text(tr("Microphone"), Some(&says))?;
        let volume = f64::from(s.capture_mic_volume) * 100.0;
        self.mic_volume.1.set_value(volume)?;
        let says = trf(
            "{}% in the recording; what others hear stays as it is.",
            &[&format!("{volume:.0}")],
        );
        let (row, _) = &self.mic_volume;
        row.set_text(tr("Your voice's volume"), Some(&says))?;
        let (row, apart) = &self.tracks;
        apart.select(usize::from(!s.capture_apart))?;
        row.set_text(tr("Sound tracks"), Some(tr(tracks_words(s.capture_apart))))?;

        let mut keep = vec![true, s.capture_sound];
        keep.extend(self.apps.shown(s));
        keep.extend([
            s.capture_sound,
            true,
            s.capture_mic,
            s.capture_sound && s.capture_mic,
        ]);
        let group = self.group.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = group.show_only(tree, &keep) {
                crate::log::error("capture page", &e);
            }
        });
        Ok(())
    }
}

fn pc_words(s: &Settings) -> &'static str {
    match (s.capture_sound, s.capture_mic) {
        (true, _) => "What the PC plays is in your videos.",
        (false, true) => "Off: your videos have your voice alone.",
        (false, false) => "Off, as the microphone is: your videos are silent.",
    }
}

fn tracks_words(apart: bool) -> &'static str {
    if apart {
        "Players play the two together. In an editor, each is also there on its own."
    } else {
        "The PC and your voice in one track."
    }
}

/// The group, at the end of `column`.
pub(super) fn build(b: &mut Builder, column: NodeId, spots: &mut Spots) -> Result<Controls> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();

    let pc = spots.switch(
        b,
        "The PC's sound",
        tr("What the PC plays is in your videos."),
    )?;
    pc.1.on_change(|on| {
        save(|s| s.capture_sound = on);
        LEFT_OUT.asked_again();
    });

    let names = KINDS.map(|(_, n, _)| tr(n).to_owned());
    let title = tr("Apps in the recording");
    let kind = Select::new(&cx, &layer, b.tree(), title, &names, None)?;
    kind.on_change(|i| {
        if let Some((word, ..)) = KINDS.get(i) {
            save(|s| s.capture_listen = (*word).into());
            // The apps are read only when they are asked for.
            super::capture_page::again();
        }
    });
    let kind = (spots.row(b, "Apps in the recording", kind.node())?, kind);

    let apps = LEFT_OUT.build(b, spots)?;

    let volume = loudness(b, spots, "The PC's volume", |s, v| s.capture_volume = v)?;
    let mic = spots.switch(b, "Microphone", " ")?;
    mic.1.on_change(|on| save(|s| s.capture_mic = on));
    let mic_volume = loudness(b, spots, "Your voice's volume", |s, v| {
        s.capture_mic_volume = v;
    })?;
    let words = [tr("Separate"), tr("Together")];
    let tracks = Segmented::new(&cx, b.tree(), tr("Sound tracks"), &words, 0)?;
    tracks.on_change(|i| save(|s| s.capture_apart = i == 0));
    let tracks = (spots.row(b, "Sound tracks", tracks.node())?, tracks);

    let mut rows = vec![pc.0.clone(), kind.0.clone()];
    rows.extend(apps.all());
    rows.extend([
        volume.0.clone(),
        mic.0.clone(),
        mic_volume.0.clone(),
        tracks.0.clone(),
    ]);
    let group = SettingGroup::new(&cx, b.tree(), tr("Audio"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(kind.1.clone());
    apps.live(b);
    b.live(volume.1.clone());
    b.live(mic_volume.1.clone());
    b.live(tracks.1.clone());
    let fake = FAKE_MIC.with(|f| f.borrow().clone());
    let follows = if fake.is_some() {
        None
    } else {
        watch_devices(&cx)
    };
    Ok(Controls {
        cx,
        group,
        pc,
        kind,
        apps,
        volume,
        mic,
        heard: RefCell::new(fake.unwrap_or(Mic::Unread)),
        output: RefCell::default(),
        mic_volume,
        tracks,
        _watch: follows,
    })
}

/// Follows the microphone and the output Windows uses while the page is
/// there.
fn watch_devices(cx: &Rc<Context>) -> Option<Watch> {
    let poster = cx.ui.poster().ok()?;
    Some(audio::watch(move |state| {
        let mic = Mic::of(&state.input);
        let output = state.output.name.clone();
        poster.post(move || {
            let Some(me) = super::capture_page::sound() else {
                return;
            };
            if *me.heard.borrow() != mic || *me.output.borrow() != output {
                *me.heard.borrow_mut() = mic;
                *me.output.borrow_mut() = output;
                if let Err(e) = me.show(&saved()) {
                    crate::log::error("capture page", &e);
                }
            }
        });
    }))
}

/// How loud one of the two is recorded.
fn loudness(
    b: &mut Builder,
    spots: &mut Spots,
    name: &'static str,
    set: fn(&mut Settings, f32),
) -> Result<(SettingRow, Slider)> {
    let cx = Rc::clone(b.cx());
    let (min, max, step) = LOUD;
    let range = Range {
        min,
        max,
        value: 100.0,
        step,
    };
    let slider = Slider::new(&cx, b.tree(), tr(name), range)?
        .default_value(100.0)
        .format(percent);
    slider.on_settle(move |v| save(|s| set(s, (v / 100.0) as f32)));
    let row = spots.row(b, name, slider.node())?;
    Ok((row, slider))
}

/// Leaves out the app whose program is `path`; the page lists it.
pub fn add_app(path: &str) {
    LEFT_OUT.add(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "All you hear" was no more than what one device plays.
    #[test]
    fn the_output_that_is_recorded_is_named() {
        let all = kind_says(0, "Speakers");
        assert!(all.contains("Speakers"), "{all}");
        assert_eq!(kind_says(0, ""), KINDS[0].2);
        for (kind, (word, ..)) in KINDS.iter().enumerate() {
            // One app alone is heard whatever it plays on.
            let told = kind_says(kind, "").contains("Windows' default");
            assert_eq!(told, *word != "game");
        }
    }

    #[test]
    fn the_settings_say_what_is_heard_and_in_how_many_tracks() {
        let mut s = Settings::default();
        assert_eq!((listen(&s), tracks(&s)), (Some(Listen::Everything), 3));
        s.capture_listen = "game".into();
        assert_eq!(listen(&s), Some(Listen::Game));
        s.capture_listen = "but".into();
        LEFT_OUT.keep(&mut s, r"C:\Chat\app-1\Chat.exe", true);
        LEFT_OUT.keep(&mut s, r"C:\Chat\app-2\chat.exe", true);
        assert_eq!(listen(&s), Some(Listen::But(vec!["chat.exe".into()])));
        LEFT_OUT.keep(&mut s, r"D:\Chat.exe", false);
        assert_eq!(listen(&s), Some(Listen::But(vec![])));
        s.capture_apart = false;
        assert_eq!(tracks(&s), 1);
        s.capture_apart = true;
        s.capture_mic = false;
        assert_eq!(tracks(&s), 1);
        s.capture_sound = false;
        assert_eq!((listen(&s), tracks(&s)), (None, 0));
    }
}
