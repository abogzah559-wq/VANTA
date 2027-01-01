//! The video encoders (`05` C2), through Media Foundation: the graphics
//! card's own (NVENC, AMF or Quick Sync, whichever is on the card that has
//! the picture), which takes the picture where it lies, and Windows' own on
//! the processor where the card has none.
//!
//! A hardware encoder says when it wants a picture and when it has a frame.
//! It says so on a thread of Windows'; the video side is woken by its bell
//! and does all the asking and giving itself.

use super::{fail, Bell};
use crate::codec::{about, peak, Able, Codec, Rate, Video};
use crate::mp4::Colour;
use crate::stream;
use crate::turns::{Turns, Unruly};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Arc;
use windows::core::{implement, IUnknownImpl, Interface, Ref, Result, GUID, HRESULT};
use windows::Win32::Foundation::{E_NOTIMPL, LUID};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

/// One encoded frame.
pub struct Packet {
    pub time: i64,
    pub key: bool,
    pub data: Vec<u8>,
}

/// What is to be encoded.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    pub video: Video,
    pub size: (u32, u32),
    /// Frames a second.
    pub fps: u32,
    /// What the encoder before this one did that it must not.
    pub after: Option<Unruly>,
}

impl Plan {
    /// About what it takes, bits a second.
    pub fn about(&self, codec: Codec) -> u32 {
        about(codec, self.video.rate, self.size.0, self.size.1, self.fps)
    }
}

/// What a hardware encoder said and was not answered yet.
struct Heard {
    /// Pictures it wants.
    wants: AtomicU32,
    /// Frames it has.
    has: AtomicU32,
    /// What went wrong, if something did.
    wrong: AtomicI32,
    bell: Arc<Bell>,
}

/// Listens to a hardware encoder.
#[implement(IMFAsyncCallback)]
struct Ear {
    events: IMFMediaEventGenerator,
    heard: Arc<Heard>,
}

impl Ear {
    fn hear(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        // SAFETY: the result Windows calls with; a live event.
        let (kind, status) = unsafe {
            let event = self.events.EndGetEvent(result.ok()?)?;
            (event.GetType()?, event.GetStatus()?)
        };
        status.ok()?;
        if kind == METransformNeedInput.0 as u32 {
            self.heard.wants.fetch_add(1, Ordering::AcqRel);
        } else if kind == METransformHaveOutput.0 as u32 {
            self.heard.has.fetch_add(1, Ordering::AcqRel);
        } else if kind == MEError.0 as u32 {
            return Err(fail("the encoder failed"));
        }
        Ok(())
    }
}

impl IMFAsyncCallback_Impl for Ear_Impl {
    fn GetParameters(&self, _flags: *mut u32, _queue: *mut u32) -> Result<()> {
        // The usual ones.
        Err(E_NOTIMPL.into())
    }

    fn Invoke(&self, result: Ref<IMFAsyncResult>) -> Result<()> {
        let next = self.hear(result).and_then(|()| {
            // SAFETY: a live generator; this listener lives as long as
            // Windows holds it.
            unsafe {
                self.events
                    .BeginGetEvent(&self.to_interface::<IMFAsyncCallback>(), None)
            }
        });
        if let Err(e) = next {
            self.heard.wrong.store(e.code().0, Ordering::Release);
        }
        self.heard.bell.ring();
        Ok(())
    }
}

enum Kind {
    Hardware(Arc<Heard>),
    /// Takes pictures from memory, and answers at once.
    Software {
        staging: ID3D11Texture2D,
        ctx: ID3D11DeviceContext,
        done: VecDeque<Packet>,
    },
}

