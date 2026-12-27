//! What the user chose for the sound of each microphone (`06` M3): a
//! profile it comes with, or settings of their own. Kept in
//! `microphone.json`; one microphone's can be carried to another PC as a
//! `.vantamic` file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use vanta_audio::eq::Preset;
use vanta_audio::settings::{Profile, Settings};

/// The file's extension.
pub const EXTENSION: &str = "vantamic";
/// What such a file is known by, and the shape of what is in it.
const KIND: &str = "VANTA microphone";
const FORMAT: u32 = 1;
/// A file longer than this is none of ours.
pub const MOST: usize = 64 * 1024;

/// The sound of one microphone.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// None: the user's own settings.
    pub profile: Option<Profile>,
    /// What the equaliser's bands were made from; none: drawn by hand.
    pub preset: Option<Preset>,
    pub sound: Settings,
    /// The user's own settings, while a profile is in their place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own: Option<Own>,
}

/// The user's own settings, to come back to from a profile.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    preset: Option<Preset>,
    sound: Settings,
}

impl Default for Kept {
    fn default() -> Self {
        Kept::from(Profile::Chat)
    }
}

impl From<Profile> for Kept {
    fn from(profile: Profile) -> Self {
        Kept {
            profile: Some(profile),
            preset: Some(match profile {
                Profile::Streaming => Preset::Broadcast,
                _ => Preset::Clarity,
            }),
            sound: profile.settings(),
            own: None,
        }
    }
}

/// `profile` for a microphone whose own settings are in `sound`: whether
/// it is processed, how loud it is made to be, and its room are no matter
/// of taste, and stay.
fn on_this_microphone(profile: Settings, sound: &Settings) -> Settings {
    Settings {
        on: sound.on,
        trim: sound.trim,
        room: sound.room,
        output: sound.output,
        ..profile
    }
}

impl Kept {
    /// Turns to a profile; the user's own settings stay beside it.
    pub fn turn(&mut self, profile: Profile) {
        let sound = on_this_microphone(profile.settings(), &self.sound);
        *self = Kept {
            sound,
            own: self.mine(),
            ..Kept::from(profile)
        };
    }

    /// Turns back to the user's own settings. Without any yet, the
    /// profile's are the user's from here on.
    pub fn turn_back(&mut self) {
        if self.profile.take().is_none() {
            return;
        }
        if let Some(own) = self.own.take() {
            self.preset = own.preset;
            self.sound = on_this_microphone(own.sound, &self.sound);
        }
    }

    /// The user's own settings, if there are any: these, or those a profile
    /// is in the place of.
    pub fn mine(&self) -> Option<Own> {
        match self.profile {
            Some(_) => self.own,
            None => Some(Own {
                preset: self.preset,
                sound: self.sound,
            }),
        }
    }

    /// Changed by hand: no longer a profile's, unless only what stays with
    /// the microphone changed.
    pub fn change(&mut self, change: impl FnOnce(&mut Kept)) {
        change(self);
        self.sound = Settings::from_words(&self.sound.words());
        if let Some(profile) = self.profile {
            let own = on_this_microphone(profile.settings(), &self.sound);
            if own != self.sound {
                self.profile = None;
                self.own = None;
            }
        }
    }

    /// As a file may have it: a profile is what this VANTA says it is, and
    /// every number is within its range.
    fn checked(self) -> Kept {
        let sound = Settings::from_words(&self.sound.words());
        match self.profile {
            Some(profile) => Kept {
                sound: on_this_microphone(profile.settings(), &sound),
                own: self.own.map(|own| Own {
                    sound: Settings::from_words(&own.sound.words()),
                    ..own
                }),
                ..Kept::from(profile)
            },
            None => Kept {
                sound,
                own: None,
                ..self
            },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// By Windows' name for the microphone, in small letters.
    microphones: BTreeMap<String, Kept>,
}

/// A copy of the file is kept with this at its end when it does not read.
const BAD: &str = ".bad";

/// The choices as they are now.
struct Now {
    saved: Saved,
    /// The file is there, and could not be read: it is not written over
    /// before it could.
    unread: bool,
}

static NOW: Mutex<Option<Now>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("microphone.json"))
}

