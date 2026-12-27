//! What Windows says of a volume's file system: `MSFT_Volume`'s
//! `HealthStatus`, the state Windows' own drive check leaves behind. A
//! fault it cannot mend while the volume is in use waits for Windows' next
//! start ("spot fix needed").

/// A volume's file system, as Windows has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Healthy,
    /// Windows wants to look it over.
    ScanNeeded,
    /// A fault that is mended with the volume to itself: at the next start.
    AtTheNextStart,
}

impl State {
    /// From `HealthStatus`: 0 healthy, 1 scan needed, 2 spot fix needed,
    /// 3 full repair needed.
    pub fn from_windows(code: u16) -> Option<State> {
        match code {
            0 => Some(State::Healthy),
            1 => Some(State::ScanNeeded),
            2 | 3 => Some(State::AtTheNextStart),
            _ => None,
        }
    }
}

/// The volume `letter`'s state; none when Windows does not say.
pub fn state(letter: char) -> Option<State> {
    #[cfg(windows)]
    {
        win::state(letter)
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        None
    }
}

#[cfg(windows)]
mod win {
    use serde::Deserialize;
    use wmi::WMIConnection;

    #[derive(Deserialize)]
    #[serde(rename = "MSFT_Volume")]
    struct Row {
        #[serde(rename = "HealthStatus")]
        health: Option<u16>,
    }

    pub fn state(letter: char) -> Option<super::State> {
        if !letter.is_ascii_uppercase() {
            return None;
        }
        let rows: Vec<Row> =
            WMIConnection::with_namespace_path("ROOT\\Microsoft\\Windows\\Storage")
                .ok()?
                .raw_query(format!(
                    "SELECT HealthStatus FROM MSFT_Volume WHERE DriveLetter = '{letter}'"
                ))
                .ok()?;
        super::State::from_windows(rows.first()?.health?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_words_for_a_volume_are_read() {
        assert_eq!(State::from_windows(0), Some(State::Healthy));
        assert_eq!(State::from_windows(1), Some(State::ScanNeeded));
        assert_eq!(State::from_windows(2), Some(State::AtTheNextStart));
        assert_eq!(State::from_windows(3), Some(State::AtTheNextStart));
        assert_eq!(State::from_windows(9), None);
        assert_eq!(state('?'), None);
    }

    /// Reads the system volume's state; changes nothing.
    #[test]
    #[ignore = "asks this PC's Windows"]
    fn the_system_volume_s_state_is_read() {
        println!("{:?}", state('C'));
        assert!(state('C').is_some());
    }
}
