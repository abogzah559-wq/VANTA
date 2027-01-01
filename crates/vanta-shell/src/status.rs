//! What the bar's system area shows (`04` S1.6): the network, the output
//! volume, the battery, the input language, and the buttons the user has
//! turned on for Windows' taskbar. A port of the parts of Muelle 0.1.34's
//! `crates/muelle-shell/src/status.rs`, `system.rs` and `keyboard.rs` (MIT)
//! the bar uses; Muelle's privacy icons, its audio container, its layout
//! menu and its Alt+Tab reading are not ported.
//!
//! Nothing here polls. Windows reports network and volume changes through
//! callbacks on its own threads and settings changes through the registry;
//! they only post `message` to the bar's window, which then reads the new
//! state on its UI thread.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::core::{implement, Result, HSTRING, PCWSTR};
use windows::Networking::Connectivity::{
    NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, PostMessageW,
    GUITHREADINFO,
};

use crate::watch::RegistryWatch;

fn notify(window: isize, message: u32) {
    // SAFETY: Only posts a message; a window that no longer exists ignores it.
    unsafe {
        let _ = PostMessageW(Some(HWND(window as *mut _)), message, WPARAM(0), LPARAM(0));
    }
}

/* ---------------------------------------------------------------- Network */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Offline,
    /// Offline because airplane mode is on. Turning Wi-Fi back on while in
    /// airplane mode connects as usual, and that connection is shown instead.
    Airplane,
    Ethernet,
    /// Signal strength from 1 to 4 bars, and whether connected to internet.
    Wifi {
        bars: u8,
        has_internet: bool,
    },
}

/// The connection Windows uses to reach the internet.
#[must_use]
pub fn network() -> Network {
    let offline = || {
        if airplane_mode() {
            Network::Airplane
        } else {
            Network::Offline
        }
    };
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return offline();
    };
    let level = profile
        .GetNetworkConnectivityLevel()
        .unwrap_or(NetworkConnectivityLevel::None);
    if level == NetworkConnectivityLevel::None {
        return offline();
    }
    let has_internet = level == NetworkConnectivityLevel::InternetAccess;
    if profile.IsWlanConnectionProfile().unwrap_or(false) {
        // Windows reports 0 to 5 bars; the glyphs have 4 steps.
        let reported = profile
            .GetSignalBars()
            .and_then(|bars| bars.Value())
            .unwrap_or(5);
        Network::Wifi {
            bars: wifi_bars(reported),
            has_internet,
        }
    } else {
        Network::Ethernet
    }
}

/// Windows' 0 to 5 bars in the glyphs' 1 to 4 steps.
fn wifi_bars(reported: u8) -> u8 {
    (u32::from(reported.min(5)) * 4).div_ceil(5).max(1) as u8
}

/// Posts `message` to `window` whenever the network changes.
pub struct NetworkWatch {
    token: i64,
}

impl NetworkWatch {
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        let handler = NetworkStatusChangedEventHandler::new(move |_| {
            notify(window, message);
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&handler)
            .ok()
            .map(|token| Self { token })
    }
}

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.token);
    }
}

/// Where Windows' radio management service records airplane mode, the same
/// on Windows 10 and 11. The key's default value is 1 while it is on. Any
/// user may read and watch it; a missing key reads as off.
const RADIO_STATE: PCWSTR =
    windows::core::w!(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState");

fn airplane_mode() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: Reads one DWORD into a local buffer of the given size.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            RADIO_STATE,
            PCWSTR::null(),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_ok() && value == 1
}

/// Posts `message` when airplane mode is turned on or off. Turning it on
/// while already offline changes no connection, so the network watch alone
/// would miss it.
#[must_use]
pub fn watch_airplane_mode(hwnd: isize, message: u32) -> Option<RegistryWatch> {
    RegistryWatch::new_in(HKEY_LOCAL_MACHINE, RADIO_STATE, false, hwnd, message)
}