pub struct Encoder {
    mft: IMFTransform,
    api: Option<ICodecAPI>,
    kind: Kind,
    plan: Plan,
    turns: Turns,
    /// The output samples are the encoder's own (hardware ones give them).
    provides: bool,
    out_size: u32,
    size: (u32, u32),
    pub codec: Codec,
    /// Ten bits, HDR10.
    pub deep: bool,
    /// What it was told to take about a second, bits.
    pub about: u32,
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: ending the stream of a live encoder; one shut down lets
        // go of its listener and of the pictures it held.
        unsafe {
            if !self.is_software() {
                // A card's encoder still has pictures at work on threads of
                // its own: they are given up first, so that none of them
                // finds it gone.
                let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            }
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

fn subtype(codec: Codec) -> GUID {
    match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Av1 => MFVideoFormat_AV1,
    }
}

fn set_size(t: &IMFMediaType, key: &GUID, hi: u32, lo: u32) -> Result<()> {
    // SAFETY: a live media type.
    unsafe { t.SetUINT64(key, (u64::from(hi) << 32) | u64::from(lo)) }
}

/// The card a device is on.
fn card(device: &ID3D11Device) -> Result<LUID> {
    // SAFETY: plain questions to live objects.
    unsafe {
        let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
        Ok(adapter.GetDesc()?.AdapterLuid)
    }
}

/// A device as Media Foundation is handed one.
pub(super) fn manager(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
    let (mut token, mut manager) = (0u32, None);
    // SAFETY: valid out pointers; a live device.
    unsafe {
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager: IMFDXGIDeviceManager = manager.ok_or_else(|| fail("no device manager"))?;
        manager.ResetDevice(device, token)?;
        Ok(manager)
    }
}

/// The encoders Windows lists for a codec: the card's own, or its own on the
/// processor.
fn listed(codec: Codec, card: Option<LUID>) -> Result<Vec<IMFActivate>> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype(codec),
    };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: Media Foundation's list is taken over whole and its memory
    // given back; the card's name is copied by the call it is passed to.
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(|| fail("no attributes"))?;
        let from = match &card {
            Some(luid) => {
                let bytes = std::slice::from_raw_parts(
                    std::ptr::from_ref(luid).cast::<u8>(),
                    size_of::<LUID>(),
                );
                attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, bytes)?;
                MFT_ENUM_FLAG_HARDWARE
            }
            None => MFT_ENUM_FLAG_SYNCMFT,
        };
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            from | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&output),
            &attributes,
            &mut list,
            &mut count,
        )?;
        let found = (0..count as usize)
            .filter_map(|i| std::ptr::read(list.add(i)))
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(found)
    }
}

