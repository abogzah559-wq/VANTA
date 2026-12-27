//! Where the sound comes from: the default output as it plays, one
//! process's part of it, the microphone. Windows itself makes 48 kHz stereo
//! floats of each.

use super::{fail, qpc_100ns, Bell};
use std::cell::Cell;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::core::{implement, Interface, Ref, Result, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, IAgileObject, IAgileObject_Impl, BLOB, CLSCTX_ALL,
};
use windows::Win32::System::Variant::VT_BLOB;

/// What a [`Tap`] is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On {
    /// All that the default output plays.
    Output,
    /// This process and those it started.
    Process(u32),
    /// The default microphone.
    Mic,
}

/// How long Windows keeps sound for us: a game may hold our thread up. One
/// app's sound it keeps for 40 ms, whatever is asked.
const KEPT: i64 = 2_000_000;

/// How long after it is handed over the output's sound is heard, 100 ns: no
/// device is much sooner (measured with the microphone: 15 to 17 ms).
const HEARD: i64 = 150_000;

/// How much sooner than the output's sound one app's is handed over, 100 ns:
/// before Windows' own changes to what the device plays (16 ms on the laptop
/// this was measured on).
const APP_SOONER: i64 = 150_000;

/// When the output's sound was really handed over, against what Windows says
/// of it.
///
/// It says when the sound will be heard, and errs: 10 to 60 ms late on the
/// same laptop, another figure each time it is opened, where the microphone
/// hears it as long after it was handed over ([`HEARD`]) each time. So the
/// times are kept for how they follow on, and moved to where the youngest
/// packet begins when it comes.
#[derive(Debug, Default)]
struct Handed {
    /// The least that a packet had begun ago, lately and just before that.
    least: Cell<[Option<i64>; 2]>,
    /// Since when it is measured, and where the last packet began.
    since: Cell<i64>,
    end: Cell<i64>,
}

impl Handed {
    /// Sound after a pause this long may have been put elsewhere.
    const PAUSE: i64 = 1_000_000;
    /// For how long the least is kept.
    const LATELY: i64 = 100_000_000;

    /// Packets came at `now`; by their times the first began at `from`, the
    /// last at `last`.
    fn came(&self, now: i64, from: i64, last: i64) {
        let mut least = self.least.get();
        if from - self.end.get() > Self::PAUSE {
            least = [None; 2];
            self.since.set(now);
        } else if now - self.since.get() > Self::LATELY {
            least = [None, least[0]];
            self.since.set(now);
        }
        least[0] = Some(least[0].map_or(now - last, |l| l.min(now - last)));
        self.least.set(least);
        self.end.set(last);
    }

    /// How much later than its times say the sound was handed over.
    fn later(&self) -> i64 {
        self.least.get().into_iter().flatten().min().unwrap_or(0)
    }
}

/// A source of sound, open.
pub struct Tap {
    pub on: On,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    handed: Handed,
    /// Where the last packet ended, by its own time.
    end: Cell<i64>,
}

// SAFETY: Windows' sound objects may be used from any thread of the
// process's common apartment, where both threads that see one are.
unsafe impl Send for Tap {}

/// A packet's samples; when, on the performance counter, the first of them
/// began to be heard (100 ns); and whether nothing was left out before it.
pub type Heard<'a> = &'a mut dyn FnMut(&[f32], i64, bool);

/// Packets follow on within 0.1 ms, and what is lost is 10 ms or more.
const LOST: i64 = 20_000;

