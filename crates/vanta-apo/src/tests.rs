//! The library as Windows' audio engine uses it, from its entry point on:
//! made by COM's maker, given a format, locked, and fed blocks of sound.

use std::mem::ManuallyDrop;
use std::time::{Duration, Instant};

use vanta_audio::link::{State, SHAPE};
use vanta_audio::settings::{Engine, Settings};
use windows::core::{implement, w, IUnknown, Interface, Ref, Result, BOOL, GUID, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, ERROR_SUCCESS, E_NOTIMPL, S_OK};
use windows::Win32::Media::Audio::Apo::*;
use windows::Win32::Media::Audio::{PKEY_AudioEndpoint_GUID, WAVEFORMATEX};
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Registry::{RegDeleteTreeW, RegSetKeyValueW, REG_DWORD};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, IPropertyStore_Impl};

use super::*;
use crate::effect::FLAGS;
use crate::section::Section;

const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const WHOLE: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

/// A format as the engine tells it.
#[implement(IAudioMediaType)]
struct Kind(UNCOMPRESSEDAUDIOFORMAT);

impl IAudioMediaType_Impl for Kind_Impl {
    fn IsCompressedFormat(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsEqual(&self, _: Ref<IAudioMediaType>) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }

    fn GetAudioFormat(&self) -> *mut WAVEFORMATEX {
        std::ptr::null_mut()
    }

    fn GetUncompressedAudioFormat(&self, out: *mut UNCOMPRESSEDAUDIOFORMAT) -> Result<()> {
        // SAFETY: the caller's place for it.
        unsafe { out.write(self.0) };
        Ok(())
    }
}

fn kind(of: GUID, channels: u32, bytes: u32, rate: f32) -> IAudioMediaType {
    Kind(UNCOMPRESSEDAUDIOFORMAT {
        guidFormatType: of,
        dwSamplesPerFrame: channels,
        dwBytesPerSampleContainer: bytes,
        dwValidBitsPerSample: bytes * 8,
        fFramesPerSecond: rate,
        dwChannelMask: 0,
    })
    .into()
}

fn maker() -> IClassFactory {
    let mut out = std::ptr::null_mut();
    // SAFETY: valid pointers; the object is taken over once.
    unsafe {
        let r = DllGetClassObject(&EFFECT, &IClassFactory::IID, &mut out);
        assert_eq!(r, S_OK);
        IClassFactory::from_raw(out)
    }
}

fn effect() -> IAudioProcessingObject {
    // SAFETY: a plain COM call.
    unsafe { maker().CreateInstance(None::<&IUnknown>) }.unwrap()
}

fn lock(
    effect: &IAudioProcessingObject,
    from: &IAudioMediaType,
    to: &IAudioMediaType,
) -> Result<()> {
    let side = |k: &IAudioMediaType| APO_CONNECTION_DESCRIPTOR {
        Type: APO_CONNECTION_BUFFER_TYPE_EXTERNAL,
        pBuffer: 0,
        u32MaxFrameCount: 480,
        pFormat: ManuallyDrop::new(Some(k.clone())),
        u32Signature: 0,
    };
    let (mut input, mut output) = (side(from), side(to));
    let configured: IAudioProcessingObjectConfiguration = effect.cast()?;
    // SAFETY: one descriptor each, alive for the call; the formats in them
    // are given back once after it.
    unsafe {
        let r = configured.LockForProcess(&[&raw const input], &[&raw const output]);
        ManuallyDrop::drop(&mut input.pFormat);
        ManuallyDrop::drop(&mut output.pFormat);
        r
    }
}

fn process<T: Copy>(
    effect: &IAudioProcessingObject,
    from: &[T],
    to: &mut [T],
    frames: u32,
    flags: APO_BUFFER_FLAGS,
) -> (u32, APO_BUFFER_FLAGS) {
    let rt: IAudioProcessingObjectRT = effect.cast().unwrap();
    let input = APO_CONNECTION_PROPERTY {
        pBuffer: from.as_ptr() as usize,
        u32ValidFrameCount: frames,
        u32BufferFlags: flags,
        u32Signature: 0,
    };
    let mut output = APO_CONNECTION_PROPERTY {
        pBuffer: to.as_mut_ptr() as usize,
        ..Default::default()
    };
    // SAFETY: both buffers hold the frames said.
    unsafe { rt.APOProcess(1, &(&raw const input), 1, &mut (&raw mut output)) };
    (output.u32ValidFrameCount, output.u32BufferFlags)
}