/* ----------------------------------------------------------------- Volume */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Volume {
    pub muted: bool,
    /// 0 (silent) to 3 (loud): the steps the speaker glyph has.
    pub level: u8,
    /// Precise endpoint reading.
    pub percent: u8,
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeChanged {
    window: isize,
    message: u32,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeChanged_Impl {
    fn OnNotify(&self, _data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        notify(self.window, self.message);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceChanged {
    window: isize,
    message: u32,
}

impl IMMNotificationClient_Impl for DeviceChanged_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            notify(self.window, self.message);
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// The default speakers' volume, followed across device changes.
pub struct AudioWatch {
    enumerator: IMMDeviceEnumerator,
    devices: IMMNotificationClient,
    /// Current default device, its volume control and our callback on it.
    endpoint: Option<(String, IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
    window: isize,
    message: u32,
}

impl AudioWatch {
    /// Must be created on a thread with COM initialized (the UI thread).
    #[must_use]
    pub fn new(window: isize, message: u32) -> Option<Self> {
        // SAFETY: COM is initialized on this thread; the enumerator and the
        // registered client are released in `Drop`.
        let (enumerator, devices) = unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let devices: IMMNotificationClient = DeviceChanged { window, message }.into();
            enumerator
                .RegisterEndpointNotificationCallback(&devices)
                .ok()?;
            (enumerator, devices)
        };
        Some(Self {
            enumerator,
            devices,
            endpoint: None,
            window,
            message,
        })
    }

    /// Current volume of the default speakers, or `None` without any.
    pub fn volume(&mut self) -> Option<Volume> {
        self.follow_default();
        self.read().or_else(|| {
            // Its control is dead though the device is still the default
            // one (the audio service started again, or it was pulled out and
            // put back): bound once more.
            self.unbind();
            self.follow_default();
            self.read()
        })
    }

    fn read(&self) -> Option<Volume> {
        let (_, endpoint, _) = self.endpoint.as_ref()?;
        // SAFETY: Plain queries on a live COM object.
        let (level, muted) = unsafe {
            (
                endpoint.GetMasterVolumeLevelScalar().ok()?,
                endpoint.GetMute().ok()?.as_bool(),
            )
        };
        Some(volume_of(level, muted))
    }

    /// Moves the volume callback to the default device if it changed.
    fn follow_default(&mut self) {
        // SAFETY: COM calls on live objects; the id string is freed with
        // CoTaskMemFree as the API requires.
        unsafe {
            let Ok(device) = self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
                self.unbind();
                return;
            };
            let Ok(raw) = device.GetId() else {
                return;
            };
            let id = raw.to_string().unwrap_or_default();
            CoTaskMemFree(Some(raw.0.cast()));
            if self
                .endpoint
                .as_ref()
                .is_some_and(|(current, ..)| *current == id)
            {
                return;
            }
            self.unbind();
            let Ok(endpoint) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else {
                return;
            };
            let callback: IAudioEndpointVolumeCallback = VolumeChanged {
                window: self.window,
                message: self.message,
            }
            .into();
            if endpoint.RegisterControlChangeNotify(&callback).is_ok() {
                self.endpoint = Some((id, endpoint, callback));
            }
        }
    }

    fn unbind(&mut self) {
        if let Some((_, endpoint, callback)) = self.endpoint.take() {
            // SAFETY: Unregisters the callback registered on this endpoint.
            unsafe {
                let _ = endpoint.UnregisterControlChangeNotify(&callback);
            }
        }
    }
}

impl Drop for AudioWatch {
    fn drop(&mut self) {
        self.unbind();
        // SAFETY: Unregisters the client registered in `new`.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.devices);
        }
    }
}

/// A scalar level (0 to 1) and the mute in the glyph's steps.
fn volume_of(level: f32, muted: bool) -> Volume {
    let percent = (level.clamp(0.0, 1.0) * 100.0).round() as u8;
    let level = match level {
        l if l < 0.01 => 0,
        l if l < 0.34 => 1,
        l if l < 0.67 => 2,
        _ => 3,
    };
    Volume {
        muted,
        level,
        percent,
    }
}

/* ---------------------------------------------------------------- Battery */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    /// 0..=100.
    pub percent: u8,
    pub charging: bool,
}

/// Battery state, or `None` on a computer without a battery. Windows sends
/// its top-level windows `WM_POWERBROADCAST` when it changes.
#[must_use]
pub fn battery() -> Option<Battery> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: `status` is a valid structure the call fills in.
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    battery_of(
        status.BatteryFlag,
        status.BatteryLifePercent,
        status.ACLineStatus,
    )
}

