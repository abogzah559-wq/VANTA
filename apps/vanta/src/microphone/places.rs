//! Where the microphone effect stands in the registry (`06` M1), and what
//! putting it there and taking it away writes. Nothing here touches
//! Windows: it reads through the ledger's [`System`] and says what to
//! change; the ledger keeps what was there before.
//!
//! Three things are written: the library as a COM class and an "Audio
//! Processing Object" of the machine; Windows' setting that lets its audio
//! engine load a library Microsoft has not signed; and, for the chosen
//! microphone, the effect among its endpoint effects, where it hears the
//! sound after any the sound card's maker put there. The endpoint's place is the one every
//! program's sound goes through, whatever it asks for, with one effect for
//! all of them.

use std::path::Path;

use vanta_core::ledger::{Change, Hive, System, Target, Value};

/// The effect's class (`vanta_apo::EFFECT`), as the registry has it.
pub const CLASS: &str = "{5B0B6D0C-7A2E-4C1F-9F53-1D8A7E94C0B2}";
/// Its name in Windows.
const NAME: &str = "VANTA microphone";
const AUTHOR: &str = "VANTA";

/// Windows' audio settings; `DisableProtectedAudioDG` is in it.
const AUDIO: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Audio";
const UNSIGNED: &str = "DisableProtectedAudioDG";
/// Windows' microphones, a key each.
pub const CAPTURE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Capture";

/// `IAudioProcessingObject`.
const INTERFACE: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";
/// `APO_FLAG_INPLACE` and "both sides the same": `vanta_apo`'s `FLAGS`.
const FLAGS: u32 = 15;

/// Windows' property for an effect's class (`PKEY_FX_…`), by its number.
const EFFECTS: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d}";
/// Windows' property for the modes an effect is used in, by its number.
const MODES: &str = "{d3993a3f-99c2-4402-b5ec-a92a0367664b}";
/// "Audio enhancements" of a microphone turned off (`1`).
const OFF: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
/// From this build on Windows uses the endpoint's effects all the same with
/// the enhancements off: seen on it (`_dev/research/apo.md`); before
/// Windows 11 it used none, and between the two nobody looked.
const SPARED: u32 = 26300;
const WINDOWS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const BUILD: &str = "CurrentBuildNumber";
/// `AUDIO_SIGNALPROCESSINGMODE_DEFAULT`.
const DEFAULT_MODE: &str = "{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}";
const NOTHING: &str = "{00000000-0000-0000-0000-000000000000}";

/// The numbers a place for effects has: the list (Windows 10 1803 and
/// later), the single one before it, and the one of Windows 7. Windows does
/// not look at the list while there is a single one, even an empty one: seen
/// on 26300, and not what Microsoft writes (`_dev/research/apo.md`).
struct Place {
    list: u32,
    single: u32,
    old: Option<u32>,
}

/// For every program's own stream.
const STREAM: Place = Place {
    list: 13,
    single: 5,
    old: Some(1),
};
/// For the streams of one mode.
const MODE: Place = Place {
    list: 14,
    single: 6,
    old: None,
};
/// For the microphone itself.
const ENDPOINT: Place = Place {
    list: 15,
    single: 7,
    old: Some(2),
};

const REG_MULTI_SZ: u32 = 7;

fn machine(key: String, name: &str) -> Target {
    Target::Registry {
        hive: Hive::Machine,
        key,
        name: name.to_owned(),
    }
}

/// The key of a microphone's effects.
pub fn effects_key(guid: &str) -> String {
    format!(r"{CAPTURE}\{guid}\FxProperties")
}

/// Whether `guid` is one as Windows names its microphones ("{…}").
pub fn is_microphone(guid: &str) -> bool {
    guid.strip_prefix('{')
        .and_then(|g| g.strip_suffix('}'))
        .is_some_and(vanta_core::tweaks::is_guid)
}

/// The part of Windows' name for a device (`{0.0.1.00000000}.{…}`) that
/// is this microphone's; none for one that plays.
pub fn guid_of(id: &str) -> Option<&str> {
    id.strip_prefix("{0.0.1.00000000}.")
        .filter(|guid| is_microphone(guid))
}