impl Tap {
    /// Opens and starts it; `bell` rings when it has something.
    pub fn open(on: On, bell: &Bell) -> Result<Self> {
        let client = match on {
            On::Output => endpoint(eRender)?,
            On::Mic => endpoint(eCapture)?,
            On::Process(pid) => process(pid)?,
        };
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if on != On::Mic {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        let format = WAVEFORMATEX {
            wFormatTag: 3, // 32-bit floats
            nChannels: 2,
            nSamplesPerSec: crate::sound::RATE,
            nAvgBytesPerSec: crate::sound::RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // SAFETY: WASAPI set-up on an object owned here; the event outlives
        // the client (the caller keeps the bell).
        unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, KEPT, 0, &format, None)?;
            client.SetEventHandle(bell.handle())?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self {
                on,
                client,
                capture,
                handed: Handed::default(),
                end: Cell::new(0),
            })
        }
    }

    /// Hands over everything that came. An error: it is gone (unplugged,
    /// another one is the default).
    pub fn take(&self, heard: Heard) -> Result<()> {
        let mut came: Vec<(i64, Vec<f32>)> = Vec::new();
        // SAFETY: every buffer taken is released, on this thread, and read
        // within the frames Windows says it has.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut at) =
                    (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut at))?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                let n = frames as usize * 2;
                let samples = if silent || data.is_null() {
                    vec![0.0; n]
                } else {
                    std::slice::from_raw_parts(data.cast(), n).to_vec()
                };
                came.push((at as i64, samples));
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        if let (On::Output, Some(first), Some(last)) = (self.on, came.first(), came.last()) {
            self.handed.came(qpc_100ns(), first.0, last.0);
        }
        for (at, samples) in &came {
            let long = (samples.len() / 2) as i64 * 10_000_000 / i64::from(crate::sound::RATE);
            let follows = (at - self.end.replace(at + long)).abs() < LOST;
            let later = match self.on {
                On::Output => HEARD + self.handed.later(),
                // Said to have begun as long ago as it is, when it comes.
                On::Process(_) => HEARD + APP_SOONER + long,
                // When it was spoken.
                On::Mic => 0,
            };
            heard(samples, at + later, follows);
        }
        Ok(())
    }

    /// Whether it gives sound all the time, silence too, and keeps little of
    /// it.
    pub fn is_app(&self) -> bool {
        matches!(self.on, On::Process(_))
    }

    /// Stops, and forgets what was not taken.
    pub fn rest(&self) {
        // SAFETY: a live client.
        unsafe {
            let _ = self.client.Stop();
            let _ = self.client.Reset();
        }
    }

    pub fn go_on(&self) -> Result<()> {
        // SAFETY: a live client, stopped.
        unsafe { self.client.Start() }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: a live client.
        let _ = unsafe { self.client.Stop() };
    }
}

fn devices() -> Result<IMMDeviceEnumerator> {
    // SAFETY: COM is ready on this thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn endpoint(flow: EDataFlow) -> Result<IAudioClient> {
    // SAFETY: plain questions to live objects.
    unsafe {
        devices()?
            .GetDefaultAudioEndpoint(flow, eConsole)?
            .Activate(CLSCTX_ALL, None)
    }
}

/// Rings when Windows has an answer.
#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct Answer(Arc<Bell>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Answer_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        self.0.ring();
        Ok(())
    }
}

impl IAgileObject_Impl for Answer_Impl {}

/// One process's sound with that of those it started. Windows 10 2004 has
/// it, though its documentation says later.
fn process(pid: u32) -> Result<IAudioClient> {
    let mut asked = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    let bell = Arc::new(Bell::new()?);
    let answer: IActivateAudioInterfaceCompletionHandler = Answer(Arc::clone(&bell)).into();
    // SAFETY: the parameters are on this stack until Windows answered or the
    // wait ended; the variant only points at them and is not freed.
    unsafe {
        let mut words = ManuallyDrop::new(PROPVARIANT::default());
        let inner = &mut *words.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB {
            cbSize: size_of_val(&asked) as u32,
            pBlobData: (&raw mut asked).cast(),
        };
        let going = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*words),
            &answer,
        )?;
        if !bell.wait(Duration::from_secs(3)) {
            return Err(fail("Windows does not hand over one app's sound"));
        }
        let (mut how, mut made) = (HRESULT(0), None);
        going.GetActivateResult(&mut how, &mut made)?;
        how.ok()?;
        made.ok_or_else(|| fail("Windows gave no sound"))?.cast()
    }
}

