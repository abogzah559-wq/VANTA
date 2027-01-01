//! Windows' sound: the default output's and input's volume and mute, the
//! devices of each and which is the default, and each app's own volume on
//! the default output. Ported from Lucent 2.1.5
//! (`src-tauri/src/win32/audio.rs`, MIT), with the input side added,
//! the apps followed by Windows' session events rather than read when
//! asked, and the thread started by the first [`watch`] and ended with
//! the last.
//!
//! One thread (`audio`, COM MTA) owns every Core Audio object: the device
//! enumerator, each default endpoint's `IAudioEndpointVolume` and the
//! callbacks. Changes made elsewhere (keys, Windows' flyout, another
//! mixer) come by `IAudioEndpointVolumeCallback`; `IMMNotificationClient`
//! binds the endpoints again when a default device changes or a device
//! comes or goes; while the apps are followed, `IAudioSessionNotification`
//! and each session's `IAudioSessionEvents` say when one starts, stops or
//! changes. Nothing is polled. A command (a volume set) is sent to the thread and never waited for: the state it leads to comes
//! to the watchers as every other change does.
#![allow(unsafe_code)]

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

/// An output (speakers, headphones) or an input (microphones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flow {
    Output,
    Input,
}

/// A device Windows can play to or record from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    /// As Windows names it ("Speakers (Realtek(R) Audio)").
    pub name: String,
    pub is_default: bool,
}

/// The default device of one flow, and the others.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Endpoint {
    /// There is a default device and its volume could be read.
    pub available: bool,
    /// 0–100, as Windows' flyout shows it.
    pub volume: u32,
    pub muted: bool,
    pub id: String,
    pub name: String,
    /// Every active device of the flow, the default one marked.
    pub devices: Vec<Device>,
}

/// The sound as last read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub output: Endpoint,
    pub input: Endpoint,
}

impl State {
    pub fn endpoint(&self, flow: Flow) -> &Endpoint {
        match flow {
            Flow::Output => &self.output,
            Flow::Input => &self.input,
        }
    }

    fn endpoint_mut(&mut self, flow: Flow) -> &mut Endpoint {
        match flow {
            Flow::Output => &mut self.output,
            Flow::Input => &mut self.input,
        }
    }
}

/// One app in the mixer: all of its sessions on the default output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppAudio {
    /// A process of the app (a command to the app goes through it).
    pub pid: u32,
    pub pids: Vec<u32>,
    /// Its program's path (empty for Windows' system sounds).
    pub exe: String,
    /// Its name; empty for Windows' system sounds (the page names them).
    pub name: String,
    pub is_system: bool,
    /// One of its sessions is playing.
    pub active: bool,
    pub volume: u32,
    pub muted: bool,
}

/// One session as read from the device.
#[derive(Debug, Clone, PartialEq)]
pub struct RawSession {
    pub pid: u32,
    pub exe: String,
    pub is_system: bool,
    pub active: bool,
    pub expired: bool,
    pub volume: f32,
    pub muted: bool,
}

/// Whether a program only listens: Windows' sound engine and our recorder
/// have a session while something is recorded, and play nothing.
fn only_listens(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    ["audiodg.exe", "vanta-capture.exe"]
        .iter()
        .any(|n| n.eq_ignore_ascii_case(name))
}

fn group_key(r: &RawSession) -> String {
    if r.is_system {
        "::system".into()
    } else if r.exe.is_empty() {
        format!("::pid:{}", r.pid)
    } else {
        r.exe.to_ascii_lowercase()
    }
}

