//! Virtual desktops: how many there are, which one is in use and what
//! they are called, read from where Explorer itself keeps them. Moving to
//! another and adding one press Windows' own shortcuts (Ctrl+Win+←/→,
//! Ctrl+Win+D) when the user clicks, so Windows plays its own slide.
//! Read when the panel shows them; nothing is watched.
//!
//! Adapted from Lucent's `win32/desktops.rs` (MIT, © Ayoub-Yone).

/// The desktops, in Task View's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desktops {
    /// The user's name for each ("" where they gave none).
    pub names: Vec<String>,
    pub current: usize,
}

impl Default for Desktops {
    fn default() -> Self {
        Self {
            names: vec![String::new()],
            current: 0,
        }
    }
}

/// Sixteen bytes of an id as the registry names its key:
/// `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub fn id_key(b: &[u8; 16]) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// Where `current` is in the packed list of ids (the first when unknown).
pub fn current_index(ids: &[u8], current: Option<&[u8]>) -> usize {
    current
        .and_then(|c| {
            ids.as_chunks::<16>()
                .0
                .iter()
                .position(|id| id.as_slice() == c)
        })
        .unwrap_or(0)
}

/// How to get from one desktop to another: which way, and how many times.
pub fn steps(from: usize, to: usize) -> (bool, usize) {
    (to > from, to.abs_diff(from))
}

/// The desktops now.
pub fn list() -> Desktops {
    #[cfg(windows)]
    {
        win::list()
    }
    #[cfg(not(windows))]
    Desktops::default()
}

/// Goes to desktop `index`; false when it isn't there or Windows refused
/// the keys.
pub fn go(index: usize) -> bool {
    #[cfg(windows)]
    {
        win::go(index)
    }
    #[cfg(not(windows))]
    {
        let _ = index;
        false
    }
}

/// Adds a desktop (and goes to it, as Windows does).
pub fn add() -> bool {
    #[cfg(windows)]
    {
        win::add()
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use super::{current_index, id_key, steps, Desktops};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_D, VK_LCONTROL, VK_LEFT, VK_LWIN,
        VK_RIGHT,
    };
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;

    const ROOT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
    const SESSIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo";

    fn bytes(key: &RegKey, name: &str) -> Option<Vec<u8>> {
        key.get_raw_value(name).ok().map(|v| v.bytes.to_vec())
    }

    pub fn list() -> Desktops {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(root) = user.open_subkey(ROOT) else {
            return Desktops::default();
        };
        let ids = bytes(&root, "VirtualDesktopIDs").unwrap_or_default();
        // Windows 11 keeps the one in use beside the list; Windows 10
        // under the sign-in session.
        let current = bytes(&root, "CurrentVirtualDesktop").or_else(|| {
            let sessions = user.open_subkey(SESSIONS).ok()?;
            sessions.enum_keys().flatten().find_map(|session| {
                let key = sessions
                    .open_subkey(format!(r"{session}\VirtualDesktops"))
                    .ok()?;
                bytes(&key, "CurrentVirtualDesktop")
            })
        });
        let names: Vec<String> = ids
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| {
                root.open_subkey(format!(r"Desktops\{}", id_key(b)))
                    .and_then(|k| k.get_value::<String, _>("Name"))
                    .unwrap_or_default()
            })
            .collect();
        if names.is_empty() {
            return Desktops::default();
        }
        Desktops {
            current: current_index(&ids, current.as_deref()),
            names,
        }
    }

    fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut flags = if up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
        if vk == VK_LEFT || vk == VK_RIGHT || vk == VK_LWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    /// Ctrl+Win held, `keys` tapped one by one (Windows slides for each),
    /// then let go — always, even after a tap was refused.
    fn chord(keys: &[VIRTUAL_KEY]) -> bool {
        let send = |inputs: &[INPUT]| {
            // SAFETY: whole INPUT structures and their size.
            unsafe {
                SendInput(inputs, std::mem::size_of::<INPUT>() as i32) as usize == inputs.len()
            }
        };
        if !send(&[key(VK_LCONTROL, false), key(VK_LWIN, false)]) {
            // One of the two may have gone down: neither is left held.
            send(&[key(VK_LWIN, true), key(VK_LCONTROL, true)]);
            return false;
        }
        let mut ok = true;
        for &k in keys {
            ok &= send(&[key(k, false), key(k, true)]);
            std::thread::sleep(std::time::Duration::from_millis(70));
        }
        ok & send(&[key(VK_LWIN, true), key(VK_LCONTROL, true)])
    }

    pub fn go(index: usize) -> bool {
        let now = list();
        if index >= now.names.len() {
            return false;
        }
        let (right, count) = steps(now.current, index);
        count == 0 || chord(&vec![if right { VK_RIGHT } else { VK_LEFT }; count])
    }

    pub fn add() -> bool {
        chord(&[VK_D])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_named_as_the_registry_names_them() {
        let id: [u8; 16] = [
            0x78, 0x56, 0x34, 0x12, 0xBC, 0x9A, 0xF0, 0xDE, 0x01, 0x23, 0x45, 0x67, 0x89, 0xAB,
            0xCD, 0xEF,
        ];
        assert_eq!(id_key(&id), "{12345678-9ABC-DEF0-0123-456789ABCDEF}");
    }

    #[test]
    fn the_one_in_use_is_found_in_the_list() {
        let ids: Vec<u8> = (0..48).collect();
        assert_eq!(current_index(&ids, Some(&ids[16..32])), 1);
        assert_eq!(current_index(&ids, Some(&[9; 16])), 0);
        assert_eq!(current_index(&ids, None), 0);
        assert_eq!(current_index(&[], Some(&[0; 16])), 0);
    }

    #[test]
    fn the_way_to_another_desktop() {
        assert_eq!(steps(0, 3), (true, 3));
        assert_eq!(steps(3, 1), (false, 2));
        assert_eq!(steps(2, 2).1, 0);
    }

    #[cfg(windows)]
    #[test]
    fn this_pc_has_a_desktop_in_use() {
        let d = list();
        assert!(!d.names.is_empty() && d.current < d.names.len());
        // One that isn't there is never gone to (no key is pressed).
        assert!(!go(d.names.len() + 50));
    }
}