/// What changed since it was looked at.
#[derive(Default)]
pub struct Changes {
    pub output: AtomicBool,
    pub mic: AtomicBool,
    /// An app began to play, or is there that could.
    pub apps: AtomicBool,
}

/// Rings the bell when another device is the default, or an app begins to
/// play.
pub struct Watch {
    pub changes: Arc<Changes>,
    bell: Arc<Bell>,
    devices: IMMDeviceEnumerator,
    ears: IMMNotificationClient,
    apps: Option<(IAudioSessionManager2, IAudioSessionNotification)>,
    /// Those that are silent, and what listens to them.
    silent: Vec<(u32, IAudioSessionControl2)>,
    heeded: Vec<(IAudioSessionControl2, IAudioSessionEvents)>,
}

impl Watch {
    pub fn new(bell: &Arc<Bell>, changes: &Arc<Changes>) -> Result<Self> {
        let changes = Arc::clone(changes);
        let devices = devices()?;
        let ears: IMMNotificationClient = Devices {
            changes: Arc::clone(&changes),
            bell: Arc::clone(bell),
        }
        .into();
        // SAFETY: taken back in `drop`.
        unsafe { devices.RegisterEndpointNotificationCallback(&ears)? };
        Ok(Self {
            changes,
            bell: Arc::clone(bell),
            devices,
            ears,
            apps: None,
            silent: Vec::new(),
            heeded: Vec::new(),
        })
    }

    /// The processes that play on the default output, or have it open, and
    /// whether each plays now; from now on new ones ring. Not this one,
    /// which only listens.
    pub fn players(&mut self) -> Result<Vec<(u32, bool)>> {
        self.forget_apps();
        let ears: IAudioSessionNotification = Apps {
            changes: Arc::clone(&self.changes),
            bell: Arc::clone(&self.bell),
        }
        .into();
        // SAFETY: plain questions to live objects; the listener is taken
        // back in `forget_apps`.
        unsafe {
            let device = self.devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            manager.RegisterSessionNotification(&ears)?;
            // Windows tells of new ones once those there were listed.
            let all = sessions(&manager);
            self.apps = Some((manager, ears));
            let mut found: Vec<(u32, bool)> = Vec::new();
            for (pid, now, one) in all? {
                if pid == std::process::id() {
                    continue;
                }
                if !now {
                    self.silent.push((pid, one));
                }
                match found.iter_mut().find(|(p, _)| *p == pid) {
                    Some((_, plays)) => *plays |= now,
                    None => found.push((pid, now)),
                }
            }
            found.sort_unstable();
            Ok(found)
        }
    }

    /// Rings too when one of these, silent as the players were listed,
    /// begins to play.
    pub fn heed(&mut self, pids: &[u32]) {
        for (pid, one) in std::mem::take(&mut self.silent) {
            if !pids.contains(&pid) {
                continue;
            }
            let begins = Begins {
                changes: Arc::clone(&self.changes),
                bell: Arc::clone(&self.bell),
            };
            let ears: IAudioSessionEvents = begins.into();
            // SAFETY: a live session; the listener is taken back in
            // `forget_apps`.
            unsafe {
                if one.RegisterAudioSessionNotification(&ears).is_ok() {
                    // It may have begun since it was listed.
                    if one.GetState().is_ok_and(|s| s == AudioSessionStateActive) {
                        let _ = ears.OnStateChanged(AudioSessionStateActive);
                    }
                    self.heeded.push((one, ears));
                }
            }
        }
    }

    fn forget_apps(&mut self) {
        self.silent.clear();
        for (one, ears) in self.heeded.drain(..) {
            // SAFETY: registered in `heed`.
            let _ = unsafe { one.UnregisterAudioSessionNotification(&ears) };
        }
        if let Some((manager, ears)) = self.apps.take() {
            // SAFETY: registered in `players`.
            let _ = unsafe { manager.UnregisterSessionNotification(&ears) };
        }
    }
}