fn unlock(effect: &IAudioProcessingObject) -> Result<()> {
    let configured: IAudioProcessingObjectConfiguration = effect.cast()?;
    // SAFETY: a plain COM call.
    unsafe { configured.UnlockForProcess() }
}

#[test]
fn the_sound_goes_on_whole_in_every_format() {
    for (channels, rate) in [(1, 44_100.0), (2, 48_000.0), (2, 96_000.0), (4, 48_000.0)] {
        let effect = effect();
        let format = kind(FLOAT, channels, 4, rate);
        lock(&effect, &format, &format).unwrap();
        let from: Vec<f32> = (0..480 * channels)
            .map(|n| (n as f32 * 0.01).sin())
            .collect();
        let mut to = vec![0.0; from.len()];
        let made = process(&effect, &from, &mut to, 480, BUFFER_VALID);
        assert_eq!(made, (480, BUFFER_VALID));
        assert_eq!(to, from, "{channels} channels at {rate}");
        // Silence is said to be silence.
        assert_eq!(
            process(&effect, &from, &mut to, 0, BUFFER_SILENT),
            (0, BUFFER_SILENT)
        );
        unlock(&effect).unwrap();
        // SAFETY: a plain COM call.
        assert_eq!(unsafe { effect.GetInputChannelCount() }.unwrap(), 0);
    }
    // Whole numbers of 16 bits: not processed, and not broken.
    let effect = effect();
    let format = kind(WHOLE, 2, 2, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    let from: Vec<i16> = (0..960).collect();
    let mut to = vec![0i16; 960];
    process(&effect, &from, &mut to, 480, BUFFER_VALID);
    assert_eq!(to, from);
}

/// What Windows says of the microphone: its name, and nothing else.
#[implement(IPropertyStore)]
struct Store(&'static str);

impl IPropertyStore_Impl for Store_Impl {
    fn GetCount(&self) -> Result<u32> {
        Ok(1)
    }

    fn GetAt(&self, _: u32, _: *mut PROPERTYKEY) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn GetValue(&self, key: *const PROPERTYKEY) -> Result<PROPVARIANT> {
        // SAFETY: the caller's key.
        assert_eq!(unsafe { *key }, PKEY_AudioEndpoint_GUID);
        Ok(PROPVARIANT::from(self.0))
    }

    fn SetValue(&self, _: *const PROPERTYKEY, _: *const PROPVARIANT) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self) -> Result<()> {
        Ok(())
    }
}

/// An effect Windows told which microphone it is for.
fn begun(guid: &'static str) -> IAudioProcessingObject {
    let effect = effect();
    let mut data = APOInitSystemEffects {
        APOInit: APOInitBaseStruct {
            cbSize: size_of::<APOInitSystemEffects>() as u32,
            clsid: EFFECT,
        },
        pAPOEndpointProperties: ManuallyDrop::new(Some(Store(guid).into())),
        ..Default::default()
    };
    // SAFETY: the structure and its length; the store is given back once.
    unsafe {
        let bytes = std::slice::from_raw_parts(
            (&raw const data).cast::<u8>(),
            size_of::<APOInitSystemEffects>(),
        );
        effect.Initialize(bytes).unwrap();
        ManuallyDrop::drop(&mut data.pAPOEndpointProperties);
    }
    effect
}

#[test]
fn a_panic_ends_here_and_the_sound_goes_on_as_it_came() {
    const GUID: &str = "{5d1c7f0e-91b3-4f6e-8a5a-3b7c2e90d4aa}";
    let section = Section::open(GUID).unwrap();
    let louder = Settings {
        on: true,
        trim: 6.0,
        ..Settings::RAW
    };
    section.page().send(&louder.words());
    let effect = begun(GUID);
    let format = kind(FLOAT, 1, 4, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    let from: Vec<f32> = (0..480).map(|n| 0.1 * (n as f32 * 0.1309).sin()).collect();
    let mut to = vec![0.0; from.len()];
    let state = || section.page().beats()[0].map(|b| b.state);
    process(&effect, &from, &mut to, 480, BUFFER_VALID);
    assert_eq!(state(), Some(State::Processed));
    crate::effect::fails::NEXT.set(true);
    for _ in 0..3 {
        process(&effect, &from, &mut to, 480, BUFFER_VALID);
        assert_eq!(to, from);
        assert_eq!(state(), Some(State::Raw));
    }
    // The next time a program listens it is tried again.
    unlock(&effect).unwrap();
    lock(&effect, &format, &format).unwrap();
    process(&effect, &from, &mut to, 480, BUFFER_VALID);
    assert_eq!(state(), Some(State::Processed));
    unlock(&effect).unwrap();
}

#[test]
fn what_the_app_sends_is_done_to_the_sound() {
    const GUID: &str = "{0e5b9a2c-6a53-4b1b-8a51-2f6a5fb0c7d1}";
    // As the app holds the page while VANTA runs.
    let section = Section::open(GUID).unwrap();
    let louder = Settings {
        on: true,
        trim: 6.0,
        ..Settings::RAW
    };
    section.page().send(&louder.words());
    let effect = begun(GUID);
    let format = kind(FLOAT, 1, 4, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    // SAFETY: a plain COM call.
    let late = unsafe { effect.GetLatency() }.unwrap();
    assert!((70_000..79_000).contains(&late), "{late}");
    let from: Vec<f32> = (0..480).map(|n| 0.1 * (n as f32 * 0.1309).sin()).collect();
    let mut to = vec![0.0; 480];
    for _ in 0..30 {
        assert_eq!(process(&effect, &from, &mut to, 480, BUFFER_VALID).0, 480);
    }
    let most = to.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((most - 0.1995).abs() < 0.002, "{most}");
    let beat = section.page().beats().into_iter().flatten().next().unwrap();
    assert_eq!((beat.state, beat.beats), (State::Processed, 30));
    assert_eq!((beat.rate, beat.channels), (48_000, 1));

    // Silence comes with whatever was in the block: what is still in the
    // chain comes out, then nothing.
    let garbage = vec![9.0; 480];
    let made = process(&effect, &garbage, &mut to, 480, BUFFER_SILENT);
    assert_eq!(made, (480, BUFFER_VALID));
    assert!(to[..300].iter().any(|s| s.abs() > 0.05));
    for _ in 0..30 {
        process(&effect, &garbage, &mut to, 480, BUFFER_SILENT);
    }
    assert!(to.iter().all(|s| s.abs() < 1e-4));

    // Told to stop, it hands on what comes (later by as much).
    section.page().stop(true);
    for _ in 0..30 {
        process(&effect, &from, &mut to, 480, BUFFER_VALID);
    }
    let most = to.iter().fold(0f32, |m, s| m.max(s.abs()));
    assert!((most - 0.1).abs() < 0.001, "{most}");
    let beat = section.page().beats().into_iter().flatten().next().unwrap();
    assert_eq!(beat.state, State::Raw);
    unlock(&effect).unwrap();
    assert_eq!(section.page().beats(), [None; 4], "the seat is free");
}

/// Some seconds of a noise, the same each time.
fn hiss(samples: usize) -> Vec<f32> {
    let mut seed = 7u32;
    let next = |_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        0.02 * (seed as f32 / u32::MAX as f32 - 0.5)
    };
    (0..samples).map(next).collect()
}

fn loud(sound: &[f32]) -> f32 {
    10.0 * (sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).log10()
}

/// The engine the app asks for comes to work within some seconds, on its
/// own thread, and is as late as `06` M4 has written down.
#[test]
fn the_models_come_to_work() {
    const GUID: &str = "{3a1f0d52-7be4-4f55-9d0c-51a9e2c87b10}";
    let section = Section::open(GUID).unwrap();
    let effect = begun(GUID);
    let format = kind(FLOAT, 1, 4, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    let from = hiss(480);
    let mut to = vec![0.0; 480];
    let delay = || section.page().beats().into_iter().flatten().next();
    let delay = || delay().unwrap().delay;
    // The model's own delay, and a block for the thread the neural one works
    // on; without what is held back for the gate and the clicks.
    for (engine, late) in [(Engine::Neural, 1440 + 480), (Engine::Light, 480)] {
        let mut set = Settings {
            on: true,
            strength: 1.0,
            ..Settings::RAW
        };
        set.gate.smart = true;
        let set = |engine| Settings { engine, ..set };
        let mut play = |until: u32| {
            let begun = Instant::now();
            loop {
                process(&effect, &from, &mut to, 480, BUFFER_VALID);
                if delay() == until {
                    break;
                }
                assert!(begun.elapsed() < Duration::from_secs(60), "{engine:?}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        section.page().send(&set(Engine::Classic).words());
        let least = {
            // SAFETY: a plain COM call.
            let hundred_ns = unsafe { effect.GetLatency() }.unwrap();
            (hundred_ns * 48 / 10_000) as u32
        };
        play(least);
        section.page().send(&set(engine).words());
        play(least + late - 240 - 24);
    }
    unlock(&effect).unwrap();
}

/// "Record and compare": the app hands a take over and gets it back as the
/// effect makes it, with the model chosen.
#[test]
fn a_take_is_made_as_the_effect_makes_it() {
    let take = |set: Settings, shape: u32, channels: u32, sound: &mut [f32]| {
        let words = set.words();
        let (samples, count) = (sound.as_mut_ptr(), sound.len());
        // SAFETY: the words and the samples are these.
        unsafe {
            crate::models::VantaMicrophoneTake(
                shape,
                words.as_ptr(),
                48_000,
                channels,
                samples,
                count,
            )
        }
    };
    let set = |engine| Settings {
        on: true,
        engine,
        strength: 1.0,
        ..Settings::RAW
    };
    let raw = hiss(48_000 * 3);
    let [classic, neural, light] = [Engine::Classic, Engine::Neural, Engine::Light].map(|e| {
        let mut sound = raw.clone();
        assert_eq!(take(set(e), SHAPE, 1, &mut sound), 1, "{e:?}");
        let less = loud(&raw) - loud(&sound[96_000..]);
        assert!(less > 10.0, "{e:?}: {less}");
        sound
    });
    assert!(neural != classic && light != classic && neural != light);
    // What it does not know stays as it was.
    for (shape, channels, samples) in [(SHAPE + 1, 1, 480), (SHAPE, 3, 480), (SHAPE, 2, 481)] {
        let mut sound = hiss(samples);
        assert_eq!(take(set(Engine::Off), shape, channels, &mut sound), 0);
        assert_eq!(sound, hiss(samples));
    }
    assert_eq!(take(set(Engine::Neural), SHAPE, 1, &mut []), 1, "nothing");
}

/// The switch in the registry (`06` M7): the sound goes on as it came
/// within a second or two, though VANTA still sends its settings; the same
/// from the first block on when it was on before.
#[test]
fn the_switch_in_the_registry_takes_vanta_out_of_the_way() {
    const GUID: &str = "{0c0ffee0-0000-4000-8000-00000000f0ff}";
    const MINE: PCWSTR = w!(r"SOFTWARE\VANTA-test-microphone-switch");
    let set = |on: u32| {
        // SAFETY: a key of the test's own; one number.
        let r = unsafe {
            RegSetKeyValueW(
                off::ROOT,
                MINE,
                off::VALUE,
                REG_DWORD.0,
                Some((&raw const on).cast()),
                4,
            )
        };
        assert_eq!(r, ERROR_SUCCESS);
    };
    struct Gone;
    impl Drop for Gone {
        fn drop(&mut self) {
            // SAFETY: the test's own key.
            let _ = unsafe { RegDeleteTreeW(off::ROOT, MINE) };
        }
    }
    let _gone = Gone;
    off::MINE.set(Some(MINE));
    set(0);
    let section = Section::open(GUID).unwrap();
    let louder = Settings {
        on: true,
        trim: 6.0,
        ..Settings::RAW
    };
    section.page().send(&louder.words());
    let format = kind(FLOAT, 1, 4, 48_000.0);
    let input: Vec<f32> = (0..480).map(|n| 0.1 * (n as f32 * 0.1309).sin()).collect();
    let effect = begun(GUID);
    lock(&effect, &format, &format).unwrap();
    let block = || {
        let mut out = vec![0.0; 480];
        process(&effect, &input, &mut out, 480, BUFFER_VALID);
        out
    };
    for _ in 0..100 {
        block();
    }
    assert_ne!(block(), input, "VANTA is in the way");
    set(1);
    let since = Instant::now();
    while block() != input {
        assert!(since.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
    let seat = section.page().beats().into_iter().flatten().next().unwrap();
    assert_eq!(seat.state, State::Raw);
    unlock(&effect).unwrap();
    lock(&effect, &format, &format).unwrap();
    assert_eq!(block(), input, "from the first block on");
    unlock(&effect).unwrap();
}

/// Windows' audio engine makes it a part of an object of its own: every
/// interface then leads back to the whole, and the part goes with it.
#[test]
fn it_can_be_a_part_of_another_object() {
    let whole: IUnknown = Kind(UNCOMPRESSEDAUDIOFORMAT::default()).into();
    // SAFETY: valid pointers; what is handed out is taken over once.
    unsafe {
        let make = |interface: &GUID| {
            let mut out = std::ptr::null_mut();
            let maker = maker();
            let r = (Interface::vtable(&maker).CreateInstance)(
                maker.as_raw(),
                whole.as_raw(),
                interface,
                &mut out,
            );
            (r, out)
        };
        // A whole must take the part's own.
        assert!(make(&IAudioProcessingObject::IID).0.is_err());
        let (r, part) = make(&IUnknown::IID);
        assert_eq!(r, S_OK);
        let part = IUnknown::from_raw(part);
        let effect: IAudioProcessingObject = part.cast().unwrap();
        let running: IAudioProcessingObjectRT = part.cast().unwrap();
        assert_eq!(running.CalcInputFrames(480), 480);
        // They are of the whole now: it answers what they are asked.
        assert_eq!(effect.cast::<IUnknown>().unwrap(), whole);
        assert!(effect.cast::<IAudioMediaType>().is_ok());
        // The other tests' come and go meanwhile.
        assert!(OBJECTS.load(Ordering::Relaxed) > 0);
        drop((effect, running));
        drop(part);
    }
    drop(whole);
}

/// Never more than was agreed on, whatever the block says: the buffers are
/// no longer than that.
#[test]
fn a_block_longer_than_agreed_is_cut() {
    let effect = effect();
    let format = kind(FLOAT, 1, 4, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    let from = vec![0.5f32; 480];
    let mut to = vec![0f32; 480];
    assert_eq!(process(&effect, &from, &mut to, 5000, BUFFER_VALID).0, 480);
    assert_eq!(to, from);
}

#[test]
fn it_refuses_what_it_should() {
    let effect = effect();
    let (one, two) = (kind(FLOAT, 1, 4, 48_000.0), kind(FLOAT, 2, 4, 48_000.0));
    assert!(lock(&effect, &one, &two).is_err(), "it changes no format");
    lock(&effect, &one, &one).unwrap();
    assert_eq!(
        lock(&effect, &one, &one).unwrap_err().code(),
        APOERR_APO_LOCKED
    );
    unlock(&effect).unwrap();
    assert_eq!(unlock(&effect).unwrap_err().code(), APOERR_ALREADY_UNLOCKED);
    // Not locked: nothing is touched.
    let mut to = vec![0.25f32; 4];
    process(&effect, &[1.0f32; 4], &mut to, 4, BUFFER_VALID);
    assert_eq!(to, [0.25; 4]);

    let mut out = std::ptr::null_mut();
    // SAFETY: valid pointers.
    let r = unsafe { DllGetClassObject(&GUID::zeroed(), &IClassFactory::IID, &mut out) };
    assert_eq!(r, CLASS_E_CLASSNOTAVAILABLE);
    assert!(out.is_null());
}

/// The app writes the class and the flags into the registry
/// (`apps/vanta/src/microphone/places.rs`): the same ones.
#[test]
fn the_app_registers_this_effect() {
    let app = include_str!("../../../apps/vanta/src/microphone/places.rs");
    let class = format!("pub const CLASS: &str = \"{{{EFFECT:?}}}\";");
    assert!(app.contains(&class), "{class}");
    assert!(app.contains(&format!("const FLAGS: u32 = {};", FLAGS.0)));
}

/// How much of a core a sound takes (`06` M4 has the budgets).
/// Ignored: a number for a computer that does nothing else, and for a
/// release build.
#[test]
#[ignore = "a measurement"]
fn native_what_a_second_of_sound_costs() {
    use vanta_audio::keeper::{at_once, Kind};
    use vanta_audio::settings::Profile;
    const SECONDS: usize = 20;
    let _small = crate::small::Small::flushed();
    let engines = [Engine::Off, Engine::Classic, Engine::Light, Engine::Neural];
    for engine in engines {
        for (rate, channels) in [(48_000, 1), (48_000, 2), (96_000, 2)] {
            let set = Settings {
                engine,
                hum: true,
                clicks: 0.5,
                ..Profile::Streaming.settings()
            };
            let kind = Kind {
                rate,
                channels,
                block: rate / 100,
            };
            let mut seed = 1u32;
            let mut sound: Vec<f32> = (0..SECONDS * rate * channels)
                .map(|n| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let noise = seed as f32 / u32::MAX as f32 - 0.5;
                    0.2 * (n as f32 * 0.02).sin() + 0.01 * noise
                })
                .collect();
            let begun = std::time::Instant::now();
            at_once(kind, set, crate::models::make, &mut sound);
            let part = begun.elapsed().as_secs_f32() / SECONDS as f32 * 100.0;
            println!("{engine:?}, {rate} Hz, {channels} channel(s): {part:.2} % of a core");
        }
    }
}

/// As Windows' audio engine goes on for hours: a block every hundredth of a
/// second on a thread for sound, a voice over and over, the neural engine at
/// work. No block and no answer of the model may miss its time (`06` M4).
/// `VANTA_MINUTES`: how long, one if not said.
/// Ignored: for a computer that does nothing else, and a release build.
#[test]
#[ignore = "takes minutes"]
fn native_no_block_misses_its_time() {
    use windows::Win32::System::Threading::AvSetMmThreadCharacteristicsW;
    const GUID: &str = "{7c2b8a90-1d5e-4b0c-9f77-6a1c0de5b3f2}";
    const BLOCK: usize = 480;
    let minutes = std::env::var("VANTA_MINUTES").ok();
    let minutes = minutes.and_then(|m| m.parse().ok()).unwrap_or(1u64);
    let voice = include_bytes!("../../vanta-denoise/tests/sounds/voice.wav");
    let voice = vanta_audio::wav::Wav::read(voice).unwrap();
    assert_eq!((voice.rate, voice.channels), (48_000, 1));
    let section = Section::open(GUID).unwrap();
    let set = Settings {
        engine: Engine::Neural,
        ..vanta_audio::settings::Profile::Streaming.settings()
    };
    section.page().send(&set.words());
    let effect = begun(GUID);
    let format = kind(FLOAT, 1, 4, 48_000.0);
    lock(&effect, &format, &format).unwrap();
    let mut task = 0;
    // SAFETY: this thread, until the test ends with it.
    unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) }.unwrap();
    let mut out = vec![0.0; BLOCK];
    let mut blocks = voice.samples.as_chunks::<BLOCK>().0.iter().cycle();
    let missed = || {
        section
            .page()
            .beats()
            .into_iter()
            .flatten()
            .next()
            .unwrap()
            .missed
    };
    let begun = Instant::now();
    let mut due = begun;
    // The model is loaded meanwhile; from then on it counts.
    let mut before = 0;
    let mut minute = 0;
    while minute < minutes {
        for n in 0..6000 {
            due += Duration::from_millis(10);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            let block = blocks.next().unwrap();
            process(&effect, block, &mut out, BLOCK as u32, BUFFER_VALID);
            if minute == 0 && n == 1000 {
                before = missed();
            }
        }
        minute += 1;
        let cost = section.page().seats[0].cost() * 100.0;
        println!(
            "{minute} min: {} missed, {cost:.1} % of a core",
            missed() - before
        );
    }
    let missed = missed() - before;
    unlock(&effect).unwrap();
    assert_eq!(missed, 0);
}
