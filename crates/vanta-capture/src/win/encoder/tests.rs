//! The encoders, tried on pictures the tests draw themselves and read back
//! by Windows' own decoders. Nothing of the screen is in them.

use super::super::{on_the_processor, screens, texture};
use super::*;
use crate::light::{luma_chroma, Light};
use crate::mp4::{self, Mp4Writer, VideoParams};
use crate::source::Area;
use crate::win::convert::Converter;
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[test]
fn a_better_quality_is_more_of_a_hundred() {
    assert_eq!(percent(51), 1);
    assert_eq!(percent(24), 52);
    assert_eq!(percent(0), 100);
    assert!((1..51).all(|q| percent(q) >= percent(q + 1)));
}

pub(in crate::win) fn start() {
    // SAFETY: this thread's own, and Media Foundation's start, which may be
    // asked for more than once.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
    }
}

fn card() -> (ID3D11Device, ID3D11DeviceContext) {
    screens::named("").unwrap().device().unwrap()
}

/// A picture full of small things that move, like a game's: patches of
/// every colour, over a slope of light.
fn scene(n: u32, (w, h): (u32, u32)) -> Vec<[u8; 4]> {
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let (cx, cy) = ((x + n * 6) / 12, (y + n * 2) / 12);
            let noise = (cx.wrapping_mul(73_856_093) ^ cy.wrapping_mul(19_349_663))
                .wrapping_mul(2_654_435_761)
                >> 8;
            let slope = (x * 90 / w + y * 60 / h) as u8;
            let part = |shift: u32| ((noise >> shift) & 0x3F) as u8 + slope;
            px.push([part(0), part(6), part(12), 255]);
        }
    }
    px
}

struct Made {
    packets: Vec<Packet>,
    took: Duration,
    encoder: Encoder,
}

/// Encodes `count` pictures as fast as the encoder takes them.
fn encode(
    device: &ID3D11Device,
    ctx: &ID3D11DeviceContext,
    plan: &Plan,
    software: bool,
    count: u32,
) -> Made {
    let bell = Arc::new(Bell::new().unwrap());
    let mut encoder = if software {
        Encoder::software(device, ctx, plan, &bell)
    } else {
        Encoder::on_the_card(device, ctx, plan, &bell)
    }
    .unwrap();
    let (w, h) = plan.size;
    let mut conv = Converter::new(device, ctx, plan.size, plan.fps, encoder.deep).unwrap();
    let bind = D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0;
    // Drawn before the clock starts.
    let pictures: Vec<_> = (0..10)
        .map(|n| {
            let t = texture(device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind as u32).unwrap();
            // SAFETY: the pixels are exactly the texture's.
            unsafe {
                let px = scene(n, plan.size);
                ctx.UpdateSubresource(&t, 0, None, px.as_ptr().cast(), w * 4, 0);
            }
            t
        })
        .collect();
    let mut packets = Vec::new();
    let start = Instant::now();
    let long = 10_000_000 / i64::from(plan.fps);
    for n in 0..count {
        let end = Instant::now() + Duration::from_secs(5);
        while !encoder.wants().unwrap() {
            encoder.hand(&mut |p| packets.push(p)).unwrap();
            assert!(Instant::now() < end, "the encoder wants nothing");
            bell.wait(Duration::from_millis(100));
        }
        let key = n % (plan.fps * plan.video.key_secs) == 0;
        // Back and forth, so that it always moves.
        let i = n % 18;
        let picture = &pictures[if i < 10 { i } else { 18 - i } as usize];
        let all = Area::whole(w, h);
        let t = conv.convert(picture, all, all, &Light::PLAIN).unwrap();
        let when = (i64::from(n) * long, long);
        encoder.input(&t, when, key).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(5);
    while packets.len() < count as usize - 2 && Instant::now() < end {
        encoder.hand(&mut |p| packets.push(p)).unwrap();
        bell.wait(Duration::from_millis(20));
    }
    Made {
        packets,
        took: start.elapsed(),
        encoder,
    }
}

const HDR_LIGHT: mp4::Light = mp4::Light {
    primaries: [(0.68, 0.32), (0.265, 0.69), (0.15, 0.06), (0.3127, 0.329)],
    least: 0.01,
    most: 1000.0,
    whole: 600.0,
};

/// The first picture as Windows' own player gets it, in `format`, and what
/// it is told of the video.
fn played(made: &Made, format: &GUID) -> (Vec<u8>, IMFMediaType) {
    let name = format!(
        "vanta-test-{}-{}-{}.mp4",
        std::process::id(),
        made.encoder.codec.word(),
        made.encoder.deep
    );
    let path = std::env::temp_dir().join(name);
    let video = VideoParams {
        width: made.encoder.size.0,
        height: made.encoder.size.1,
        codec: made.encoder.codec,
        colour: made.encoder.colour(HDR_LIGHT),
    };
    let file = std::fs::File::create(&path).unwrap();
    let mut out = Mp4Writer::new(file, video, &[]).unwrap();
    for p in &made.packets {
        out.write_video(p.time, p.key, &p.data).unwrap();
    }
    drop(out.finish().unwrap());
    // What is asked of every file the app saves (`win::prove`).
    let proof = crate::win::prove(&path, None);
    assert_eq!(proof.faults(), [], "{:?}", proof.lines());
    // SAFETY: Media Foundation objects made and used here; the buffer is
    // read while it is locked.
    let answer = unsafe {
        let url = windows::core::HSTRING::from(path.as_os_str());
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1).unwrap();
        let attributes = attributes.unwrap();
        attributes
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .unwrap();
        let reader = MFCreateSourceReaderFromURL(&url, &attributes).unwrap();
        let first = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let native = reader.GetNativeMediaType(first, 0).unwrap();
        let kind = MFCreateMediaType().unwrap();
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
        kind.SetGUID(&MF_MT_SUBTYPE, format).unwrap();
        reader.SetCurrentMediaType(first, None, &kind).unwrap();
        let sample = loop {
            let (mut flags, mut sample) = (0, None);
            reader
                .ReadSample(first, 0, None, Some(&mut flags), None, Some(&mut sample))
                .unwrap();
            if let Some(s) = sample {
                break s;
            }
            assert_eq!(flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32, 0);
        };
        let buffer = sample.ConvertToContiguousBuffer().unwrap();
        let (mut at, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut at, None, Some(&mut len)).unwrap();
        let rows = std::slice::from_raw_parts(at, len as usize).to_vec();
        buffer.Unlock().unwrap();
        (rows, native)
    };
    let _ = std::fs::remove_file(&path);
    answer
}