/// The processes that play on a device, or could at once: whether each plays
/// now.
fn sessions(manager: &IAudioSessionManager2) -> Result<Vec<(u32, bool, IAudioSessionControl2)>> {
    let mut found = Vec::new();
    // SAFETY: plain questions to live objects.
    unsafe {
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let one: IAudioSessionControl2 = list.GetSession(i)?.cast()?;
            let state = one.GetState()?;
            // Windows' own sounds have no process.
            if let (true, Ok(pid @ 1..)) = (state != AudioSessionStateExpired, one.GetProcessId()) {
                found.push((pid, state == AudioSessionStateActive, one));
            }
        }
    }
    Ok(found)
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.forget_apps();
        // SAFETY: registered in `new`.
        let _ = unsafe {
            self.devices
                .UnregisterEndpointNotificationCallback(&self.ears)
        };
    }
}

#[implement(IMMNotificationClient)]
struct Devices {
    changes: Arc<Changes>,
    bell: Arc<Bell>,
}

impl IMMNotificationClient_Impl for Devices_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if role == eConsole {
            let which = if flow == eCapture {
                &self.changes.mic
            } else {
                &self.changes.output
            };
            which.store(true, Ordering::Release);
            self.bell.ring();
        }
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[implement(IAudioSessionNotification)]
struct Apps {
    changes: Arc<Changes>,
    bell: Arc<Bell>,
}

impl IAudioSessionNotification_Impl for Apps_Impl {
    fn OnSessionCreated(&self, _: Ref<IAudioSessionControl>) -> Result<()> {
        self.changes.apps.store(true, Ordering::Release);
        self.bell.ring();
        Ok(())
    }
}

/// Rings when a session begins to play.
#[implement(IAudioSessionEvents)]
struct Begins {
    changes: Arc<Changes>,
    bell: Arc<Bell>,
}

impl IAudioSessionEvents_Impl for Begins_Impl {
    fn OnStateChanged(&self, state: AudioSessionState) -> Result<()> {
        if state == AudioSessionStateActive {
            self.changes.apps.store(true, Ordering::Release);
            self.bell.ring();
        }
        Ok(())
    }

    fn OnDisplayNameChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnIconPathChanged(&self, _: &PCWSTR, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSimpleVolumeChanged(&self, _: f32, _: BOOL, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnChannelVolumeChanged(&self, _: u32, _: *const f32, _: u32, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnGroupingParamChanged(&self, _: *const GUID, _: *const GUID) -> Result<()> {
        Ok(())
    }

    fn OnSessionDisconnected(&self, _: AudioSessionDisconnectReason) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 10_000;

    /// Packets of 10 ms, said to be heard `late` after they were handed
    /// over, taken `wait` ms after the last of each four was there.
    fn play(h: &Handed, from: i64, late: i64, waits: &[i64]) -> Vec<i64> {
        let mut off = Vec::new();
        for (i, wait) in waits.iter().enumerate() {
            let start = from + i as i64 * 40 * MS;
            let now = start + (40 + wait) * MS;
            h.came(now, start + late, start + 40 * MS + late);
            // Against when it was made.
            off.push((late + h.later()) / MS);
        }
        off
    }

    #[test]
    fn sound_said_to_be_heard_later_is_put_where_it_was_made() {
        let h = Handed::default();
        // The youngest seen says it best.
        let off = play(&h, 100_000 * MS, 63 * MS, &[6, 9, 2, 8, 0, 5]);
        assert_eq!(off, [6, 6, 2, 2, 0, 0]);
        // Begun again after a pause, with other times: measured anew.
        assert_eq!(play(&h, 200_000 * MS, 24 * MS, &[1, 0, 7]), [1, 0, 0]);
    }

    #[test]
    fn what_was_measured_long_ago_is_forgotten() {
        let h = Handed::default();
        play(&h, 100_000 * MS, 60 * MS, &[0; 10]);
        // The sound goes on, 10 ms sooner said than before.
        let off = play(&h, 100_400 * MS, 50 * MS, &[0; 600]);
        assert_eq!((off[0], off[599]), (-10, 0));
    }
}
