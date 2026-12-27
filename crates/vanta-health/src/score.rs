//! The health score (`07` P7): one number, 0 to 100, from what the page's
//! cards read. It starts at 100, and each thing found takes its points
//! off ([`Factor::points`]); nothing adds. What a computer does not have,
//! or does not say, takes nothing off. `docs/health-score.md` has the
//! formula in words, and a test holds the two together.

use crate::battery::Battery;
use crate::drives::{Drive, Verdict};
use crate::integrity::{DriveError, Integrity, Restart};

/// The card a factor's details are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Card {
    Drives,
    Memory,
    Startup,
    Battery,
    Heat,
    Integrity,
}

/// Something that takes points off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Factor {
    /// The drive of this model should be replaced soon.
    Replace(String),
    /// The drive of this model should be watched.
    Watch(String),
    /// Under a tenth of the volume is free, where Explorer's bar turns red.
    Full(char),
    /// Windows logged that a drive predicts it will fail.
    Failing,
    /// Windows logged this many blocks it could not read or write, errors
    /// of a drive's controller, or damage in a file system.
    DriveErrors(u32),
    /// Windows logged this many reads or writes tried again, resets and
    /// lesser errors of the drives.
    DriveRetries(u32),
    /// Hardware errors the hardware could not correct.
    HardwareErrors(u32),
    /// Hardware errors it corrected.
    CorrectedErrors(u32),
    /// Devices that do not work.
    Devices(u32),
    /// Updates wait to be installed.
    Updates(u32),
    /// Windows waits for a restart.
    Restart,
    /// The battery has lost this much of what it held new, %.
    Battery(u8),
    /// This much of the memory is in use, %.
    Memory(u8),
    /// Programs that slow the sign-in much.
    Startup(u32),
    /// The processor, the graphics card or a thermal zone was slowed for
    /// heat in the last minute.
    Hot,
}

/// What a device disabled by the user reads in Device Manager: his
/// choice, not a fault.
const DISABLED: u32 = 22;

impl Factor {
    /// What it takes off.
    pub fn points(&self) -> u32 {
        match self {
            Factor::Replace(_) | Factor::Failing => 50,
            Factor::HardwareErrors(_) => 30,
            Factor::Watch(_) => 20,
            Factor::Battery(lost) if *lost >= 40 => 20,
            Factor::DriveErrors(_) | Factor::Hot => 15,
            Factor::Battery(_)
            | Factor::Full(_)
            | Factor::Memory(_)
            | Factor::CorrectedErrors(_) => 10,
            Factor::Devices(n) => (5 * n).min(15),
            Factor::Startup(n) => (2 * n).min(10),
            Factor::DriveRetries(_) | Factor::Updates(_) | Factor::Restart => 5,
        }
    }

    pub fn card(&self) -> Card {
        match self {
            Factor::Replace(_) | Factor::Watch(_) | Factor::Full(_) => Card::Drives,
            Factor::Failing
            | Factor::DriveErrors(_)
            | Factor::DriveRetries(_)
            | Factor::HardwareErrors(_)
            | Factor::CorrectedErrors(_)
            | Factor::Devices(_)
            | Factor::Updates(_)
            | Factor::Restart => Card::Integrity,
            Factor::Battery(_) => Card::Battery,
            Factor::Memory(_) => Card::Memory,
            Factor::Startup(_) => Card::Startup,
            Factor::Hot => Card::Heat,
        }
    }

    /// Whether it is a real problem: something is failing, or data or work
    /// can be lost. Only these raise the weekly check's alert.
    pub fn serious(&self) -> bool {
        self.points() >= 30
    }
}

/// What the score is made of, as far as it was read.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts<'a> {
    pub drives: &'a [Drive],
    pub integrity: Option<&'a Integrity>,
    pub batteries: &'a [Battery],
    /// How much of the memory is in use, %.
    pub memory: Option<u8>,
    /// Programs that start with Windows and slow the sign-in much.
    pub slow_starts: u32,
    /// Whether something was slowed for heat in the last minute.
    pub hot: bool,
}

/// The score and what took points off, the worst first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    pub score: u32,
    pub factors: Vec<Factor>,
}

/// Where the score's words change: 80 and over is good, 50 and over needs
/// a look, under 50 needs care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Good,
    Look,
    Care,
}