/// The encoders a card has, tried: one that is listed but does not start is
/// none.
pub fn on(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Vec<Able> {
    let Ok(bell) = Bell::new().map(Arc::new) else {
        return Vec::new();
    };
    let starts = |codec, hdr| {
        let plan = Plan {
            video: Video {
                codec,
                hdr,
                ..Video::default()
            },
            size: (1920, 1080),
            fps: 60,
            after: None,
        };
        Encoder::hardware(device, ctx, &plan, codec, hdr, &bell).is_ok()
    };
    Codec::ALL
        .into_iter()
        .filter(|&codec| starts(codec, false))
        .map(|codec| Able {
            codec,
            deep: codec != Codec::H264 && starts(codec, true),
        })
        .collect()
}

/// A constant quality for an encoder that counts it from 1 to 100.
fn percent(q: u8) -> u32 {
    (u32::from(51 - q.min(51)) * 100 / 51).max(1)
}

impl Encoder {
    /// The encoder for the plan on this card: the codec asked for, else
    /// another one it has. An error where it has none that takes the
    /// picture.
    pub fn on_the_card(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        plan: &Plan,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let mut last = fail("no video encoder on the graphics card");
        // Ten bits first where they are wanted, in whatever has them.
        for deep in [true, false] {
            if deep && !plan.video.hdr {
                continue;
            }
            for codec in plan.video.codec.first() {
                if deep && codec == Codec::H264 {
                    continue;
                }
                // Only H.264 has a kind of video without any other order.
                if plan.after == Some(Unruly::Order) && codec != Codec::H264 {
                    continue;
                }
                match Self::hardware(device, ctx, plan, codec, deep, bell) {
                    Ok(e) => return Ok(e),
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }

    fn hardware(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        plan: &Plan,
        codec: Codec,
        deep: bool,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let mut last = fail("no hardware encoder for this codec");
        for activate in listed(codec, Some(card(device)?))? {
            match Self::open(&activate, device, ctx, plan, codec, deep, Some(bell)) {
                Ok(e) => return Ok(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Windows' own H.264 encoder, on the processor.
    pub fn software(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        plan: &Plan,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let mut last = fail("Windows has no video encoder");
        for activate in listed(Codec::H264, None)? {
            match Self::open(&activate, device, ctx, plan, Codec::H264, false, None) {
                Ok(e) => {
                    // Nobody else rings for it.
                    bell.ring();
                    return Ok(e);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// `bell`: a hardware encoder's; without it, one on the processor.
    fn open(
        activate: &IMFActivate,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        plan: &Plan,
        codec: Codec,
        deep: bool,
        bell: Option<&Arc<Bell>>,
    ) -> Result<Self> {
        let about = plan.about(codec);
        let (w, h) = plan.size;
        // SAFETY: (all below) calls on objects created here.
        unsafe {
            let mft: IMFTransform = activate.ActivateObject()?;
            if bell.is_some() {
                let attributes = mft.GetAttributes()?;
                attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
                let manager = manager(device)?;
                mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
            }
            let api: Option<ICodecAPI> = mft.cast().ok();
            if let Some(api) = &api {
                tell(api, plan, codec, about);
            }

            let of = |subtype: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                set_size(&t, &MF_MT_FRAME_SIZE, w, h)?;
                set_size(&t, &MF_MT_FRAME_RATE, plan.fps, 1)?;
                set_size(&t, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                let (primaries, curve, matrix) = if deep {
                    (
                        MFVideoPrimaries_BT2020,
                        MFVideoTransFunc_2084,
                        MFVideoTransferMatrix_BT2020_10,
                    )
                } else {
                    (
                        MFVideoPrimaries_BT709,
                        MFVideoTransFunc_709,
                        MFVideoTransferMatrix_BT709,
                    )
                };
                t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, primaries.0 as u32)?;
                t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, curve.0 as u32)?;
                t.SetUINT32(&MF_MT_YUV_MATRIX, matrix.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(t)
            };
            let out = of(&subtype(codec))?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, about)?;
            let profile = match (codec, deep) {
                (Codec::H264, _) if plan.after == Some(Unruly::Order) => eAVEncH264VProfile_Base.0,
                (Codec::H264, _) => eAVEncH264VProfile_High.0,
                (Codec::Hevc, false) => eAVEncH265VProfile_Main_420_8.0,
                (Codec::Hevc, true) => eAVEncH265VProfile_Main_420_10.0,
                (Codec::Av1, false) => eAVEncAV1VProfile_Main_420_8.0,
                (Codec::Av1, true) => eAVEncAV1VProfile_Main_420_10.0,
            };
            out.SetUINT32(&MF_MT_VIDEO_PROFILE, profile as u32)?;
            mft.SetOutputType(0, &out, 0)?;
            let taken = if deep {
                MFVideoFormat_P010
            } else {
                MFVideoFormat_NV12
            };
            mft.SetInputType(0, &of(&taken)?, 0)?;

            let info = mft.GetOutputStreamInfo(0)?;
            let provides = info.dwFlags
                & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                    | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                != 0;
            let kind = match bell {
                Some(bell) => {
                    let heard = Arc::new(Heard {
                        wants: AtomicU32::new(0),
                        has: AtomicU32::new(0),
                        wrong: AtomicI32::new(0),
                        bell: Arc::clone(bell),
                    });
                    let events: IMFMediaEventGenerator = mft.cast()?;
                    let ear: IMFAsyncCallback = Ear {
                        events: events.clone(),
                        heard: Arc::clone(&heard),
                    }
                    .into();
                    events.BeginGetEvent(&ear, None)?;
                    Kind::Hardware(heard)
                }
                None => Kind::Software {
                    staging: staging(device, plan.size)?,
                    ctx: ctx.clone(),
                    done: VecDeque::new(),
                },
            };
            let encoder = Self {
                mft,
                api,
                kind,
                plan: *plan,
                turns: Turns::default(),
                provides,
                out_size: info.cbSize.max(w * h),
                size: plan.size,
                codec,
                deep,
                about,
            };
            let mft = &encoder.mft;
            if !encoder.is_software() {
                // The one on the processor refuses it before it has begun.
                mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
            }
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(encoder)
        }
    }

    pub fn is_software(&self) -> bool {
        matches!(self.kind, Kind::Software { .. })
    }

    /// Pictures a second, at the most.
    pub fn fps(&self) -> u32 {
        self.plan.fps
    }

    /// Whether another is to take its place, and what for.
    pub fn unruly(&self, now: i64) -> Option<Unruly> {
        let every = i64::from(self.plan.video.key_secs) * 10_000_000;
        self.turns.unruly(now, every)
    }

    /// Another in its place that does not do what this one does: it begins
    /// with a key frame. It may make another kind of video.
    pub fn instead(
        &self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        bell: &Arc<Bell>,
        what: Unruly,
    ) -> Result<Self> {
        let mut plan = self.plan;
        plan.after = Some(what);
        // The one it had, whatever was asked for.
        plan.video.codec = self.codec;
        plan.video.hdr = self.deep && what != Unruly::Order;
        // It had its second try.
        let twice = what == Unruly::Order && self.plan.after == Some(what);
        if self.is_software() && twice {
            return Err(fail("no encoder keeps the pictures in their order"));
        }
        if !self.is_software() && !twice {
            if let Ok(e) = Self::on_the_card(device, ctx, &plan, bell) {
                return Ok(e);
            }
        }
        Self::software(device, ctx, &plan, bell)
    }

    /// What the file says of its colours, for a screen with this light.
    pub fn colour(&self, light: crate::mp4::Light) -> Colour {
        if self.deep {
            Colour::Hdr(light)
        } else {
            Colour::Sdr
        }
    }

    /// Whether it takes a picture now. Its bell rings when that changes.
    pub fn wants(&self) -> Result<bool> {
        let Kind::Hardware(heard) = &self.kind else {
            return Ok(true);
        };
        let wrong = heard.wrong.load(Ordering::Acquire);
        if wrong != 0 {
            return Err(HRESULT(wrong).into());
        }
        Ok(heard.wants.load(Ordering::Acquire) > 0)
    }

    /// Hands over the frames it has.
    pub fn hand(&mut self, sink: &mut impl FnMut(Packet)) -> Result<()> {
        match &mut self.kind {
            Kind::Software { done, .. } => done.drain(..).for_each(sink),
            Kind::Hardware(heard) => {
                let heard = Arc::clone(heard);
                while heard.has.load(Ordering::Acquire) > 0 {
                    heard.has.fetch_sub(1, Ordering::AcqRel);
                    if let Some(p) = self.output()? {
                        sink(p);
                    }
                }
            }
        }
        Ok(())
    }

    fn force_key(&self) {
        #[cfg(test)]
        if tests::is_deaf() {
            return;
        }
        if let Some(api) = &self.api {
            // SAFETY: a live codec interface.
            unsafe {
                let _ = api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
        }
    }

    /// Gives it a picture ([`Encoder::wants`] one); `key`: it is to be one
    /// that needs no other.
    pub fn input(
        &mut self,
        picture: &ID3D11Texture2D,
        (time, long): (i64, i64),
        key: bool,
    ) -> Result<()> {
        if key {
            self.force_key();
        }
        let buffer = match &self.kind {
            // SAFETY: a texture of the encoder's device.
            Kind::Hardware(_) => unsafe {
                let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, picture, 0, false)?;
                if let Ok(b2) = buffer.cast::<IMF2DBuffer>() {
                    buffer.SetCurrentLength(b2.GetContiguousLength()?)?;
                }
                buffer
            },
            Kind::Software { staging, ctx, .. } => read(ctx, picture, staging, self.size)?,
        };
        // SAFETY: a sample of the buffer made above.
        unsafe {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(long)?;
            self.mft.ProcessInput(0, &sample, 0)?;
        }
        self.turns.give(time, key);
        if let Kind::Hardware(heard) = &self.kind {
            heard.wants.fetch_sub(1, Ordering::AcqRel);
            return Ok(());
        }
        self.answers()
    }

    /// Nothing more comes: it is to hand over what it still has.
    pub fn drain(&mut self) -> Result<()> {
        // SAFETY: messages to a live encoder.
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        if self.is_software() {
            self.answers()?;
        }
        Ok(())
    }

    /// What the one on the processor has to say, which it does here and now.
    fn answers(&mut self) -> Result<()> {
        while let Some(p) = self.output()? {
            if let Kind::Software { done, .. } = &mut self.kind {
                done.push_back(p);
            }
        }
        Ok(())
    }

    fn output(&mut self) -> Result<Option<Packet>> {
        loop {
            let Some((said, packet)) = self.next()? else {
                return Ok(None);
            };
            if let Some(time) = self.turns.take(said, packet.key) {
                return Ok(Some(Packet { time, ..packet }));
            }
            // One out of its turn is none.
            if !self.is_software() {
                return Ok(None);
            }
        }
    }

    /// The next it has, and the time it says for it.
    fn next(&self) -> Result<Option<(Option<i64>, Packet)>> {
        // SAFETY: ProcessOutput with one buffer; the sample is taken back.
        unsafe {
            let own = if self.provides {
                None
            } else {
                let s = MFCreateSample()?;
                let b = MFCreateMemoryBuffer(self.out_size)?;
                s.AddBuffer(&b)?;
                Some(s)
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(own),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut buffers, &mut status);
            let sample = ManuallyDrop::take(&mut buffers[0].pSample);
            ManuallyDrop::drop(&mut buffers[0].pEvents);
            if let Err(e) = r {
                if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                    // The encoder settled its output type: take it again.
                    if let Ok(t) = self.mft.GetOutputAvailableType(0, 0) {
                        let _ = self.mft.SetOutputType(0, &t, 0);
                    }
                    return Ok(None);
                }
                if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
                    return Ok(None);
                }
                return Err(e);
            }
            let Some(sample) = sample else {
                return Ok(None);
            };
            let said = sample.GetSampleTime().ok();
            let key = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            buffer.Unlock()?;
            let key = stream::is_key(self.codec, &data).unwrap_or(key);
            Ok(Some((said, Packet { time: 0, key, data })))
        }
    }
}

/// Tells an encoder what to keep to. What it does not know it leaves.
fn tell(api: &ICodecAPI, plan: &Plan, codec: Codec, about: u32) {
    // SAFETY: a live codec interface.
    let say = |key: &GUID, v: VARIANT| unsafe { api.SetValue(key, &v).is_ok() };
    let set = |key: &GUID, v: u32| say(key, VARIANT::from(v));
    let mode = match plan.video.rate {
        Rate::Quality(_) => eAVEncCommonRateControlMode_Quality,
        Rate::Constant(_) => eAVEncCommonRateControlMode_CBR,
        Rate::Variable(_) => eAVEncCommonRateControlMode_PeakConstrainedVBR,
    };
    set(&CODECAPI_AVEncCommonRateControlMode, mode.0 as u32);
    match plan.video.rate {
        Rate::Quality(q) => {
            // As the codec counts it, for every kind of frame. AV1 counts
            // otherwise: it is told in hundredths.
            let q64 = u64::from(q);
            let all = q64 | q64 << 16 | q64 << 32 | q64 << 48;
            let counted =
                codec != Codec::Av1 && say(&CODECAPI_AVEncVideoEncodeQP, VARIANT::from(all));
            if !counted {
                set(&CODECAPI_AVEncCommonQuality, percent(q));
            }
        }
        Rate::Constant(bits) => {
            set(&CODECAPI_AVEncCommonMeanBitRate, bits);
        }
        Rate::Variable(bits) => {
            set(&CODECAPI_AVEncCommonMeanBitRate, bits);
            set(&CODECAPI_AVEncCommonMaxBitRate, peak(about));
        }
    }
    // It counts pictures, and a game draws fewer than there may be: one that
    // makes no key frame when it is asked to is to make them more often.
    let often = if plan.after == Some(Unruly::Deaf) {
        3
    } else {
        1
    };
    let every = plan.fps * plan.video.key_secs;
    set(&CODECAPI_AVEncMPVGOPSize, (every / often).max(1));
    set(&CODECAPI_AVEncMPVDefaultBPictureCount, 0);
    say(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
    #[cfg(test)]
    tests::mislead(plan, &say);
    set(&CODECAPI_AVEncCommonQualityVsSpeed, plan.video.effort);
}

/// A texture the processor reads pictures from.
fn staging(device: &ID3D11Device, (w, h): (u32, u32)) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut t = None;
    // SAFETY: a valid description and out pointer.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
    t.ok_or_else(|| fail("no staging texture"))
}

/// A picture for the encoder on the processor: its lines, one after the
/// other, then those of its colour.
fn read(
    ctx: &ID3D11DeviceContext,
    picture: &ID3D11Texture2D,
    staging: &ID3D11Texture2D,
    (w, h): (u32, u32),
) -> Result<IMFMediaBuffer> {
    let (w, lines) = (w as usize, h as usize * 3 / 2);
    // SAFETY: two textures of one size and format; the copy is mapped for
    // reading and unmapped, and has `lines` lines of `RowPitch` bytes; the
    // buffer is as large as what is written to it.
    unsafe {
        ctx.CopyResource(staging, picture);
        let buffer = MFCreateMemoryBuffer((w * lines) as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let mapped = ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut map));
        if mapped.is_ok() {
            for y in 0..lines {
                let from = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                std::ptr::copy_nonoverlapping(from, to.add(y * w), w);
            }
            ctx.Unmap(staging, 0);
        }
        buffer.Unlock()?;
        mapped?;
        buffer.SetCurrentLength((w * lines) as u32)?;
        Ok(buffer)
    }
}

#[cfg(test)]
pub(super) mod tests;