impl Now {
    /// What the file at `path` has.
    fn load(path: &Path) -> Now {
        /// Another program (a backup) may have it open for a moment.
        const TRIES: u32 = 5;
        for i in 0..TRIES {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(20));
            }
            match std::fs::read(path) {
                Ok(bytes) => return Now::parse(path, &bytes),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Now {
                        saved: Saved::default(),
                        unread: false,
                    }
                }
                Err(e) if i + 1 == TRIES => crate::log::error("microphone", &e),
                Err(_) => {}
            }
        }
        Now {
            saved: Saved::default(),
            unread: true,
        }
    }

    /// What `bytes`, of the file at `path`, have. When not all of it reads
    /// (another version's, a damaged one) a copy is kept, and the
    /// microphones that do read are taken.
    fn parse(path: &Path, bytes: &[u8]) -> Now {
        let e = match serde_json::from_slice(bytes) {
            Ok(saved) => {
                return Now {
                    saved,
                    unread: false,
                }
            }
            Err(e) => e,
        };
        crate::log::error("microphone", &format!("its file does not read: {e}"));
        let mut beside = path.as_os_str().to_owned();
        beside.push(BAD);
        let copied = std::fs::write(beside, bytes);
        if let Err(e) = &copied {
            crate::log::error("microphone", e);
        }
        let all: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
        let each = all.get("microphones").and_then(|m| m.as_object());
        let known = |(guid, kept): (&String, &serde_json::Value)| {
            let kept = serde_json::from_value(kept.clone()).ok()?;
            Some((guid.clone(), kept))
        };
        Now {
            saved: Saved {
                microphones: each.into_iter().flatten().filter_map(known).collect(),
            },
            unread: copied.is_err(),
        }
    }

    /// What is to be written to the file at `path`; an error while it
    /// cannot be read. What was chosen since goes before what it has.
    fn bytes(&mut self, path: &Path) -> std::io::Result<Vec<u8>> {
        if self.unread {
            let there = Now::load(path);
            if there.unread {
                return Err(std::io::Error::other("the file there does not read"));
            }
            for (guid, kept) in there.saved.microphones {
                self.saved.microphones.entry(guid).or_insert(kept);
            }
            self.unread = false;
        }
        Ok(serde_json::to_vec_pretty(&self.saved)?)
    }
}

fn load() -> Now {
    path().map_or_else(
        || Now {
            saved: Saved::default(),
            unread: false,
        },
        |p| Now::load(&p),
    )
}

fn with<T>(f: impl FnOnce(&mut Now) -> T) -> T {
    let mut now = NOW.lock().unwrap_or_else(PoisonError::into_inner);
    f(now.get_or_insert_with(load))
}

/// What was chosen for the microphone `guid`; nothing yet: the profile for
/// talking to people.
pub fn of(guid: &str) -> Kept {
    let key = guid.to_ascii_lowercase();
    with(|now| now.saved.microphones.get(&key).copied())
        .unwrap_or_default()
        .checked()
}

/// Keeps another choice for `guid`.
/// ([`save`] writes it.)
pub fn set(guid: &str, kept: Kept) {
    with(|now| {
        now.saved
            .microphones
            .insert(guid.to_ascii_lowercase(), kept)
    });
}

/// Writes every choice to the disk.
pub fn save() -> std::io::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    let bytes = with(|now| now.bytes(&path))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    vanta_core::settings::write_whole(path, bytes)
}

#[derive(Serialize, Deserialize)]
struct File {
    kind: String,
    format: u32,
    #[serde(flatten)]
    kept: Kept,
}

/// Tests: what was read is forgotten.
pub fn forget() {
    *NOW.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

/// `kept` as a `.vantamic` file. The room is not in it: it is this one's;
/// nor is what a profile is in the place of.
pub fn to_file(kept: &Kept) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&File {
        kind: KIND.to_owned(),
        format: FORMAT,
        kept: Kept {
            sound: Settings {
                room: Settings::RAW.room,
                ..kept.sound
            },
            own: None,
            ..*kept
        },
    })
}