fn multi(items: &[String]) -> Value {
    let mut units: Vec<u16> = Vec::new();
    for item in items {
        units.extend(item.encode_utf16());
        units.push(0);
    }
    units.push(0);
    Value::Registry {
        kind: REG_MULTI_SZ,
        bytes: units.into_iter().flat_map(u16::to_le_bytes).collect(),
    }
}

/// The strings of a value: one, or a list.
fn strings(value: &Value) -> Vec<String> {
    let Value::Registry { kind, bytes } = value else {
        return Vec::new();
    };
    if !matches!(*kind, Value::REG_SZ | REG_MULTI_SZ) {
        return Vec::new();
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    units
        .split(|u| *u == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// The classes in a value, those that name none left out.
fn classes(value: &Value) -> Vec<String> {
    let mut out = strings(value);
    out.retain(|c| c != NOTHING);
    out
}

/// Whether the effect is among those in `value`.
pub fn has_ours(value: &Value) -> bool {
    strings(value).iter().any(|c| c.eq_ignore_ascii_case(CLASS))
}

/// Whether Windows has `class` as an effect.
fn is_effect(sys: &dyn System, class: &str) -> bool {
    let object = format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{class}");
    sys.read(&machine(object, "NumAPOInterfaces"))
        .is_ok_and(|v| v.as_dword().is_some())
}

/// Whether nothing at all goes by `class`: what an effect taken off the
/// computer leaves behind. Windows then uses none of its list.
fn is_nothing(sys: &dyn System, class: &str) -> bool {
    let server = format!(r"SOFTWARE\Classes\CLSID\{class}\InprocServer32");
    !is_effect(sys, class)
        && sys
            .read(&machine(server, ""))
            .is_ok_and(|v| v == Value::Missing)
}

/// A microphone's effects as they are.
struct Now<'a> {
    sys: &'a dyn System,
    key: String,
}

impl Now<'_> {
    fn read(&self, set: &str, number: u32) -> Result<Value, String> {
        self.sys
            .read(&machine(self.key.clone(), &format!("{set},{number}")))
    }

    /// The effects of `place` Windows uses: its single one, else its list.
    fn effects(&self, place: &Place) -> Result<Vec<String>, String> {
        let single = classes(&self.read(EFFECTS, place.single)?);
        if !single.is_empty() {
            return Ok(single);
        }
        Ok(classes(&self.read(EFFECTS, place.list)?))
    }
}

/// Whether the microphone's enhancements are off, and with them the effect.
fn turned_off(sys: &dyn System, guid: &str) -> Result<bool, String> {
    let off = sys.read(&machine(effects_key(guid), OFF))?;
    if off.as_dword().is_none_or(|v| v == 0) {
        return Ok(false);
    }
    let build = sys.read(&machine(WINDOWS.to_owned(), BUILD))?;
    let build = strings(&build).first().and_then(|b| b.parse().ok());
    Ok(build.is_none_or(|b: u32| b < SPARED))
}

/// What makes the effect the microphone `guid`'s, on this computer as `sys`
/// reads it; [`library`] comes with it.
pub fn put(sys: &dyn System, guid: &str) -> Result<Vec<Change>, String> {
    if !is_microphone(guid) {
        return Err(format!("{guid}: not a microphone"));
    }
    let mut out = Vec::new();
    let key = effects_key(guid);
    let mut set = |set: &str, number: u32, value: Value| {
        out.push(Change {
            target: machine(key.clone(), &format!("{set},{number}")),
            value,
        });
    };
    let now = Now {
        sys,
        key: key.clone(),
    };
    let (stream, mode, mut endpoint) = (
        now.effects(&STREAM)?,
        now.effects(&MODE)?,
        now.effects(&ENDPOINT)?,
    );
    let modes = [DEFAULT_MODE.to_owned()];
    if stream.is_empty() && mode.is_empty() && endpoint.is_empty() {
        // Windows 10 looks at Windows 7's places only while there are no
        // others, 11 always: what is in them moves to the same ones of
        // today, and is used once by both.
        for (place, modes_at) in [(&STREAM, 5), (&ENDPOINT, 7)] {
            let Some(number) = place.old else { continue };
            let old = classes(&now.read(EFFECTS, number)?);
            if old.is_empty() {
                continue;
            }
            set(EFFECTS, number, Value::Missing);
            if place.list == ENDPOINT.list {
                endpoint = old;
            } else {
                set(EFFECTS, place.list, multi(&old));
                set(MODES, modes_at, multi(&modes));
            }
        }
    }
    endpoint.retain(|c| !c.eq_ignore_ascii_case(CLASS) && !is_nothing(sys, c));
    // Windows hands a microphone's sound to the list from its end to its
    // beginning: the first is the last to touch it.
    endpoint.insert(0, CLASS.to_owned());
    set(EFFECTS, ENDPOINT.list, multi(&endpoint));
    if now.read(EFFECTS, ENDPOINT.single)? != Value::Missing {
        set(EFFECTS, ENDPOINT.single, Value::Missing);
    }
    let mut used = strings(&now.read(MODES, 7)?);
    if !used.iter().any(|m| m.eq_ignore_ascii_case(DEFAULT_MODE)) {
        used.push(DEFAULT_MODE.to_owned());
        set(MODES, 7, multi(&used));
    }
    if turned_off(sys, guid)? {
        out.push(Change {
            target: machine(key.clone(), OFF),
            value: Value::dword(0),
        });
    }
    Ok(out)
}

/// `dll` for the whole computer: a COM class, an effect, and the audio
/// engine allowed to load it.
pub fn library(dll: &Path) -> Vec<Change> {
    let class = format!(r"SOFTWARE\Classes\CLSID\{CLASS}");
    let object = format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{CLASS}");
    let mut out = Vec::new();
    let mut add = |key: &str, name: &str, value: Value| {
        out.push(Change {
            target: machine(key.to_owned(), name),
            value,
        });
    };
    add(&class, "", Value::sz(NAME));
    let server = format!(r"{class}\InprocServer32");
    add(&server, "", Value::sz(&dll.to_string_lossy()));
    add(&server, "ThreadingModel", Value::sz("Both"));
    add(&object, "FriendlyName", Value::sz(NAME));
    add(&object, "Copyright", Value::sz(AUTHOR));
    for (name, number) in [
        ("MajorVersion", 1),
        ("MinorVersion", 0),
        ("Flags", FLAGS),
        ("MinInputConnections", 1),
        ("MaxInputConnections", 1),
        ("MinOutputConnections", 1),
        ("MaxOutputConnections", 1),
        ("MaxInstances", u32::MAX),
        ("NumAPOInterfaces", 1),
    ] {
        add(&object, name, Value::dword(number));
    }
    add(&object, "APOInterface0", Value::sz(INTERFACE));
    add(AUDIO, UNSIGNED, Value::dword(1));
    out
}

/// What takes the effect out of the `microphones` that still have it, and
/// its library out of Windows: for when VANTA goes and another account had
/// turned it on, whose record of what was there before is not at hand. What
/// lets Windows load such libraries stays: others may need it.
pub fn leftovers(sys: &dyn System, microphones: &[String]) -> Vec<Change> {
    let mut out = Vec::new();
    for guid in microphones {
        let list = machine(effects_key(guid), &format!("{EFFECTS},{}", ENDPOINT.list));
        let Ok(now) = sys.read(&list) else { continue };
        if !has_ours(&now) {
            continue;
        }
        let mut others = strings(&now);
        others.retain(|c| !c.eq_ignore_ascii_case(CLASS));
        // With no other effect there, the modes they are used in were
        // written with ours.
        let modes = machine(effects_key(guid), &format!("{MODES},7"));
        if others.is_empty()
            && matches!(sys.read(&modes), Ok(v) if v == multi(&[DEFAULT_MODE.to_owned()]))
        {
            out.push(Change {
                target: modes,
                value: Value::Missing,
            });
        }
        out.push(Change {
            target: list,
            value: if others.is_empty() {
                Value::Missing
            } else {
                multi(&others)
            },
        });
    }
    for mut change in library(Path::new("")) {
        let Target::Registry { key, .. } = &change.target else {
            continue;
        };
        if key != AUDIO && sys.read(&change.target).is_ok_and(|v| v != Value::Missing) {
            change.value = Value::Missing;
            out.push(change);
        }
    }
    out
}

/// Why a microphone's sound does not go through the effect, as the registry
/// has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// Its "Audio enhancements" were turned off.
    Off,
    /// The effect is not among those Windows uses for the microphone (a
    /// driver's update wrote them again).
    Effect,
    /// The library is not registered, or Windows may not load it.
    Library,
}