/// The sessions by program (a browser plays through several), expired
/// ones and those that only listen left out: Windows' system sounds first,
/// then the apps playing, then the rest by name. `name_of` names a program
/// from its path.
pub fn group_sessions(raw: &[RawSession], name_of: impl Fn(&str) -> String) -> Vec<AppAudio> {
    let mut groups: Vec<(String, AppAudio)> = Vec::new();
    let plays = |r: &&RawSession| !r.expired && !only_listens(&r.exe);
    for r in raw.iter().filter(plays) {
        let key = group_key(r);
        if let Some((_, g)) = groups.iter_mut().find(|(k, _)| *k == key) {
            if !g.pids.contains(&r.pid) {
                g.pids.push(r.pid);
            }
            g.active |= r.active;
            // Muted only when every session is; as loud as its loudest.
            g.muted &= r.muted;
            g.volume = g.volume.max(scalar_to_percent(r.volume));
            continue;
        }
        let name = if r.is_system {
            String::new()
        } else if r.exe.is_empty() {
            format!("PID {}", r.pid)
        } else {
            name_of(&r.exe)
        };
        groups.push((
            key,
            AppAudio {
                pid: r.pid,
                pids: vec![r.pid],
                exe: r.exe.clone(),
                name,
                is_system: r.is_system,
                active: r.active,
                volume: scalar_to_percent(r.volume),
                muted: r.muted,
            },
        ));
    }
    let mut out: Vec<AppAudio> = groups.into_iter().map(|(_, g)| g).collect();
    out.sort_by(|a, b| {
        b.is_system
            .cmp(&a.is_system)
            .then(b.active.cmp(&a.active))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// A level (0.0–1.0) as the percentage Windows shows.
pub fn scalar_to_percent(scalar: f32) -> u32 {
    (scalar.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// `current` moved by `delta` (the wheel), kept within 0–100.
pub fn stepped(current: u32, delta: i32) -> u32 {
    (i64::from(current) + i64::from(delta)).clamp(0, 100) as u32
}

type OnState = Arc<dyn Fn(&State) + Send + Sync>;
type OnApps = Arc<dyn Fn(&[AppAudio]) + Send + Sync>;

#[derive(Debug)]
enum Command {
    Volume(Flow, u32),
    Step(Flow, i32),
    /// The same for one device, the default or not.
    StepOf(String, i32),
    /// `None` turns it over.
    Mute(Flow, Option<bool>),
    /// A default device changed, or a device came or went.
    Rebind,
    /// An endpoint's volume callback: its volume and mute now.
    Changed(Flow, u32, bool),
    /// Follow the apps (or stop).
    Apps(bool),
    /// A session started, stopped or changed.
    AppsChanged,
    Stop,
}

#[derive(Default)]
struct Hub {
    next: u64,
    on_state: Vec<(u64, OnState)>,
    on_apps: Vec<(u64, OnApps)>,
    tx: Option<Sender<Command>>,
    latest: State,
    apps: Vec<AppAudio>,
}

fn hub() -> &'static Mutex<Hub> {
    static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
    HUB.get_or_init(Mutex::default)
}

fn lock() -> std::sync::MutexGuard<'static, Hub> {
    hub().lock().unwrap_or_else(|e| e.into_inner())
}

/// Watching the sound (or the apps): it ends when this is dropped, and the
/// thread with the last one.
pub struct Watch(u64);

impl Drop for Watch {
    fn drop(&mut self) {
        let mut h = lock();
        let apps_before = !h.on_apps.is_empty();
        h.on_state.retain(|(id, _)| *id != self.0);
        h.on_apps.retain(|(id, _)| *id != self.0);
        let Some(tx) = h.tx.clone() else {
            return;
        };
        if h.on_state.is_empty() && h.on_apps.is_empty() {
            h.tx = None;
            h.latest = State::default();
            h.apps.clear();
            let _ = tx.send(Command::Stop);
        } else if apps_before && h.on_apps.is_empty() {
            h.apps.clear();
            let _ = tx.send(Command::Apps(false));
        }
    }
}

/// Calls `f` with the sound now (once read) and on every change until the
/// [`Watch`] is dropped. `f` runs on the audio thread: it should only hand
/// the state on.
pub fn watch(f: impl Fn(&State) + Send + Sync + 'static) -> Watch {
    let f: OnState = Arc::new(f);
    let mut h = lock();
    let id = h.next;
    h.next += 1;
    h.on_state.push((id, Arc::clone(&f)));
    if h.tx.is_none() {
        start(&mut h);
    } else if h.latest.output.available || h.latest.input.available {
        let now = h.latest.clone();
        drop(h);
        f(&now);
    }
    Watch(id)
}

/// Calls `f` with the apps playing on the default output (once read) and
/// whenever one starts, stops or changes, until the [`Watch`] is dropped.
pub fn watch_apps(f: impl Fn(&[AppAudio]) + Send + Sync + 'static) -> Watch {
    let f: OnApps = Arc::new(f);
    let mut h = lock();
    let id = h.next;
    h.next += 1;
    let first = h.on_apps.is_empty();
    h.on_apps.push((id, Arc::clone(&f)));
    if h.tx.is_none() {
        start(&mut h);
    }
    if first {
        if let Some(tx) = &h.tx {
            let _ = tx.send(Command::Apps(true));
        }
    } else {
        // Read for the others already.
        let now = h.apps.clone();
        drop(h);
        f(&now);
    }
    Watch(id)
}

/// The sound as last read (default while nothing watches it).
pub fn latest() -> State {
    lock().latest.clone()
}

/// Whether the audio thread runs (tests: it ends with the last watch).
pub fn running() -> bool {
    lock().tx.is_some()
}

fn send(command: Command) -> Result<(), String> {
    let h = lock();
    let tx = h.tx.as_ref().ok_or("nothing watches the sound")?;
    tx.send(command)
        .map_err(|_| "the audio thread ended".to_string())
}

/// Sets `flow`'s volume (0–100). Raising the output's from mute un-mutes
/// it, as Windows' flyout does.
pub fn set_volume(flow: Flow, volume: u32) -> Result<(), String> {
    send(Command::Volume(flow, volume.min(100)))
}

/// Moves `flow`'s volume by `delta` (the wheel).
pub fn step(flow: Flow, delta: i32) -> Result<(), String> {
    send(Command::Step(flow, delta.clamp(-100, 100)))
}

/// Moves the volume of the device `id` by `delta`, the default one or not.
pub fn step_device(id: &str, delta: i32) -> Result<(), String> {
    send(Command::StepOf(id.to_string(), delta.clamp(-100, 100)))
}

/// Mutes or un-mutes `flow`'s default device (`None`: turns it over). An
/// input muted here is muted at the device: Windows itself then records
/// silence, in every app.
pub fn set_mute(flow: Flow, muted: Option<bool>) -> Result<(), String> {
    send(Command::Mute(flow, muted))
}

fn start(h: &mut Hub) {
    let (tx, rx) = mpsc::channel();
    let thread_tx = tx.clone();
    let started = std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || win::run(&rx, &thread_tx));
    if started.is_ok() {
        h.tx = Some(tx);
    }
}

fn publish(state: State) {
    let watchers: Vec<OnState> = {
        let mut h = lock();
        // Read as the last watch went: the next one starts afresh.
        if h.latest == state || h.tx.is_none() {
            return;
        }
        h.latest = state.clone();
        h.on_state.iter().map(|(_, f)| Arc::clone(f)).collect()
    };
    for f in watchers {
        f(&state);
    }
}

fn publish_apps(apps: Vec<AppAudio>) {
    let watchers: Vec<OnApps> = {
        let mut h = lock();
        if h.apps == apps || h.on_apps.is_empty() {
            return;
        }
        h.apps = apps.clone();
        h.on_apps.iter().map(|(_, f)| Arc::clone(f)).collect()
    };
    for f in watchers {
        f(&apps);
    }
}

#[cfg(windows)]
mod win {
    use std::sync::mpsc::{Receiver, Sender};

    use windows::core::{implement, Interface, Ref, BOOL, GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eCapture, eConsole, eRender, AudioSessionDisconnectReason, AudioSessionState,
        AudioSessionStateActive, AudioSessionStateExpired, EDataFlow, ERole, IAudioSessionControl,
        IAudioSessionControl2, IAudioSessionEvents, IAudioSessionEvents_Impl,
        IAudioSessionManager2, IAudioSessionNotification, IAudioSessionNotification_Impl,
        IMMDevice, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
        ISimpleAudioVolume, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };

    use super::{
        group_sessions, publish, publish_apps, scalar_to_percent, stepped, AppAudio, Command,
        Device, Endpoint, Flow, RawSession, State,
    };

    /// `PKEY_Device_FriendlyName`.
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    /// Stamped on VANTA's own changes (Windows passes it to every
    /// callback; nothing reads it).
    const CONTEXT: GUID = GUID::from_u128(0x56414e54_4100_4155_4449_4f0000000001);

    fn data_flow(flow: Flow) -> EDataFlow {
        match flow {
            Flow::Output => eRender,
            Flow::Input => eCapture,
        }
    }

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeCallback {
        flow: Flow,
        tx: Sender<Command>,
    }

    impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
        fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
            // SAFETY: Windows passes a notification that lives through the
            // call; only its numbers are copied.
            if let Some(data) = unsafe { data.as_ref() } {
                let _ = self.tx.send(Command::Changed(
                    self.flow,
                    scalar_to_percent(data.fMasterVolume),
                    data.bMuted.as_bool(),
                ));
            }
            Ok(())
        }
    }

    #[implement(IMMNotificationClient)]
    struct DeviceCallback {
        tx: Sender<Command>,
    }

    impl IMMNotificationClient_Impl for DeviceCallback_Impl {
        fn OnDeviceStateChanged(
            &self,
            _id: &PCWSTR,
            _state: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::Rebind);
            Ok(())
        }
        fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::Rebind);
            Ok(())
        }
        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::Rebind);
            Ok(())
        }
        fn OnDefaultDeviceChanged(
            &self,
            _flow: EDataFlow,
            role: ERole,
            _id: &PCWSTR,
        ) -> windows::core::Result<()> {
            // Once per role; the console one is the one Windows' flyout
            // follows.
            if role == eConsole {
                let _ = self.tx.send(Command::Rebind);
            }
            Ok(())
        }
        fn OnPropertyValueChanged(
            &self,
            _id: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    #[implement(IAudioSessionNotification)]
    struct SessionCreated {
        tx: Sender<Command>,
    }

    impl IAudioSessionNotification_Impl for SessionCreated_Impl {
        fn OnSessionCreated(
            &self,
            _session: Ref<IAudioSessionControl>,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::AppsChanged);
            Ok(())
        }
    }

    #[implement(IAudioSessionEvents)]
    struct SessionEvents {
        tx: Sender<Command>,
    }

    impl IAudioSessionEvents_Impl for SessionEvents_Impl {
        fn OnDisplayNameChanged(
            &self,
            _name: &PCWSTR,
            _context: *const GUID,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn OnIconPathChanged(
            &self,
            _path: &PCWSTR,
            _context: *const GUID,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn OnSimpleVolumeChanged(
            &self,
            _volume: f32,
            _muted: BOOL,
            _context: *const GUID,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::AppsChanged);
            Ok(())
        }
        fn OnChannelVolumeChanged(
            &self,
            _count: u32,
            _volumes: *const f32,
            _changed: u32,
            _context: *const GUID,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn OnGroupingParamChanged(
            &self,
            _group: *const GUID,
            _context: *const GUID,
        ) -> windows::core::Result<()> {
            Ok(())
        }
        fn OnStateChanged(&self, _state: AudioSessionState) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::AppsChanged);
            Ok(())
        }
        fn OnSessionDisconnected(
            &self,
            _reason: AudioSessionDisconnectReason,
        ) -> windows::core::Result<()> {
            let _ = self.tx.send(Command::AppsChanged);
            Ok(())
        }
    }

    fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        // SAFETY: a string Windows allocated with CoTaskMemAlloc, read then
        // freed once.
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
            s
        }
    }

    fn device_id(device: &IMMDevice) -> String {
        // SAFETY: a live device.
        unsafe { device.GetId().map(take).unwrap_or_default() }
    }

    fn device_name(device: &IMMDevice) -> String {
        // SAFETY: a live device; the value is read and freed here.
        unsafe {
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                return String::new();
            };
            let Ok(value) = store.GetValue(&FRIENDLY_NAME) else {
                return String::new();
            };
            PropVariantToStringAlloc(&value)
                .map(take)
                .unwrap_or_default()
        }
    }

    /// `flow`'s active devices, the default one marked.
    fn devices(enumerator: &IMMDeviceEnumerator, flow: Flow, default_id: &str) -> Vec<Device> {
        let mut out = Vec::new();
        // SAFETY: COM calls on live objects of this thread's apartment.
        unsafe {
            let Ok(all) = enumerator.EnumAudioEndpoints(data_flow(flow), DEVICE_STATE_ACTIVE)
            else {
                return out;
            };
            for i in 0..all.GetCount().unwrap_or(0) {
                let Ok(device) = all.Item(i) else {
                    continue;
                };
                let id = device_id(&device);
                if id.is_empty() {
                    continue;
                }
                out.push(Device {
                    is_default: id == default_id,
                    name: device_name(&device),
                    id,
                });
            }
        }
        out
    }

    /// A default device's volume, with its callback registered.
    struct Bound {
        device: IMMDevice,
        endpoint: IAudioEndpointVolume,
        callback: IAudioEndpointVolumeCallback,
        id: String,
        name: String,
    }

    impl Drop for Bound {
        fn drop(&mut self) {
            // SAFETY: the callback registered in `bind`.
            unsafe {
                let _ = self.endpoint.UnregisterControlChangeNotify(&self.callback);
            }
        }
    }

    fn bind(enumerator: &IMMDeviceEnumerator, flow: Flow, tx: &Sender<Command>) -> Option<Bound> {
        // SAFETY: COM calls on live objects of this thread's apartment.
        unsafe {
            let device = enumerator
                .GetDefaultAudioEndpoint(data_flow(flow), eConsole)
                .ok()?;
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let callback: IAudioEndpointVolumeCallback = VolumeCallback {
                flow,
                tx: tx.clone(),
            }
            .into();
            endpoint.RegisterControlChangeNotify(&callback).ok()?;
            Some(Bound {
                endpoint,
                callback,
                id: device_id(&device),
                name: device_name(&device),
                device,
            })
        }
    }

    fn read(enumerator: &IMMDeviceEnumerator, flow: Flow, bound: Option<&Bound>) -> Endpoint {
        let Some(b) = bound else {
            return Endpoint {
                devices: devices(enumerator, flow, ""),
                ..Endpoint::default()
            };
        };
        // SAFETY: a bound endpoint of this thread.
        let (volume, muted) = unsafe {
            (
                b.endpoint
                    .GetMasterVolumeLevelScalar()
                    .map(scalar_to_percent)
                    .unwrap_or(0),
                b.endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false),
            )
        };
        Endpoint {
            available: true,
            volume,
            muted,
            id: b.id.clone(),
            name: b.name.clone(),
            devices: devices(enumerator, flow, &b.id),
        }
    }

    /// The default output's sessions, while the apps are followed.
    struct Apps {
        manager: IAudioSessionManager2,
        created: IAudioSessionNotification,
        /// Each session's control and the events registered on it.
        sessions: Vec<(IAudioSessionControl, IAudioSessionEvents)>,
    }

    impl Apps {
        fn follow(device: &IMMDevice, tx: &Sender<Command>) -> Option<Self> {
            // SAFETY: COM calls on live objects of this thread's apartment.
            unsafe {
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None).ok()?;
                let created: IAudioSessionNotification = SessionCreated { tx: tx.clone() }.into();
                manager.RegisterSessionNotification(&created).ok()?;
                let mut apps = Self {
                    manager,
                    created,
                    sessions: Vec::new(),
                };
                apps.listen(tx);
                Some(apps)
            }
        }

        /// Listens to every session there is now (Windows tells of new
        /// ones only once the sessions were listed).
        fn listen(&mut self, tx: &Sender<Command>) {
            self.forget();
            // SAFETY: COM calls on live objects of this thread's apartment.
            unsafe {
                let Ok(list) = self.manager.GetSessionEnumerator() else {
                    return;
                };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(control) = list.GetSession(i) else {
                        continue;
                    };
                    let events: IAudioSessionEvents = SessionEvents { tx: tx.clone() }.into();
                    if control.RegisterAudioSessionNotification(&events).is_ok() {
                        self.sessions.push((control, events));
                    }
                }
            }
        }

        fn forget(&mut self) {
            for (control, events) in self.sessions.drain(..) {
                // SAFETY: the events registered in `listen`.
                unsafe {
                    let _ = control.UnregisterAudioSessionNotification(&events);
                }
            }
        }
    }

    impl Drop for Apps {
        fn drop(&mut self) {
            self.forget();
            // SAFETY: the notification registered in `follow`.
            unsafe {
                let _ = self.manager.UnregisterSessionNotification(&self.created);
            }
        }
    }

    /// Every session on `device`, with its volume control.
    fn sessions(device: &IMMDevice) -> Vec<(RawSession, ISimpleAudioVolume)> {
        let own = std::process::id();
        let mut out = Vec::new();
        // SAFETY: COM calls on live objects of this thread's apartment.
        unsafe {
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                return out;
            };
            let Ok(list) = manager.GetSessionEnumerator() else {
                return out;
            };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(control) = list.GetSession(i) else {
                    continue;
                };
                let (Ok(control2), Ok(volume)) = (
                    control.cast::<IAudioSessionControl2>(),
                    control.cast::<ISimpleAudioVolume>(),
                ) else {
                    continue;
                };
                let pid = control2.GetProcessId().unwrap_or(0);
                if pid == own {
                    continue;
                }
                // S_OK says it is Windows' system sounds, S_FALSE that it
                // is not.
                let is_system = control2.IsSystemSoundsSession().0 == 0;
                let state = control.GetState().unwrap_or(AudioSessionStateExpired);
                let exe = if is_system {
                    String::new()
                } else {
                    crate::tracker::process_image(pid).unwrap_or_default()
                };
                out.push((
                    RawSession {
                        pid,
                        exe,
                        is_system,
                        active: state == AudioSessionStateActive,
                        expired: state == AudioSessionStateExpired,
                        volume: volume.GetMasterVolume().unwrap_or(1.0),
                        muted: volume.GetMute().map(|m| m.as_bool()).unwrap_or(false),
                    },
                    volume,
                ));
            }
        }
        out
    }

    fn read_apps(device: &IMMDevice) -> Vec<AppAudio> {
        let raw: Vec<RawSession> = sessions(device).into_iter().map(|(r, _)| r).collect();
        group_sessions(&raw, crate::names::display_name)
    }

    struct Worker {
        enumerator: IMMDeviceEnumerator,
        tx: Sender<Command>,
        output: Option<Bound>,
        input: Option<Bound>,
        apps: Option<Apps>,
        state: State,
    }

    impl Worker {
        fn bound(&self, flow: Flow) -> Option<&Bound> {
            match flow {
                Flow::Output => self.output.as_ref(),
                Flow::Input => self.input.as_ref(),
            }
        }

        fn rebind(&mut self) {
            self.output = None;
            self.input = None;
            self.output = bind(&self.enumerator, Flow::Output, &self.tx);
            self.input = bind(&self.enumerator, Flow::Input, &self.tx);
            if self.apps.is_some() {
                self.follow_apps(true);
            }
        }

        fn read_all(&mut self) {
            self.state = State {
                output: read(&self.enumerator, Flow::Output, self.output.as_ref()),
                input: read(&self.enumerator, Flow::Input, self.input.as_ref()),
            };
        }

        fn follow_apps(&mut self, on: bool) {
            self.apps = None;
            if !on {
                return;
            }
            if let Some(b) = self.output.as_ref() {
                self.apps = Apps::follow(&b.device, &self.tx);
                publish_apps(read_apps(&b.device));
            } else {
                publish_apps(Vec::new());
            }
        }

        fn apps_changed(&mut self) {
            let Some(device) = self.output.as_ref().map(|b| b.device.clone()) else {
                return;
            };
            if let Some(apps) = self.apps.as_mut() {
                apps.listen(&self.tx);
                publish_apps(read_apps(&device));
            }
        }

        fn apply(&mut self, command: Command) -> Result<(), String> {
            match command {
                Command::Rebind => {
                    self.rebind();
                    self.read_all();
                }
                Command::Changed(flow, volume, muted) => {
                    let e = self.state.endpoint_mut(flow);
                    e.volume = volume;
                    e.muted = muted;
                }
                Command::Volume(flow, v) => {
                    let b = self.bound(flow).ok_or("no such device")?;
                    // SAFETY: a bound endpoint of this thread.
                    unsafe {
                        b.endpoint
                            .SetMasterVolumeLevelScalar(v as f32 / 100.0, &CONTEXT)
                            .map_err(|e| e.to_string())?;
                        // Raising it from mute un-mutes it, as Windows'
                        // flyout does (a muted slider shows nothing).
                        if flow == Flow::Output
                            && v > 0
                            && b.endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false)
                        {
                            b.endpoint
                                .SetMute(false, &CONTEXT)
                                .map_err(|e| e.to_string())?;
                        }
                    }
                }
                Command::Step(flow, delta) => {
                    let b = self.bound(flow).ok_or("no such device")?;
                    // SAFETY: a bound endpoint of this thread.
                    unsafe {
                        let now = b
                            .endpoint
                            .GetMasterVolumeLevelScalar()
                            .map(scalar_to_percent)
                            .map_err(|e| e.to_string())?;
                        b.endpoint
                            .SetMasterVolumeLevelScalar(
                                stepped(now, delta) as f32 / 100.0,
                                &CONTEXT,
                            )
                            .map_err(|e| e.to_string())?;
                        if flow == Flow::Output
                            && delta > 0
                            && b.endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false)
                        {
                            b.endpoint
                                .SetMute(false, &CONTEXT)
                                .map_err(|e| e.to_string())?;
                        }
                    }
                }
                Command::StepOf(id, delta) => {
                    let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
                    // SAFETY: `wide` is a NUL-ended string that lives through
                    // the call; the objects are of this thread's apartment.
                    unsafe {
                        let device = self
                            .enumerator
                            .GetDevice(PCWSTR(wide.as_ptr()))
                            .map_err(|e| e.to_string())?;
                        let volume: IAudioEndpointVolume = device
                            .Activate(CLSCTX_ALL, None)
                            .map_err(|e| e.to_string())?;
                        let now = volume
                            .GetMasterVolumeLevelScalar()
                            .map(scalar_to_percent)
                            .map_err(|e| e.to_string())?;
                        volume
                            .SetMasterVolumeLevelScalar(
                                stepped(now, delta) as f32 / 100.0,
                                &CONTEXT,
                            )
                            .map_err(|e| e.to_string())?;
                    }
                }
                Command::Mute(flow, muted) => {
                    let b = self.bound(flow).ok_or("no such device")?;
                    // SAFETY: a bound endpoint of this thread.
                    unsafe {
                        let to = match muted {
                            Some(m) => m,
                            None => !b.endpoint.GetMute().map(|m| m.as_bool()).unwrap_or(false),
                        };
                        b.endpoint
                            .SetMute(to, &CONTEXT)
                            .map_err(|e| e.to_string())?;
                    }
                }
                Command::Apps(on) => self.follow_apps(on),
                Command::AppsChanged => self.apps_changed(),
                Command::Stop => {}
            }
            Ok(())
        }
    }

    pub(super) fn run(rx: &Receiver<Command>, tx: &Sender<Command>) {
        // SAFETY: this thread's own apartment, left at its end.
        let joined = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        // SAFETY: as above.
        let made: windows::core::Result<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
        if let Err(e) = &made {
            crate::log(&format!("audio: no sound devices: {e}"));
            // The next one who watches starts it again.
            super::lock().tx = None;
        }
        if let Ok(enumerator) = made {
            let devices: IMMNotificationClient = DeviceCallback { tx: tx.clone() }.into();
            // SAFETY: registered here, taken back below.
            unsafe {
                let _ = enumerator.RegisterEndpointNotificationCallback(&devices);
            }
            let mut w = Worker {
                enumerator,
                tx: tx.clone(),
                output: None,
                input: None,
                apps: None,
                state: State::default(),
            };
            w.rebind();
            w.read_all();
            publish(w.state.clone());
            while let Ok(command) = rx.recv() {
                if matches!(command, Command::Stop) {
                    break;
                }
                let apps = matches!(command, Command::Apps(_) | Command::AppsChanged);
                if w.apply(command).is_ok() && !apps {
                    publish(w.state.clone());
                }
            }
            w.apps = None;
            w.output = None;
            w.input = None;
            // SAFETY: the callback registered above.
            unsafe {
                let _ = w
                    .enumerator
                    .UnregisterEndpointNotificationCallback(&devices);
            }
        }
        if joined {
            // SAFETY: the apartment joined above, every object dropped.
            unsafe { CoUninitialize() };
        }
    }

    /// A worker on the calling thread (tests).
    #[cfg(test)]
    pub(super) fn worker() -> Option<(TestWorker, Receiver<Command>)> {
        // SAFETY: the test's own thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: as above.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Worker {
            enumerator,
            tx,
            output: None,
            input: None,
            apps: None,
            state: State::default(),
        };
        w.rebind();
        w.read_all();
        Some((TestWorker(w), rx))
    }

    #[cfg(test)]
    pub(super) struct TestWorker(Worker);

    #[cfg(test)]
    impl TestWorker {
        pub fn state(&mut self) -> State {
            self.0.read_all();
            self.0.state.clone()
        }

        pub fn apply(&mut self, command: Command) -> Result<(), String> {
            self.0.apply(command)
        }

        pub fn apps(&self) -> Vec<AppAudio> {
            self.0
                .output
                .as_ref()
                .map(|b| read_apps(&b.device))
                .unwrap_or_default()
        }
    }
}

