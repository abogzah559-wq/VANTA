//! Wi-Fi and Bluetooth, on and off: Windows' own radio switches, the same
//! ones its quick settings flip. Asked when the panel shows them and when
//! one is clicked; nothing is watched.
//!
//! Windows answers these questions in its own time, so they are asked on a
//! short-lived thread and the panel shows the answer when it is in.

use crate::lock_ext::LockSafe;
use std::sync::Mutex;

/// A radio the panel has a switch for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    WiFi,
    Bluetooth,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::WiFi => "Wi-Fi",
            Kind::Bluetooth => "Bluetooth",
        }
    }
}

/// What is known of the radios: `None` where this PC has none of the kind
/// (or Windows won't let it be switched).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Radios {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// Asked at least once.
    pub known: bool,
}

impl Radios {
    pub fn of(&self, kind: Kind) -> Option<bool> {
        match kind {
            Kind::WiFi => self.wifi,
            Kind::Bluetooth => self.bluetooth,
        }
    }

    /// Whether there is one to switch; yes until Windows was asked.
    pub fn any(&self) -> bool {
        !self.known || self.wifi.is_some() || self.bluetooth.is_some()
    }

    /// With one radio taken as switched (shown at once, before Windows
    /// has answered).
    pub fn with(mut self, kind: Kind, on: bool) -> Self {
        match kind {
            Kind::WiFi => self.wifi = self.wifi.map(|_| on),
            Kind::Bluetooth => self.bluetooth = self.bluetooth.map(|_| on),
        }
        self
    }
}

static NOW: Mutex<Radios> = Mutex::new(Radios {
    wifi: None,
    bluetooth: None,
    known: false,
});

/// What [`read`] answers in a test, whatever this PC has.
static PRETENDED: Mutex<Option<Radios>> = Mutex::new(None);

/// From now on the PC has these radios, until `None` (tests).
#[doc(hidden)]
pub fn pretend(has: Option<Radios>) {
    *PRETENDED.lock_safe() = has;
}

/// What was last heard.
pub fn last() -> Radios {
    *NOW.lock_safe()
}

/// Asks Windows again; `then` is called when the answer is in.
pub fn refresh(then: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("radios".into())
        .spawn(move || {
            let read = read();
            *NOW.lock_safe() = read;
            then();
        });
}

/// Switches a radio; the panel shows it switched at once, and what Windows
/// then says is the truth.
pub fn switch(kind: Kind, on: bool, then: impl FnOnce() + Send + 'static) {
    {
        let mut now = NOW.lock_safe();
        *now = now.with(kind, on);
    }
    let _ = std::thread::Builder::new()
        .name("radios".into())
        .spawn(move || {
            #[cfg(windows)]
            let _ = win::set(kind, on);
            let read = read();
            *NOW.lock_safe() = read;
            then();
        });
}

pub(crate) fn read() -> Radios {
    if let Some(has) = *PRETENDED.lock_safe() {
        return has;
    }
    #[cfg(windows)]
    {
        win::read().unwrap_or(Radios {
            known: true,
            ..Radios::default()
        })
    }
    #[cfg(not(windows))]
    Radios {
        known: true,
        ..Radios::default()
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use super::{Kind, Radios};
    use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};

    fn radios() -> windows::core::Result<Vec<Radio>> {
        let all = Radio::GetRadiosAsync()?.join()?;
        Ok(all.into_iter().collect())
    }

    fn kind_of(radio: &Radio) -> Option<Kind> {
        match radio.Kind().ok()? {
            RadioKind::WiFi => Some(Kind::WiFi),
            RadioKind::Bluetooth => Some(Kind::Bluetooth),
            _ => None,
        }
    }

    pub fn read() -> windows::core::Result<Radios> {
        let mut out = Radios {
            known: true,
            ..Radios::default()
        };
        for radio in radios()? {
            let on = match radio.State()? {
                RadioState::On => true,
                RadioState::Off => false,
                // Switched off by hardware or policy: not ours to flip.
                _ => continue,
            };
            match kind_of(&radio) {
                // Any radio of the kind on counts as on.
                Some(Kind::WiFi) => out.wifi = Some(out.wifi.unwrap_or(false) || on),
                Some(Kind::Bluetooth) => {
                    out.bluetooth = Some(out.bluetooth.unwrap_or(false) || on);
                }
                None => {}
            }
        }
        Ok(out)
    }

    pub fn set(kind: Kind, on: bool) -> windows::core::Result<()> {
        if Radio::RequestAccessAsync()?.join()? != RadioAccessStatus::Allowed {
            return Ok(());
        }
        let state = if on { RadioState::On } else { RadioState::Off };
        for radio in radios()? {
            if kind_of(&radio) == Some(kind) {
                let _ = radio.SetStateAsync(state)?.join()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_switch_shows_at_once_only_where_there_is_a_radio() {
        let r = Radios {
            wifi: Some(true),
            bluetooth: None,
            known: true,
        };
        assert_eq!(r.with(Kind::WiFi, false).of(Kind::WiFi), Some(false));
        // No Bluetooth on this PC: switching it shows nothing.
        assert_eq!(r.with(Kind::Bluetooth, true).of(Kind::Bluetooth), None);
        assert!(!Radios::default().known);
    }
}