/// What of [`put`] is no longer there for the microphone `guid`.
pub fn missing(sys: &dyn System, guid: &str, dll: &Path) -> Result<Option<Missing>, String> {
    for change in library(dll) {
        if sys.read(&change.target)? != change.value {
            return Ok(Some(Missing::Library));
        }
    }
    let now = Now {
        sys,
        key: effects_key(guid),
    };
    if !has_ours(&now.read(EFFECTS, ENDPOINT.list)?)
        || now.read(EFFECTS, ENDPOINT.single)? != Value::Missing
    {
        return Ok(Some(Missing::Effect));
    }
    Ok(turned_off(sys, guid)?.then_some(Missing::Off))
}

/// Whether `target` is one of the places [`put`] writes, and `value` one it
/// may hold (the elevated task's question: `crate::elevated`). `beside` is
/// the folder of the program that asks.
pub fn may_hold(sys: &dyn System, target: &Target, value: &Value, beside: &Path) -> bool {
    let Target::Registry {
        hive: Hive::Machine,
        key,
        name,
    } = target
    else {
        return false;
    };
    let ours = library(&beside.join(LIBRARY));
    if let Some(c) = ours.iter().find(|c| c.target == *target) {
        return *value == Value::Missing
            || *value == c.value
            || (key == AUDIO && value.as_dword().is_some());
    }
    if microphone_of(target).is_none() {
        return false;
    }
    if name == OFF {
        return *value == Value::Missing || value.as_dword().is_some_and(|v| v <= 1);
    }
    let one_of = |set: &str, numbers: &[u32]| numbers.iter().any(|n| *name == format!("{set},{n}"));
    // A single one is only taken away, or comes back as it was.
    let single = one_of(EFFECTS, &[1, 2, ENDPOINT.single]);
    let kind_is_right = match value {
        Value::Missing => true,
        Value::Registry { kind, .. } => *kind == if single { Value::REG_SZ } else { REG_MULTI_SZ },
        _ => false,
    };
    let guids = strings(value);
    if !(kind_is_right && guids.iter().all(|g| is_microphone(g))) {
        return false;
    }
    if one_of(MODES, &[5, 7]) {
        return true;
    }
    // Only effects: never a class that is something else. One that is
    // nothing comes back with the list it was in.
    (single || one_of(EFFECTS, &[STREAM.list, ENDPOINT.list]))
        && guids
            .iter()
            .all(|c| c.eq_ignore_ascii_case(CLASS) || is_effect(sys, c) || is_nothing(sys, c))
}