impl Score {
    pub fn of(f: &Facts<'_>) -> Score {
        let mut factors = Vec::new();
        for d in f.drives {
            match d.health.as_ref().and_then(|h| h.verdict) {
                Some(Verdict::ReplaceSoon) => factors.push(Factor::Replace(d.model.clone())),
                Some(Verdict::Watch) => factors.push(Factor::Watch(d.model.clone())),
                Some(Verdict::Good) | None => {}
            }
            for v in &d.volumes {
                if v.total > 0 && u128::from(v.free) * 10 < u128::from(v.total) {
                    factors.push(Factor::Full(v.letter));
                }
            }
        }
        if let Some(i) = f.integrity {
            of_integrity(i, &mut factors);
        }
        // The most worn battery, of a computer with two, to the tenth as
        // its card says it.
        let worn = f.batteries.iter().filter_map(Battery::wear);
        let worn = (worn.fold(0.0, f64::max) * 10.0).round() / 10.0;
        if worn >= 20.0 {
            factors.push(Factor::Battery(worn.min(100.0) as u8));
        }
        if let Some(used) = f.memory.filter(|u| *u >= 90) {
            factors.push(Factor::Memory(used));
        }
        if f.slow_starts > 0 {
            factors.push(Factor::Startup(f.slow_starts));
        }
        if f.hot {
            factors.push(Factor::Hot);
        }
        // Stable: the same points keep the cards' order.
        factors.sort_by_key(|x| std::cmp::Reverse(x.points()));
        let off: u32 = factors.iter().map(Factor::points).sum();
        Score {
            score: 100u32.saturating_sub(off),
            factors,
        }
    }

    /// The three that took the most.
    pub fn worst(&self) -> &[Factor] {
        &self.factors[..self.factors.len().min(3)]
    }

    pub fn standing(&self) -> Standing {
        match self.score {
            80.. => Standing::Good,
            50.. => Standing::Look,
            _ => Standing::Care,
        }
    }
}