/// How far a video's first picture is from the one drawn, on the average.
fn off(made: &Made) -> f64 {
    let (px, _) = played(made, &MFVideoFormat_RGB32);
    let right = scene(0, made.encoder.size);
    let sum: u64 = right
        .iter()
        .zip(px.chunks(4))
        .map(|(a, b)| (0..3).map(|i| u64::from(a[i].abs_diff(b[i]))).sum::<u64>())
        .sum();
    sum as f64 / (right.len() * 3) as f64
}

fn megabits(made: &Made, fps: u32) -> f64 {
    let bytes: usize = made.packets.iter().map(|p| p.data.len()).sum();
    bytes as f64 * 8.0 * f64::from(fps) / made.packets.len() as f64 / 1e6
}

fn plan(video: Video, size: (u32, u32), fps: u32) -> Plan {
    Plan {
        video,
        size,
        fps,
        after: None,
    }
}

thread_local! {
    /// What this thread's encoders do that they must not, as some cards' do.
    static DOES: Cell<Option<Unruly>> = const { Cell::new(None) };
}

/// Has the encoders this thread makes from now on do this.
pub(in crate::win) fn misbehave(what: Option<Unruly>) {
    DOES.set(what);
}

/// It hears nothing of key frames.
pub(super) fn is_deaf() -> bool {
    DOES.get() == Some(Unruly::Deaf)
}

/// Tells it the contrary of what it was told.
pub(super) fn mislead(plan: &Plan, say: &dyn Fn(&GUID, VARIANT) -> bool) {
    match DOES.get() {
        // Once: the next one is told what is right, and has no other order.
        Some(Unruly::Order) if plan.after.is_none() => {
            say(&CODECAPI_AVLowLatencyMode, VARIANT::from(false));
            say(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(2u32));
        }
        // By the count of the quickest screens there are.
        Some(Unruly::Deaf) => {
            say(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(480u32));
        }
        _ => {}
    }
}

/// 40 pictures of 640 x 360, 30 a second, drawn and encoded by the
/// processor: no graphics card is needed.
fn in_software() -> Made {
    let (d, c) = on_the_processor();
    let video = Video::default().in_software();
    encode(&d, &c, &plan(video, (640, 360), 30), true, 40)
}

/// The same, for a test of what goes with it.
pub(in crate::win) fn a_short_video() -> Vec<Packet> {
    in_software().packets
}

/// The software encoder needs no graphics card, so this one runs anywhere
/// Windows has its media parts.
#[test]
fn the_processors_encoder_makes_a_video_that_plays() {
    start();
    let made = in_software();
    assert!(made.encoder.is_software());
    assert!(made.packets.len() >= 38, "{}", made.packets.len());
    assert!(made.packets[0].key);
    assert!(off(&made) < 6.0, "{}", off(&made));
}

/// By hand: what this machine's encoders make of the same pictures.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_every_encoder_makes_a_video_that_plays() {
    start();
    let (d, c) = card();
    let has = on(&d, &c);
    eprintln!("this card has {has:?}");
    assert!(!has.is_empty());
    for able in has {
        let mut last = (f64::MAX, 0.0);
        for q in [12, 18, 24, 30, 36] {
            let video = Video {
                codec: able.codec,
                rate: Rate::Quality(q),
                ..Video::default()
            };
            let made = encode(&d, &c, &plan(video, (1920, 1080), 60), false, 120);
            assert_eq!(made.encoder.codec, able.codec);
            assert!(!made.encoder.is_software() && !made.encoder.deep);
            let rate = megabits(&made, 60);
            let away = off(&made);
            eprintln!(
                "{:?} at {q}: {rate:.1} Mbit/s, {away:.2} off, {:.0} frames a second",
                able.codec,
                made.packets.len() as f64 / made.took.as_secs_f64()
            );
            assert!(made.packets.len() >= 118 && made.packets[0].key);
            // Two seconds: a key frame at the first picture only.
            assert_eq!(made.packets.iter().filter(|p| p.key).count(), 1);
            // How much less is the card's own: NVIDIA's H.264 takes 6.7
            // and 5.8 for the first two.
            assert!(rate < last.0, "a lower quality takes less");
            assert!(away >= last.1, "and is further from the picture");
            last = (rate, away);
        }
    }
}

