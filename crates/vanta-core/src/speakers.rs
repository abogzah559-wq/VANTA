//! The speakers' volume, moved by a step (the wheel over the taskbar): Core
//! Audio's `IAudioEndpointVolume` on the device Windows plays through.
#![allow(unsafe_code)] // A thin COM shim, each call noted below.

/// Moves the speakers' volume by `step` (−1…1), unmuting on the way up.
pub fn nudge_speakers(step: f32) {
    win::nudge_speakers(step);
}

#[cfg(windows)]
mod win {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };

    /// Runs `f` with Windows' audio device enumerator, setting COM up on
    /// this thread for the call if it isn't already (the same shape as
    /// `desktop_background::win::with_wallpaper`). COM interfaces from the
    /// windows crate release themselves when dropped; every one made inside
    /// is gone before CoUninitialize.
    fn with_enumerator<T>(f: impl FnOnce(&IMMDeviceEnumerator) -> T) -> Result<T, String> {
        // SAFETY: no reserved argument; balanced below on this thread.
        let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // SAFETY: the CLSID and the interface match (MMDeviceEnumerator).
        let created = unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        };
        let out = match created {
            Ok(enumerator) => {
                let r = f(&enumerator);
                // Released here, before CoUninitialize below.
                drop(enumerator);
                Ok(r)
            }
            Err(e) => Err(format!("no audio device enumerator (0x{:08x})", e.code().0)),
        };
        // S_OK / S_FALSE: this call initialized (or re-counted) COM.
        if init.is_ok() {
            // SAFETY: balances the successful CoInitializeEx above on this
            // thread; every COM interface made inside has been dropped.
            unsafe { CoUninitialize() };
        }
        out
    }

    /// Runs `f` with the volume of the device Windows plays through.
    fn with_volume<T>(f: impl FnOnce(&IAudioEndpointVolume) -> Option<T>) -> Option<T> {
        with_enumerator(|enumerator| {
            // SAFETY: `enumerator` is live for the closure.
            let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }.ok()?;
            // SAFETY: `device` is a live endpoint.
            let volume =
                unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok()?;
            f(&volume)
        })
        .ok()
        .flatten()
    }

    pub fn nudge_speakers(step: f32) {
        let _ = with_volume(|volume| {
            // SAFETY: `volume` is live; the level is kept within 0–1; a
            // null event-context GUID is allowed.
            unsafe {
                let level = volume.GetMasterVolumeLevelScalar().ok()?;
                let next = (level + step).clamp(0.0, 1.0);
                let _ = volume.SetMasterVolumeLevelScalar(next, std::ptr::null());
                if step > 0.0 {
                    let _ = volume.SetMute(false, std::ptr::null());
                }
            }
            Some(())
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn now() -> Option<(f32, bool)> {
            // SAFETY: plain reads of a live volume.
            with_volume(|v| unsafe {
                Some((
                    v.GetMasterVolumeLevelScalar().ok()?,
                    v.GetMute().ok()?.as_bool(),
                ))
            })
        }

        #[test]
        #[ignore = "moves this computer's volume by 2 % and back; run by hand"]
        fn native_a_nudge_moves_the_volume_by_its_step() {
            let Some((was, muted)) = now() else {
                println!("no speakers here");
                return;
            };
            let step = if was > 0.5 { -0.02 } else { 0.02 };
            nudge_speakers(step);
            let moved = now().unwrap().0 - was;
            // As it was, exactly.
            // SAFETY: sets back what was read from the same device.
            with_volume(|v| unsafe {
                v.SetMasterVolumeLevelScalar(was, std::ptr::null()).ok()?;
                v.SetMute(muted, std::ptr::null()).ok()
            });
            let back = now().unwrap();
            println!("moved {:.1} %", moved * 100.0);
            assert!((moved - step).abs() < 0.005, "{moved}");
            assert!((back.0 - was).abs() < 0.001 && back.1 == muted);
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn nudge_speakers(_: f32) {}
}