/// The library's file, beside VANTA's program.
pub const LIBRARY: &str = "vanta_apo.dll";

/// Where Windows looks for the effects of the microphone `guid` itself, the
/// first before the second; with VANTA's, only the second is there.
pub fn looked_at(guid: &str) -> [Target; 2] {
    [ENDPOINT.single, ENDPOINT.list].map(|n| machine(effects_key(guid), &format!("{EFFECTS},{n}")))
}

/// Whether somebody else has written the effects of the microphone `guid`
/// since VANTA put its own there (a driver's update).
pub fn made_anew(sys: &dyn System, guid: &str) -> bool {
    looked_at(guid)
        .iter()
        .any(|t| matches!(sys.read(t), Ok(v) if v != Value::Missing && !has_ours(&v)))
}

/// The microphone whose effects `target` is of.
pub fn microphone_of(target: &Target) -> Option<&str> {
    let Target::Registry {
        hive: Hive::Machine,
        key,
        ..
    } = target
    else {
        return None;
    };
    key.strip_prefix(CAPTURE)
        .and_then(|k| k.strip_prefix('\\'))
        .and_then(|k| k.strip_suffix(r"\FxProperties"))
        .filter(|guid| is_microphone(guid))
}

/// Whether `target` is one of the microphone effect's places: Windows'
/// audio must start again to follow it.
pub fn is_place(target: &Target) -> bool {
    let Target::Registry {
        hive: Hive::Machine,
        key,
        name,
    } = target
    else {
        return false;
    };
    key.starts_with(CAPTURE) || key.contains(CLASS) || (key == AUDIO && name == UNSIGNED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::ledger::{Ledger, Memory};

    const MIC: &str = "{4ed8903d-2c88-4eac-93e4-39b0bfe7475c}";
    const VENDOR: &str = "{A07032BF-3499-4A07-BDFA-FE0523773D7F}";
    const OTHER: &str = "{637c490d-eee3-4c0a-973f-371958802da2}";

    /// Another account turned it on, and its ledger is not here: Windows'
    /// audio went on looking for a library that was gone.
    #[test]
    fn the_effect_goes_without_the_ledger_that_wrote_it() {
        let list = at(EFFECTS, ENDPOINT.list);
        let mut sys = with(&[(list.clone(), some(&[VENDOR]))]);
        let mut on = library(&dll());
        on.extend(put(&sys, MIC).unwrap());
        assert!(sys.write(&on).iter().all(Option::is_none));
        assert!(has_ours(&sys.read(&list).unwrap()));
        let microphones = [OTHER.to_owned(), MIC.to_owned()];
        let off = leftovers(&sys, &microphones);
        assert!(sys.write(&off).iter().all(Option::is_none));
        assert_eq!(sys.read(&list).unwrap(), some(&[VENDOR]));
        assert!(!is_effect(&sys, CLASS));
        // What others may need stays, and nothing is left to do.
        let unsigned = machine(AUDIO.to_owned(), UNSIGNED);
        assert_eq!(sys.read(&unsigned).unwrap(), Value::dword(1));
        assert_eq!(leftovers(&sys, &microphones), Vec::new());
        // A microphone without effects of its own holds nothing after.
        let mut sys = with(&[]);
        let on = put(&sys, MIC).unwrap();
        assert!(sys.write(&on).iter().all(Option::is_none));
        let off = leftovers(&sys, &microphones);
        assert!(sys.write(&off).iter().all(Option::is_none));
        for c in on {
            assert_eq!(sys.read(&c.target).unwrap(), Value::Missing);
        }
    }

    fn dll() -> std::path::PathBuf {
        std::path::PathBuf::from(r"C:\Program Files\VANTA\vanta_apo.dll")
    }

    fn at(set: &str, number: u32) -> Target {
        machine(effects_key(MIC), &format!("{set},{number}"))
    }

    /// A computer with these, and with the maker's effects.
    fn with(places: &[(Target, Value)]) -> Memory {
        let effects = [VENDOR, OTHER].map(|c| {
            let object = format!(r"SOFTWARE\Classes\AudioEngine\AudioProcessingObjects\{c}");
            (machine(object, "NumAPOInterfaces"), Value::dword(1))
        });
        Memory {
            state: places.iter().cloned().chain(effects).collect(),
            ..Memory::default()
        }
    }

    fn some(items: &[&str]) -> Value {
        multi(&items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    /// What the microphone's own key is asked to hold.
    fn asked(sys: &Memory) -> Vec<(Target, Value)> {
        let changes = put(sys, MIC).unwrap();
        changes.into_iter().map(|c| (c.target, c.value)).collect()
    }

    /// All that turning it on writes.
    fn everything(sys: &Memory, dll: &Path) -> Vec<Change> {
        let mut out = library(dll);
        out.extend(put(sys, MIC).unwrap());
        out
    }

    #[test]
    fn a_microphone_without_effects_gets_only_ours() {
        assert_eq!(
            asked(&Memory::default()),
            [
                (at(EFFECTS, 15), some(&[CLASS])),
                (at(MODES, 7), some(&[DEFAULT_MODE])),
            ]
        );
    }

    #[test]
    fn a_makers_effects_stay_and_come_first() {
        let sys = with(&[
            (at(EFFECTS, 13), some(&[OTHER])),
            (at(EFFECTS, 15), some(&[VENDOR])),
            (at(MODES, 7), some(&[DEFAULT_MODE, OTHER])),
        ]);
        assert_eq!(
            asked(&sys),
            [(at(EFFECTS, 15), some(&[CLASS, VENDOR]))],
            "nothing but the list, with theirs first"
        );
    }

    #[test]
    fn a_single_effect_goes_into_the_list() {
        // Windows would look at nothing else while it stayed.
        let sys = with(&[
            (at(EFFECTS, 7), Value::sz(VENDOR)),
            (at(EFFECTS, 15), some(&[OTHER])),
            (at(MODES, 7), some(&[DEFAULT_MODE])),
        ]);
        assert_eq!(
            asked(&sys),
            [
                (at(EFFECTS, 15), some(&[CLASS, VENDOR])),
                (at(EFFECTS, 7), Value::Missing),
            ]
        );
    }

    #[test]
    fn windows_7s_places_go_on_in_todays() {
        let sys = with(&[
            (at(EFFECTS, 1), Value::sz(OTHER)),
            (at(EFFECTS, 2), Value::sz(VENDOR)),
        ]);
        assert_eq!(
            asked(&sys),
            [
                (at(EFFECTS, 1), Value::Missing),
                (at(EFFECTS, 13), some(&[OTHER])),
                (at(MODES, 5), some(&[DEFAULT_MODE])),
                (at(EFFECTS, 2), Value::Missing),
                (at(EFFECTS, 15), some(&[CLASS, VENDOR])),
                (at(MODES, 7), some(&[DEFAULT_MODE])),
            ]
        );
        // With today's there, they stay as they are.
        let sys = with(&[
            (at(EFFECTS, 2), Value::sz(VENDOR)),
            (at(EFFECTS, 5), Value::sz(OTHER)),
        ]);
        assert!(asked(&sys).contains(&(at(EFFECTS, 15), some(&[CLASS]))));
    }

    #[test]
    fn a_class_of_zeroes_is_none() {
        for none in [NOTHING, ""] {
            let sys = with(&[
                (at(EFFECTS, 7), Value::sz(none)),
                (at(EFFECTS, 15), some(&[VENDOR])),
            ]);
            let asked = asked(&sys);
            assert!(asked.contains(&(at(EFFECTS, 15), some(&[CLASS, VENDOR]))));
            assert!(asked.contains(&(at(EFFECTS, 7), Value::Missing)));
        }
    }

    #[test]
    fn enhancements_turned_off_are_turned_on() {
        let off = machine(effects_key(MIC), OFF);
        let mut sys = with(&[(off.clone(), Value::dword(1))]);
        assert!(asked(&sys).contains(&(off.clone(), Value::dword(0))));
        // Left as the user has it where the effect works all the same.
        for (build, asks) in [("19045", true), ("26300", false)] {
            let build = Value::sz(build);
            sys.state.insert(machine(WINDOWS.to_owned(), BUILD), build);
            assert_eq!(asked(&sys).iter().any(|(t, _)| *t == off), asks);
            assert_eq!(turned_off(&sys, MIC).unwrap(), asks);
        }
    }

    /// The list a removed effect is still in: Windows uses none of it, so
    /// it does not stay beside ours, and comes back when ours goes.
    #[test]
    fn an_effect_that_is_gone_does_not_stay_in_the_way() {
        const GONE: &str = "{11111111-2222-3333-4444-555555555555}";
        let beside = Path::new(r"C:\Program Files\VANTA");
        let list = some(&[GONE, VENDOR]);
        let mut sys = with(&[(at(EFFECTS, 15), list.clone())]);
        let mut ledger = Ledger::in_memory();
        let changes = everything(&sys, &dll());
        ledger.apply(&mut sys, "microphone", changes).unwrap();
        assert_eq!(sys.get(&at(EFFECTS, 15)), some(&[CLASS, VENDOR]));
        assert!(may_hold(&sys, &at(EFFECTS, 15), &list, beside));
        ledger.undo(&mut sys, "microphone").unwrap();
        assert_eq!(sys.get(&at(EFFECTS, 15)), list);
    }

    #[test]
    fn put_twice_is_put_once() {
        let mut sys = with(&[(at(EFFECTS, 15), some(&[VENDOR]))]);
        let mut ledger = Ledger::in_memory();
        for _ in 0..2 {
            let changes = everything(&sys, &dll());
            ledger.apply(&mut sys, "microphone", changes).unwrap();
            assert_eq!(sys.get(&at(EFFECTS, 15)), some(&[CLASS, VENDOR]));
            assert_eq!(missing(&sys, MIC, &dll()).unwrap(), None);
        }
    }

    #[test]
    fn taken_away_the_registry_is_as_it_was() {
        let before = with(&[
            (at(EFFECTS, 13), some(&[OTHER])),
            (at(EFFECTS, 7), Value::sz(OTHER)),
            (at(EFFECTS, 15), some(&[VENDOR])),
            (machine(effects_key(MIC), OFF), Value::dword(1)),
            (machine(AUDIO.to_owned(), UNSIGNED), Value::dword(0)),
        ]);
        let mut sys = before.clone();
        let mut ledger = Ledger::in_memory();
        let changes = everything(&sys, &dll());
        ledger.apply(&mut sys, "microphone", changes).unwrap();
        ledger.undo(&mut sys, "microphone").unwrap();
        sys.state.retain(|_, v| *v != Value::Missing);
        assert_eq!(sys.state, before.state);
    }

    #[test]
    fn what_went_missing_is_named() {
        let mut sys = with(&[(at(EFFECTS, 15), some(&[VENDOR]))]);
        assert_eq!(missing(&sys, MIC, &dll()).unwrap(), Some(Missing::Library));
        for c in everything(&sys, &dll()) {
            sys.state.insert(c.target, c.value);
        }
        assert_eq!(missing(&sys, MIC, &dll()).unwrap(), None);
        sys.state
            .insert(machine(effects_key(MIC), OFF), Value::dword(1));
        assert_eq!(missing(&sys, MIC, &dll()).unwrap(), Some(Missing::Off));
        assert!(!made_anew(&sys, MIC));
        // Written there, a single one is all Windows looks at.
        sys.state.insert(at(EFFECTS, 7), Value::sz(VENDOR));
        assert_eq!(missing(&sys, MIC, &dll()).unwrap(), Some(Missing::Effect));
        assert!(made_anew(&sys, MIC));
        sys.state.remove(&at(EFFECTS, 7));
        sys.state.insert(at(EFFECTS, 15), some(&[VENDOR]));
        assert_eq!(missing(&sys, MIC, &dll()).unwrap(), Some(Missing::Effect));
    }

    #[test]
    fn the_elevated_task_takes_only_these_places_and_values() {
        let beside = Path::new(r"C:\Program Files\VANTA");
        const NO_EFFECT: &str = "{22222222-2222-3333-4444-555555555555}";
        let other = format!(r"SOFTWARE\Classes\CLSID\{NO_EFFECT}\InprocServer32");
        let sys = with(&[
            (at(EFFECTS, 15), some(&[VENDOR])),
            (machine(other, ""), Value::sz(r"C:\Windows\other.dll")),
        ]);
        // Every place it takes something from gets it back.
        for (number, value) in [
            (1, Value::sz(OTHER)),
            (2, Value::sz(NOTHING)),
            (7, Value::sz(VENDOR)),
            (7, Value::sz("")),
        ] {
            assert!(may_hold(&sys, &at(EFFECTS, number), &value, beside));
        }
        for c in everything(&sys, &beside.join(LIBRARY)) {
            assert!(is_place(&c.target), "{}", c.target);
            assert!(may_hold(&sys, &c.target, &c.value, beside), "{}", c.target);
            assert!(may_hold(&sys, &c.target, &Value::Missing, beside));
        }
        // Another file as the library, a class that is no effect, a setting
        // that is not ours, another key.
        let server = format!(r"SOFTWARE\Classes\CLSID\{CLASS}\InprocServer32");
        for (target, value) in [
            (machine(server, ""), Value::sz(r"C:\Users\x\evil.dll")),
            (at(EFFECTS, 15), some(&[NO_EFFECT, CLASS])),
            (at(EFFECTS, 15), Value::sz(CLASS)),
            (at(EFFECTS, 6), some(&[CLASS])),
            (at(EFFECTS, 7), Value::sz(NO_EFFECT)),
            (at(EFFECTS, 7), some(&[VENDOR])),
            (machine(effects_key(MIC), OFF), Value::dword(7)),
            (machine(effects_key("..\\x"), OFF), Value::dword(0)),
            (machine(AUDIO.to_owned(), "Other"), Value::dword(1)),
        ] {
            assert!(!may_hold(&sys, &target, &value, beside), "{target}");
        }
    }
}