fn of_integrity(i: &Integrity, factors: &mut Vec<Factor>) {
    if let Some(e) = &i.errors {
        let count =
            |kinds: &[DriveError]| -> u32 { kinds.iter().filter_map(|k| e.drives.get(k)).sum() };
        if count(&[DriveError::Failing]) > 0 {
            factors.push(Factor::Failing);
        }
        let errors = count(&[
            DriveError::BadBlock,
            DriveError::Controller,
            DriveError::FileSystem,
        ]);
        if errors > 0 {
            factors.push(Factor::DriveErrors(errors));
        }
        let retries = count(&[
            DriveError::Paging,
            DriveError::Retried,
            DriveError::Reset,
            DriveError::Other,
        ]);
        if retries > 0 {
            factors.push(Factor::DriveRetries(retries));
        }
        if e.uncorrected > 0 {
            factors.push(Factor::HardwareErrors(e.uncorrected));
        }
        if e.corrected > 0 {
            factors.push(Factor::CorrectedErrors(e.corrected));
        }
    }
    let devices = i.devices.iter().flatten().filter(|p| p.code != DISABLED);
    match u32::try_from(devices.count()) {
        Ok(0) | Err(_) => {}
        Ok(n) => factors.push(Factor::Devices(n)),
    }
    let waiting = i.updates.as_ref().map_or(0, |u| u.waiting.len());
    if waiting > 0 {
        factors.push(Factor::Updates(u32::try_from(waiting).unwrap_or(u32::MAX)));
    }
    // Files left by programs to replace at the restart are always there on
    // some computers: only Windows' own wait counts.
    if i.restart
        .iter()
        .any(|r| matches!(r, Restart::WindowsUpdate | Restart::Servicing))
    {
        factors.push(Factor::Restart);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::battery::Power;
    use crate::drives::{Bus, Health, Volume};
    use crate::integrity::{Errors, Problem, Updates};

    fn drive(model: &str, verdict: Option<Verdict>, free_percent: u64) -> Drive {
        Drive {
            number: 0,
            model: model.into(),
            bus: Bus::Nvme,
            solid: Some(true),
            size: 1_000,
            volumes: vec![Volume {
                letter: 'C',
                total: 1_000,
                free: free_percent * 10,
                ntfs: true,
            }],
            health: Some(Health {
                verdict,
                ..Health::default()
            }),
            trim: None,
        }
    }

    fn battery(full: u32) -> Battery {
        Battery {
            name: String::new(),
            maker: String::new(),
            chemistry: None,
            in_mwh: true,
            design: 1_000,
            full,
            cycles: None,
            now: None,
            rate: None,
            voltage: None,
            power: Power::Unknown,
        }
    }

    #[test]
    fn a_computer_with_nothing_wrong_or_nothing_read_has_100() {
        let s = Score::of(&Facts::default());
        assert_eq!((s.score, s.factors.len()), (100, 0));
        assert_eq!(s.standing(), Standing::Good);
        let drives = [drive("A", Some(Verdict::Good), 50), drive("B", None, 10)];
        let batteries = [battery(801)];
        let s = Score::of(&Facts {
            drives: &drives,
            integrity: Some(&Integrity::default()),
            batteries: &batteries,
            memory: Some(89),
            ..Facts::default()
        });
        assert_eq!((s.score, s.factors), (100, vec![]));
    }

    #[test]
    fn the_worst_come_first_and_three_are_named() {
        let drives = [drive("A", Some(Verdict::Watch), 9)];
        let integrity = Integrity {
            updates: Some(Updates {
                waiting: vec!["u".into(), "v".into()],
                ..Updates::default()
            }),
            ..Integrity::default()
        };
        let s = Score::of(&Facts {
            drives: &drives,
            integrity: Some(&integrity),
            hot: true,
            ..Facts::default()
        });
        assert_eq!(s.score, 100 - 20 - 15 - 10 - 5);
        assert_eq!(
            s.worst(),
            [Factor::Watch("A".into()), Factor::Hot, Factor::Full('C')]
        );
        assert_eq!(s.factors[3], Factor::Updates(2));
        assert_eq!(s.standing(), Standing::Look);
    }

    #[test]
    fn it_never_goes_under_nothing() {
        let drives = [
            drive("A", Some(Verdict::ReplaceSoon), 1),
            drive("B", Some(Verdict::ReplaceSoon), 1),
        ];
        let s = Score::of(&Facts {
            drives: &drives,
            ..Facts::default()
        });
        assert_eq!((s.score, s.standing()), (0, Standing::Care));
        assert!(s.worst()[0].serious() && !s.worst()[2].serious());
    }

    #[test]
    fn windows_log_devices_and_restarts_count_by_their_kind() {
        let mut errors = Errors {
            drives: BTreeMap::from([
                (DriveError::BadBlock, 2),
                (DriveError::FileSystem, 1),
                (DriveError::Retried, 4),
            ]),
            corrected: 3,
            ..Errors::default()
        };
        let problem = |code| Problem {
            name: String::new(),
            code,
        };
        let mut i = Integrity {
            errors: Some(errors.clone()),
            devices: Some(vec![problem(43), problem(DISABLED)]),
            restart: vec![Restart::Files(9)],
            ..Integrity::default()
        };
        let factors = |i: &Integrity| {
            Score::of(&Facts {
                integrity: Some(i),
                ..Facts::default()
            })
            .factors
        };
        assert_eq!(
            factors(&i),
            [
                Factor::DriveErrors(3),
                Factor::CorrectedErrors(3),
                Factor::DriveRetries(4),
                Factor::Devices(1),
            ]
        );
        errors.drives.insert(DriveError::Failing, 1);
        errors.uncorrected = 1;
        i.errors = Some(errors);
        i.restart.push(Restart::Servicing);
        let f = factors(&i);
        assert_eq!(f[..2], [Factor::Failing, Factor::HardwareErrors(1)]);
        assert!(f.contains(&Factor::Restart));
    }

    #[test]
    fn a_worn_battery_full_memory_and_slow_starts_take_their_points() {
        let batteries = [battery(950), battery(800)];
        let one = |f: Facts<'_>| {
            let s = Score::of(&f);
            assert_eq!(s.factors.len(), 1, "{:?}", s.factors);
            (s.factors[0].clone(), 100 - s.score)
        };
        let batteries_only = Facts {
            batteries: &batteries,
            ..Facts::default()
        };
        assert_eq!(one(batteries_only), (Factor::Battery(20), 10));
        let worse = [battery(550)];
        let worse = Facts {
            batteries: &worse,
            ..Facts::default()
        };
        assert_eq!(one(worse), (Factor::Battery(45), 20));
        let memory = Facts {
            memory: Some(90),
            ..Facts::default()
        };
        assert_eq!(one(memory), (Factor::Memory(90), 10));
        for (n, points) in [(1, 2), (5, 10), (12, 10)] {
            let starts = Facts {
                slow_starts: n,
                ..Facts::default()
            };
            assert_eq!(one(starts), (Factor::Startup(n), points));
        }
        assert_eq!(Factor::Devices(2).points(), 10);
        assert_eq!(Factor::Devices(9).points(), 15);
    }

    /// `docs/health-score.md`'s table has every factor's points.
    #[test]
    fn the_document_says_what_the_code_takes() {
        let doc = include_str!("../../../docs/health-score.md");
        let says = |what: &str, points: &str| {
            assert!(
                doc.lines().any(|l| l.starts_with(&format!("| {what} |"))
                    && l.contains(&format!("| {points} |"))),
                "{what}: {points}"
            );
        };
        let m = || String::new();
        for (what, f) in [
            ("A drive to replace soon", Factor::Replace(m())),
            ("A drive that predicts it will fail", Factor::Failing),
            ("Hardware errors not corrected", Factor::HardwareErrors(1)),
            ("A drive to watch", Factor::Watch(m())),
            ("A battery that lost 40 % or more", Factor::Battery(40)),
            ("Drive errors", Factor::DriveErrors(1)),
            ("Slowed for heat", Factor::Hot),
            ("A battery that lost 20 % or more", Factor::Battery(20)),
            ("A volume nearly full", Factor::Full('C')),
            ("Memory nearly full", Factor::Memory(90)),
            ("Hardware errors corrected", Factor::CorrectedErrors(1)),
            ("Drive retries", Factor::DriveRetries(1)),
            ("Updates waiting", Factor::Updates(1)),
            ("A restart waiting", Factor::Restart),
        ] {
            says(what, &f.points().to_string());
        }
        says("Devices that do not work", "5 each, 15 at most");
        says("Programs that slow the sign-in", "2 each, 10 at most");
        assert_eq!(Factor::Devices(1).points(), 5);
        assert_eq!(Factor::Startup(1).points(), 2);
    }
}