/// What is in a `.vantamic` file; none in another one.
pub fn from_file(bytes: &[u8]) -> Option<Kept> {
    if bytes.len() > MOST {
        return None;
    }
    let file: File = serde_json::from_slice(bytes).ok()?;
    (file.kind == KIND && file.format <= FORMAT).then(|| file.kept.checked())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::settings::Engine;

    #[test]
    fn a_file_brings_the_same_sound_to_another_pc() {
        let own = Kept {
            profile: None,
            preset: None,
            sound: Settings {
                engine: Engine::Classic,
                trim: 4.5,
                room: [0.5; vanta_audio::quiet::BANDS],
                ..Profile::Streaming.settings()
            },
            own: None,
        };
        let back = from_file(&to_file(&own).unwrap()).expect("one of ours");
        assert_eq!(back.profile, None);
        assert_eq!(back.sound.trim, 4.5);
        assert_eq!(back.sound.room, Settings::RAW.room, "the room stays here");
        for profile in Profile::ALL {
            let kept = Kept::from(profile);
            assert_eq!(from_file(&to_file(&kept).unwrap()), Some(kept));
        }
    }

    #[test]
    fn another_file_and_nonsense_in_one_are_no_harm() {
        assert_eq!(from_file(b""), None);
        assert_eq!(from_file(br#"{"kind":"else","format":1}"#), None);
        assert_eq!(
            from_file(br#"{"kind":"VANTA microphone","format":9}"#),
            None
        );
        // What is missing is as it comes; what is too much is cut.
        let file = br#"{"kind":"VANTA microphone","format":1,
            "sound":{"air":900.0,"eq":true}}"#;
        let kept = from_file(file).unwrap();
        assert_eq!(kept, Kept::default(), "a profile is what it is");
        let file = br#"{"kind":"VANTA microphone","format":1,"profile":null,
            "sound":{"trim":900.0,"eq":true}}"#;
        let kept = from_file(file).unwrap();
        assert_eq!((kept.sound.trim, kept.sound.eq), (24.0, true));
    }

    fn saved(all: &[(&str, Kept)]) -> Saved {
        let all = all.iter().map(|(guid, kept)| ((*guid).to_owned(), *kept));
        Saved {
            microphones: all.collect(),
        }
    }

    /// A file that was not read once was taken for an empty one, and the
    /// next change wrote over it: every other microphone's sound was gone.
    #[test]
    fn what_could_not_be_read_is_not_written_over() {
        let dir = std::env::temp_dir().join(format!("vanta-mic-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("microphone.json");
        // A folder in its place reads as no file does.
        std::fs::create_dir_all(&file).unwrap();
        let mut now = Now::load(&file);
        assert!(now.unread);
        let mine = Kept::from(Profile::Streaming);
        now.saved.microphones.insert("a".into(), mine);
        assert!(now.bytes(&file).is_err());
        // It reads again: the one chosen since counts, the others are back.
        std::fs::remove_dir(&file).unwrap();
        let other = Kept::from(Profile::NoisyRoom);
        let there = saved(&[("a", Kept::default()), ("b", other)]);
        std::fs::write(&file, serde_json::to_vec(&there).unwrap()).unwrap();
        let written: Saved = serde_json::from_slice(&now.bytes(&file).unwrap()).unwrap();
        assert_eq!(written, saved(&[("a", mine), ("b", other)]));
        // None there yet: nothing to be careful of.
        assert!(!Now::load(&dir.join("none.json")).unread);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn of_a_damaged_file_a_copy_and_what_reads_are_kept() {
        let dir = std::env::temp_dir().join(format!("vanta-mic-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("microphone.json");
        let kept = Kept::from(Profile::NoisyRoom);
        let mut all = serde_json::to_value(saved(&[("a", kept), ("b", kept)])).unwrap();
        // As a later version may write it.
        all["microphones"]["b"]["profile"] = "whisper".into();
        let bytes = serde_json::to_vec(&all).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        let now = Now::load(&file);
        assert!(!now.unread);
        assert_eq!(now.saved, saved(&[("a", kept)]));
        let copy = std::fs::read(dir.join("microphone.json.bad")).unwrap();
        assert_eq!(copy, bytes);
        std::fs::write(&file, b"{").unwrap();
        assert_eq!(Now::load(&file).saved, Saved::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// "Custom" only took the name off the profile: the user's own settings
    /// were gone with the first profile tried.
    #[test]
    fn the_users_own_settings_come_back_after_a_profile() {
        let mut kept = Kept::from(Profile::Streaming);
        kept.change(|k| {
            k.sound.hum = true;
            k.sound.strength = 0.9;
            k.preset = Some(Preset::Podcast);
        });
        let own = kept;
        assert_eq!((own.profile, own.own), (None, None));
        for profile in Profile::ALL {
            kept.turn(profile);
            assert_eq!(kept.profile, Some(profile));
        }
        // What stays with the microphone does, and VANTA started again.
        kept.change(|k| k.sound.output = -3.0);
        let written = serde_json::to_vec(&kept).unwrap();
        let read: Kept = serde_json::from_slice(&written).unwrap();
        assert_eq!(read.checked(), kept);
        assert_eq!(from_file(&to_file(&kept).unwrap()).unwrap().own, None);
        kept.turn_back();
        assert_eq!((kept.profile, kept.preset), (None, own.preset));
        let sound = Settings {
            output: -3.0,
            ..own.sound
        };
        assert_eq!((kept.sound, kept.own), (sound, None));
        // Pressed again it changes nothing.
        let same = kept;
        kept.turn_back();
        assert_eq!(kept, same);
        // Without any, the profile's are the first.
        let mut kept = Kept::from(Profile::Chat);
        kept.turn_back();
        assert_eq!(kept.profile, None);
        assert_eq!(kept.sound, Profile::Chat.settings());
    }

    /// The files of the versions before have none beside a profile.
    #[test]
    fn a_file_without_own_settings_reads_and_none_are_written() {
        let kept = Kept::from(Profile::Chat);
        let written = serde_json::to_value(kept).unwrap();
        assert!(written.get("own").is_none());
        let read: Kept = serde_json::from_value(written).unwrap();
        assert_eq!(read, kept);
    }

    #[test]
    fn a_change_by_hand_is_no_profile_but_the_microphones_own_stays() {
        let mut kept = Kept::from(Profile::Chat);
        kept.change(|k| k.sound.trim = 7.0);
        kept.change(|k| k.sound.output = -3.0);
        assert_eq!(kept.profile, Some(Profile::Chat));
        kept.turn(Profile::Streaming);
        assert_eq!((kept.sound.trim, kept.sound.output), (7.0, -3.0));
        assert_eq!(kept.preset, Some(Preset::Broadcast));
        assert_eq!(kept.checked(), kept);
        kept.change(|k| k.sound.hum = true);
        assert_eq!(kept.profile, None);
        kept.turn(Profile::Streaming);
        assert!(!kept.sound.hum);
        // Nothing leaves its range.
        kept.change(|k| k.sound.trim = 1e9);
        assert_eq!(kept.sound.trim, 24.0);
    }
}