#[cfg(not(windows))]
mod win {
    use super::Command;
    use std::sync::mpsc::{Receiver, Sender};

    pub(super) fn run(_: &Receiver<Command>, _: &Sender<Command>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_are_windows_flyout_s() {
        assert_eq!(scalar_to_percent(0.0), 0);
        assert_eq!(scalar_to_percent(0.355), 36);
        assert_eq!(scalar_to_percent(1.0), 100);
        assert_eq!(scalar_to_percent(1.7), 100);
        assert_eq!(scalar_to_percent(-0.2), 0);
    }

    #[test]
    fn wheel_steps_stay_within_the_range() {
        assert_eq!(stepped(50, 2), 52);
        assert_eq!(stepped(50, -4), 46);
        assert_eq!(stepped(99, 4), 100);
        assert_eq!(stepped(1, -2), 0);
        assert_eq!(stepped(0, -100), 0);
    }

    fn raw(pid: u32, exe: &str, active: bool, volume: f32, muted: bool) -> RawSession {
        RawSession {
            pid,
            exe: exe.into(),
            is_system: false,
            active,
            expired: false,
            volume,
            muted,
        }
    }

    #[test]
    fn sessions_are_grouped_by_program_and_expired_ones_left_out() {
        let chrome = r"C:\Program Files\Google\Chrome\chrome.exe";
        let sessions = vec![
            raw(10, chrome, false, 0.5, true),
            raw(11, &chrome.to_uppercase(), true, 0.8, false),
            raw(20, r"C:\Apps\Discord.exe", false, 1.0, false),
            RawSession {
                expired: true,
                ..raw(30, r"C:\Apps\Old.exe", false, 1.0, false)
            },
            RawSession {
                is_system: true,
                ..raw(0, "", false, 0.36, false)
            },
        ];
        let groups = group_sessions(&sessions, |exe| {
            if exe.contains("chrome") {
                "Google Chrome".into()
            } else {
                "Discord".into()
            }
        });
        assert_eq!(groups.len(), 3, "{groups:#?}");
        // Windows' system sounds first, then the apps playing.
        assert!(groups[0].is_system && groups[0].name.is_empty() && groups[0].volume == 36);
        let g = &groups[1];
        assert_eq!(
            (
                g.name.as_str(),
                g.pid,
                g.pids.clone(),
                g.active,
                g.volume,
                g.muted
            ),
            ("Google Chrome", 10, vec![10, 11], true, 80, false)
        );
        assert_eq!(groups[2].name, "Discord");
        assert!(!groups.iter().any(|g| g.pids.contains(&30)));
    }

    /// While a replay is kept, Windows' sound engine and the recorder have a
    /// session that plays: neither is an app to turn down.
    #[test]
    fn what_only_listens_is_no_app_in_the_mixer() {
        let sessions = vec![
            raw(10, r"C:\Windows\System32\audiodg.exe", true, 1.0, false),
            raw(
                11,
                r"C:\Program Files\VANTA\VANTA-Capture.exe",
                true,
                1.0,
                false,
            ),
            raw(12, r"C:\Games\audiodg.exe.d\game.exe", true, 1.0, false),
        ];
        let groups = group_sessions(&sessions, str::to_owned);
        let pids: Vec<u32> = groups.iter().map(|g| g.pid).collect();
        assert_eq!(pids, [12]);
    }

    /// This computer's default output and input: their volume and mute
    /// written back as they are (nothing heard changes), read again the
    /// same.
    #[cfg(windows)]
    #[test]
    fn the_default_devices_take_their_own_volume_back() {
        let Some((mut w, _rx)) = win::worker() else {
            return;
        };
        let before = w.state();
        for flow in [Flow::Output, Flow::Input] {
            let e = before.endpoint(flow).clone();
            if !e.available {
                continue;
            }
            assert!(e.volume <= 100 && !e.id.is_empty());
            assert!(
                e.devices.iter().any(|d| d.is_default && d.id == e.id),
                "{flow:?}: the default is listed"
            );
            w.apply(Command::Volume(flow, e.volume)).expect("volume");
            w.apply(Command::Mute(flow, Some(e.muted))).expect("mute");
            w.apply(Command::Step(flow, 0)).expect("a step of nothing");
            w.apply(Command::StepOf(e.id.clone(), 0))
                .expect("the same by its name");
            let after = w.state();
            let a = after.endpoint(flow);
            assert_eq!(
                (a.id.as_str(), a.volume, a.muted),
                (e.id.as_str(), e.volume, e.muted)
            );
        }
    }

    /// This computer's apps playing: each has a name.
    #[cfg(windows)]
    #[test]
    fn each_app_playing_has_a_name() {
        let Some((w, _rx)) = win::worker() else {
            return;
        };
        for app in w.apps() {
            assert!(app.is_system || !app.name.is_empty());
        }
    }

    /// The thread starts with the first watch, tells it the sound, and
    /// ends with the last one.
    #[cfg(windows)]
    #[test]
    fn the_thread_lives_while_someone_watches() {
        // A PC without a sound device has nothing to say.
        let silent = win::worker().is_none_or(|(mut w, _rx)| w.state() == State::default());
        let (tx, rx) = mpsc::channel();
        let watch = super::watch(move |s: &State| {
            let _ = tx.send(s.clone());
        });
        assert!(running());
        let first = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert!(first.is_ok() || silent, "the state came");
        drop(watch);
        assert!(!running());
    }
}