/// By hand: what looking harder costs and saves.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_what_effort_costs() {
    start();
    let (d, c) = card();
    for able in on(&d, &c) {
        for effort in [0, 20, 30, 35, 40, 45, 50] {
            let video = Video {
                codec: able.codec,
                effort,
                ..Video::default()
            };
            let made = encode(&d, &c, &plan(video, (1920, 1080), 60), false, 120);
            eprintln!(
                "{:?} effort {effort}: {:.1} Mbit/s, {:.2} off, {:.0} frames a second",
                able.codec,
                megabits(&made, 60),
                off(&made),
                made.packets.len() as f64 / made.took.as_secs_f64()
            );
        }
    }
}

/// By hand: how near the encoders stay to the bits they are given.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_a_rate_asked_for_is_kept_to() {
    start();
    let (d, c) = card();
    for able in on(&d, &c) {
        for rate in [Rate::Constant(12_000_000), Rate::Variable(12_000_000)] {
            let video = Video {
                codec: able.codec,
                rate,
                ..Video::default()
            };
            let made = encode(&d, &c, &plan(video, (1920, 1080), 60), false, 300);
            let got = megabits(&made, 60);
            eprintln!("{:?} {rate:?}: {got:.1} Mbit/s", able.codec);
            assert!((9.0..19.0).contains(&got), "{got}");
        }
    }
}

/// By hand: an HDR video arrives at a player with the light it was made
/// with, and says so.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_an_hdr_video_plays_with_its_light() {
    start();
    let (d, c) = card();
    let deep: Vec<Able> = on(&d, &c).into_iter().filter(|a| a.deep).collect();
    if deep.is_empty() {
        eprintln!("this card has no ten bit encoder: nothing to test");
    }
    // Asked for in H.264, which has no ten bits: another takes it.
    if let Some(first) = deep.first() {
        let video = Video {
            codec: Codec::H264,
            hdr: true,
            ..Video::default()
        };
        let made = encode(&d, &c, &plan(video, (1280, 720), 60), false, 10);
        assert_eq!((made.encoder.codec, made.encoder.deep), (first.codec, true));
    }
    for able in deep {
        let video = Video {
            codec: able.codec,
            rate: Rate::Quality(18),
            hdr: true,
            ..Video::default()
        };
        let size = (1280, 720);
        let made = encode(&d, &c, &plan(video, size, 60), false, 30);
        assert!(made.encoder.deep);
        let (rows, native) = played(&made, &MFVideoFormat_P010);
        // SAFETY: plain questions to a live media type.
        unsafe {
            let is = |key: &GUID| native.GetUINT32(key).unwrap_or(0) as i32;
            assert_eq!(is(&MF_MT_VIDEO_PRIMARIES), MFVideoPrimaries_BT2020.0);
            assert_eq!(is(&MF_MT_TRANSFER_FUNCTION), MFVideoTransFunc_2084.0);
        }
        // The middle of patches, where nothing is lost to the edges.
        let right = scene(0, size);
        let (mut sum, mut count) = (0.0, 0);
        for y in (6..size.1).step_by(12) {
            for x in (6..size.0).step_by(12) {
                let [b, g, r, _] = right[(y * size.0 + x) as usize].map(|v| f64::from(v) / 255.0);
                let light = [r, g, b].map(crate::light::from_srgb);
                let want = luma_chroma(Light::PLAIN.deep(light))[0];
                let i = (y * size.0 + x) as usize * 2;
                let got = u16::from_le_bytes([rows[i], rows[i + 1]]) >> 6;
                sum += (f64::from(got) - want).abs();
                count += 1;
            }
        }
        let off = sum / f64::from(count);
        eprintln!("{:?}: luma {off:.2} of 1023 off", able.codec);
        assert!(off < 8.0);
    }
}

/// By hand: what the software encoder manages at the most it is asked for.
#[test]
#[ignore = "takes the whole processor for a moment"]
fn native_the_processors_encoder_keeps_up() {
    start();
    let (d, c) = card();
    for effort in [0, 25, 50, 100] {
        let video = Video {
            effort,
            ..Video::default().in_software()
        };
        let made = encode(&d, &c, &plan(video, (1920, 1080), 30), true, 90);
        let speed = made.packets.len() as f64 / made.took.as_secs_f64();
        eprintln!(
            "effort {effort}: {speed:.0} frames a second, {:.1} Mbit/s, {:.2} off, {} packets",
            megabits(&made, 30),
            off(&made),
            made.packets.len(),
        );
    }
}