fn battery_of(flag: u8, percent: u8, line: u8) -> Option<Battery> {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    (flag & NO_BATTERY == 0 && flag != UNKNOWN && percent <= 100).then_some(Battery {
        percent,
        charging: line == 1,
    })
}

/* ------------------------------------------------------- Taskbar buttons */

/// The optional buttons the user has turned on in Windows Settings →
/// Personalization → Taskbar, so the bar offers the same ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TaskbarButtons {
    pub search: bool,
    pub task_view: bool,
    pub widgets: bool,
}

const ADVANCED: PCWSTR =
    windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
const SEARCH: PCWSTR = windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Search");
/// The policy that turns Windows' Widgets off for the whole computer.
const WIDGETS_POLICY: PCWSTR = windows::core::w!(r"SOFTWARE\Policies\Microsoft\Dsh");

fn search_shown(mode: Option<u32>) -> bool {
    // SearchboxTaskbarMode: 0 hidden, 1 an icon, 2 a box, 3 an icon and a
    // label. The bar shows its icon for each of the three.
    mode.unwrap_or(1) != 0
}

fn dword(key: PCWSTR, value: &str) -> Option<u32> {
    dword_in(HKEY_CURRENT_USER, key, value)
}

fn dword_in(root: HKEY, key: PCWSTR, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` and `size` live for the call and match the requested type.
    unsafe {
        RegGetValueW(
            root,
            key,
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(data)
}

/// Whether Windows has Widgets (`None` on Windows 10, whose value is never
/// written, so it would read as shown, and whose Win+W opens Windows Ink),
/// and whether the policy that turns them off for the whole computer lets
/// them be: it takes the taskbar's button away and greys its switch out in
/// Windows' settings.
#[must_use]
pub fn widgets_allowed() -> Option<bool> {
    is_windows_11()
        .then(|| dword_in(HKEY_LOCAL_MACHINE, WIDGETS_POLICY, "AllowNewsAndInterests") != Some(0))
}

/// Read at startup and when Windows reports a preference change. A value
/// Windows has never written means the button is at its default, shown.
#[must_use]
pub fn taskbar_buttons() -> TaskbarButtons {
    TaskbarButtons {
        search: search_shown(dword(SEARCH, "SearchboxTaskbarMode")),
        task_view: dword(ADVANCED, "ShowTaskViewButton").unwrap_or(1) != 0,
        widgets: widgets_allowed() == Some(true) && dword(ADVANCED, "TaskbarDa").unwrap_or(1) != 0,
    }
}

/// Windows 10 has no native percentage visibility setting: show the
/// percentage automatically. Windows 11 follows its own setting, with
/// missing/unreadable meaning off.
#[must_use]
pub fn battery_percentage_enabled() -> bool {
    battery_percentage_for(is_windows_11(), || {
        dword(ADVANCED, "IsBatteryPercentageEnabled")
    })
}

fn battery_percentage_for(windows_11: bool, read: impl FnOnce() -> Option<u32>) -> bool {
    !windows_11 || read().is_some_and(|value| value != 0)
}

/// Reports changes to the user's taskbar preferences, including the battery
/// percentage. Uses registry notifications rather than a polling timer.
#[must_use]
pub fn watch_taskbar_settings(hwnd: isize, message: u32) -> Option<RegistryWatch> {
    RegistryWatch::new(ADVANCED, false, hwnd, message)
}

/// Search visibility lives outside Explorer's Advanced key.
#[must_use]
pub fn watch_search_settings(hwnd: isize, message: u32) -> Option<RegistryWatch> {
    RegistryWatch::new(SEARCH, false, hwnd, message)
}

/// `true` on Windows 11 (build 22000 or later), `false` on Windows 10.
/// Read once: the version does not change while VANTA runs.
#[must_use]
pub fn is_windows_11() -> bool {
    static WINDOWS_11: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WINDOWS_11.get_or_init(|| windows_build().is_none_or(|build| build >= 22000))
}

/// The Windows build number, e.g. 26100. Windows reports "10.0" for both
/// Windows 10 and 11; only the build tells them apart.
fn windows_build() -> Option<u32> {
    let mut buffer = [0u16; 16];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `buffer` and `size` describe a valid buffer for the string.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows::core::w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            windows::core::w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let len = buffer
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len]).parse().ok()
}

/* --------------------------------------------------------- Input language */

/// The last window in front that was not the taskbar or VANTA itself.
static LAST_TYPING: AtomicIsize = AtomicIsize::new(0);

/// Whether `window` is the taskbar's or VANTA's: they take the foreground
/// for a click but are not where the user types.
fn is_shell_window(window: HWND) -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    let mut process = 0;
    // SAFETY: A read-only query.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    // SAFETY: No arguments.
    if process == unsafe { GetCurrentProcessId() } {
        return true;
    }
    matches!(
        crate::tracker::class_name(window).as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow"
    )
}

/// The taskbar and VANTA's own windows stand for the last window the user
/// typed in, while it still exists: reading their layout would flip the
/// indicator on every click. So does no window at all, as while Windows
/// asks for permission: nothing says afterwards that it is over.
fn typing_window(front: HWND) -> HWND {
    if !front.is_invalid() && !is_shell_window(front) {
        LAST_TYPING.store(front.0 as isize, Ordering::Relaxed);
        return front;
    }
    let last = HWND(LAST_TYPING.load(Ordering::Relaxed) as *mut _);
    // SAFETY: Read-only validity check of a stored handle.
    if !last.is_invalid() && unsafe { IsWindow(Some(last)) }.as_bool() {
        last
    } else {
        front
    }
}

/// Where the user types: its window, its focus and their keyboard layout.
#[derive(Clone, Copy)]
struct Typing {
    target: isize,
    thread: u32,
    layout: isize,
}

impl Typing {
    fn current() -> Option<Self> {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
        // SAFETY: Read-only queries. A missing focus window falls back to the
        // foreground window.
        unsafe {
            let window = typing_window(GetForegroundWindow());
            if window.is_invalid() {
                return None;
            }
            let thread = GetWindowThreadProcessId(window, None);
            if thread == 0 {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let target =
                if GetGUIThreadInfo(thread, &mut info).is_ok() && !info.hwndFocus.is_invalid() {
                    info.hwndFocus
                } else {
                    window
                };
            let thread = GetWindowThreadProcessId(target, None);
            if thread == 0 {
                return None;
            }
            Some(Self {
                target: target.0 as isize,
                thread,
                layout: GetKeyboardLayout(thread).0 as isize,
            })
        }
    }

    fn ime_window(self) -> Option<HWND> {
        use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
        let target = HWND(self.target as *mut _);
        // SAFETY: Read-only lookup of the target thread's default IME window.
        unsafe {
            if !IsWindow(Some(target)).as_bool()
                || GetWindowThreadProcessId(target, None) != self.thread
            {
                return None;
            }
            let ime = ImmGetDefaultIMEWnd(target);
            (!ime.is_invalid()).then_some(ime)
        }
    }

    fn ime_control(ime: HWND, command: usize) -> Option<usize> {
        use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG};
        let mut result = 0usize;
        // SAFETY: A bounded, abortable send to the IME window; no pointers
        // cross the process boundary.
        let sent = unsafe {
            SendMessageTimeoutW(
                ime,
                WM_IME_CONTROL,
                WPARAM(command),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                IME_TIMEOUT_MS,
                Some(&mut result),
            )
        };
        (sent.0 != 0).then_some(result)
    }

    /// `None` when the layout has no IME or the target does not answer.
    fn ime_mode(self) -> Option<ImeMode> {
        ime_glyph(self.layout, ImeMode::Direct)?;
        let ime = self.ime_window()?;
        let open = Self::ime_control(ime, IMC_GETOPENSTATUS)? != 0;
        let conversion = Self::ime_control(ime, IMC_GETCONVERSIONMODE)? as u32;
        Some(ime_mode_from(open, conversion))
    }
}

/// Input mode of the IME on the typing window: direct (Latin) input in half
/// or full width, native script, or Japanese katakana in full or half width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImeMode {
    Direct,
    WideDirect,
    Native,
    Katakana,
    HalfKatakana,
}

// IMM conversion-mode bits and WM_IME_CONTROL subcommands (imm.h).
const IME_CMODE_NATIVE: u32 = 0x1;
const IME_CMODE_KATAKANA: u32 = 0x2;
const IME_CMODE_FULLSHAPE: u32 = 0x8;
const IMC_GETCONVERSIONMODE: usize = 0x1;
const IMC_GETOPENSTATUS: usize = 0x5;
const WM_IME_CONTROL: u32 = 0x283;
/// The IME window lives in the target's thread; a hung target must not
/// stall the bar.
const IME_TIMEOUT_MS: u32 = 100;

const LANG_CHINESE: u16 = 0x04;
const LANG_JAPANESE: u16 = 0x11;
const LANG_KOREAN: u16 = 0x12;

fn ime_mode_from(open: bool, conversion: u32) -> ImeMode {
    let wide = conversion & IME_CMODE_FULLSHAPE != 0;
    if !open {
        ImeMode::Direct
    } else if conversion & IME_CMODE_NATIVE == 0 {
        if wide {
            ImeMode::WideDirect
        } else {
            ImeMode::Direct
        }
    } else if conversion & IME_CMODE_KATAKANA == 0 {
        ImeMode::Native
    } else if wide {
        ImeMode::Katakana
    } else {
        ImeMode::HalfKatakana
    }
}

/// Short mode label for languages whose IME has a direct/native toggle.
/// Other languages have no IME mode to show.
fn ime_glyph(layout: isize, mode: ImeMode) -> Option<&'static str> {
    let primary = (layout as u32 & 0x3FF) as u16;
    Some(match (primary, mode) {
        (LANG_KOREAN | LANG_JAPANESE | LANG_CHINESE, ImeMode::Direct) => "A",
        (LANG_KOREAN | LANG_JAPANESE | LANG_CHINESE, ImeMode::WideDirect) => "\u{FF21}",
        (LANG_KOREAN, _) => "\u{D55C}",
        (LANG_JAPANESE, ImeMode::Native) => "\u{3042}",
        (LANG_JAPANESE, ImeMode::Katakana) => "\u{30AB}",
        (LANG_JAPANESE, ImeMode::HalfKatakana) => "\u{FF76}",
        (LANG_CHINESE, _) => "\u{4E2D}",
        _ => return None,
    })
}

/// The input language of the window the user types in as two capital
/// letters ("AR", "EN"), or `None` with a single language installed: the
/// Windows taskbar only shows its language indicator when there is a
/// choice. Korean, Japanese and Chinese add the IME input mode ("KO:한",
/// "JA:あ"), even as the only language: their IME has a choice of its own.
#[must_use]
pub fn input_language() -> Option<String> {
    use windows::Win32::Globalization::LCIDToLocaleName;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayoutList;
    // Each thread has its own layout: the one that matters is in front.
    let typing = Typing::current()?;
    let glyph = typing
        .ime_mode()
        .and_then(|mode| ime_glyph(typing.layout, mode));
    // SAFETY: Read-only queries; `name` is a valid buffer for the locale name.
    unsafe {
        if glyph.is_none() && GetKeyboardLayoutList(None) < 2 {
            return None;
        }
        let language = (typing.layout as usize & 0xFFFF) as u32;
        let mut name = [0u16; 85];
        let len = usize::try_from(LCIDToLocaleName(language, Some(&mut name), 0)).ok()?;
        let tag = String::from_utf16_lossy(name.get(..len.checked_sub(1)?)?);
        label(&tag, glyph)
    }
}

/// A locale name ("ar-SA") and an IME glyph as the indicator shows them.
fn label(tag: &str, glyph: Option<&str>) -> Option<String> {
    let code = tag.split('-').next()?.to_uppercase();
    match glyph {
        Some(glyph) if code.is_empty() => Some(glyph.to_owned()),
        Some(glyph) => Some(format!("{code}:{glyph}")),
        None => (!code.is_empty()).then_some(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_button_shows_unless_windows_hides_search() {
        assert!(!search_shown(Some(0)));
        assert!(search_shown(Some(1)));
        assert!(search_shown(Some(2)));
        assert!(search_shown(Some(3)));
        assert!(search_shown(None));
    }

    #[test]
    fn windows_10_shows_battery_percentage_without_reading_an_unsupported_preference() {
        assert!(battery_percentage_for(false, || {
            panic!("Windows 10 has no native percentage visibility preference")
        }));
    }

    #[test]
    fn windows_11_preserves_the_native_battery_percentage_choice_and_default() {
        for (preference, expected) in [
            (None, false),
            (Some(0), false),
            (Some(1), true),
            (Some(2), true),
        ] {
            assert_eq!(battery_percentage_for(true, || preference), expected);
        }
    }

    #[test]
    fn wifi_signal_takes_the_glyph_s_four_steps() {
        assert_eq!([0, 1, 2, 3, 4, 5, 9].map(wifi_bars), [1, 1, 2, 3, 4, 4, 4]);
    }

    #[test]
    fn volume_takes_the_glyph_s_steps() {
        assert_eq!(volume_of(0.0, false).level, 0);
        assert_eq!(volume_of(0.2, false).level, 1);
        assert_eq!(volume_of(0.5, true).level, 2);
        assert_eq!(volume_of(0.9, false).level, 3);
        assert_eq!(volume_of(0.64, false).percent, 64);
        assert!(volume_of(0.64, true).muted);
    }

    #[test]
    fn a_battery_is_read_only_when_windows_knows_it() {
        assert_eq!(
            battery_of(0, 99, 1),
            Some(Battery {
                percent: 99,
                charging: true
            })
        );
        assert_eq!(battery_of(128, 0, 1), None);
        assert_eq!(battery_of(255, 50, 0), None);
        assert_eq!(battery_of(0, 255, 0), None);
    }

    #[test]
    fn ime_mode_follows_open_status_and_conversion_bits() {
        assert_eq!(ime_mode_from(false, IME_CMODE_NATIVE), ImeMode::Direct);
        assert_eq!(ime_mode_from(true, 0), ImeMode::Direct);
        assert_eq!(ime_mode_from(true, IME_CMODE_NATIVE), ImeMode::Native);
        assert_eq!(
            ime_mode_from(true, IME_CMODE_FULLSHAPE),
            ImeMode::WideDirect
        );
        assert_eq!(
            ime_mode_from(
                true,
                IME_CMODE_NATIVE | IME_CMODE_KATAKANA | IME_CMODE_FULLSHAPE
            ),
            ImeMode::Katakana
        );
        assert_eq!(
            ime_mode_from(true, IME_CMODE_NATIVE | IME_CMODE_KATAKANA),
            ImeMode::HalfKatakana
        );
    }

    #[test]
    fn only_cjk_layouts_have_an_ime_glyph() {
        assert_eq!(ime_glyph(0x04120412, ImeMode::Native), Some("\u{D55C}"));
        assert_eq!(ime_glyph(0x04120412, ImeMode::Direct), Some("A"));
        assert_eq!(ime_glyph(0x04110411, ImeMode::Native), Some("\u{3042}"));
        assert_eq!(ime_glyph(0x04110411, ImeMode::Katakana), Some("\u{30AB}"));
        assert_eq!(
            ime_glyph(0x04110411, ImeMode::HalfKatakana),
            Some("\u{FF76}")
        );
        assert_eq!(ime_glyph(0x04110411, ImeMode::WideDirect), Some("\u{FF21}"));
        assert_eq!(ime_glyph(0x08040804, ImeMode::Native), Some("\u{4E2D}"));
        assert_eq!(ime_glyph(0x04040404, ImeMode::Direct), Some("A"));
        assert_eq!(ime_glyph(0x04090409, ImeMode::Native), None);
        assert_eq!(ime_glyph(0x0C0A0C0A, ImeMode::Direct), None);
    }

    #[test]
    fn the_indicator_shows_the_language_s_code_and_its_ime_mode() {
        assert_eq!(label("ar-SA", None).as_deref(), Some("AR"));
        assert_eq!(label("en-US", None).as_deref(), Some("EN"));
        assert_eq!(
            label("ja-JP", Some("\u{3042}")).as_deref(),
            Some("JA:\u{3042}")
        );
        assert_eq!(label("", None), None);
    }

    /// The indicator went away with Windows' prompt for permission, and
    /// stayed away until another app came in front.
    #[test]
    fn no_window_in_front_stands_for_the_last_one() {
        use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
        // SAFETY: No arguments.
        let last = unsafe { GetDesktopWindow() };
        assert_eq!(typing_window(last), last);
        assert_eq!(typing_window(HWND::default()), last);
    }

    #[test]
    fn this_computer_s_status_is_readable() {
        // Whatever it is, reading it neither fails nor blocks.
        let _ = network();
        let _ = battery();
        let _ = taskbar_buttons();
        let _ = battery_percentage_enabled();
        let _ = input_language();
    }
}
