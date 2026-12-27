//! Frame times per program, kept by the service: the frame rate of the last
//! second and the 1 % low of the last ten.

use std::collections::{HashMap, VecDeque};

use crate::{AppFrames, MAX_APPS};

/// Frames older than this are dropped (ms).
const KEEP_MS: f64 = 10_000.0;
/// A program that presented nothing for this long is forgotten (ms).
const FORGET_MS: f64 = 3_000.0;

/// Present times (ms, any common clock) per process.
#[derive(Default)]
pub struct FrameLog {
    apps: HashMap<u32, VecDeque<f64>>,
}

impl FrameLog {
    /// Records one presented frame of `pid` at `at_ms`.
    pub fn frame(&mut self, pid: u32, at_ms: f64) {
        let times = self.apps.entry(pid).or_default();
        times.push_back(at_ms);
        while times.front().is_some_and(|&t| at_ms - t > KEEP_MS) {
            times.pop_front();
        }
    }

    /// The rates at `now_ms`, most recently active first; `tick_of` turns
    /// a frame time into the `GetTickCount64` value written out.
    pub fn snapshot(&mut self, now_ms: f64, tick_of: impl Fn(f64) -> u64) -> Vec<AppFrames> {
        self.apps
            .retain(|_, t| t.back().is_some_and(|&last| now_ms - last <= FORGET_MS));
        let mut out: Vec<AppFrames> = self
            .apps
            .iter()
            .filter_map(|(&pid, times)| {
                let last = *times.back()?;
                Some(AppFrames {
                    pid,
                    ..rates(times, now_ms, last, &tick_of)
                })
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.last_frame_ms));
        out.truncate(MAX_APPS);
        out
    }
}

fn rates(
    times: &VecDeque<f64>,
    now_ms: f64,
    last: f64,
    tick_of: &impl Fn(f64) -> u64,
) -> AppFrames {
    // The second up to the latest frame, not up to now: real-time events
    // arrive in buffers flushed once a second, so the newest are always late.
    let _ = now_ms;
    let second: Vec<f64> = times
        .iter()
        .copied()
        .filter(|&t| last - t < 1_000.0)
        .collect();
    let fps = second.len() as f32;
    let frame_ms = if second.len() >= 2 {
        ((second[second.len() - 1] - second[0]) / (second.len() - 1) as f64) as f32
    } else {
        0.0
    };
    let frame_sd = if second.len() >= 3 {
        let mean = f64::from(frame_ms);
        let n = (second.len() - 1) as f64;
        let squares: f64 = second
            .iter()
            .zip(second.iter().skip(1))
            .map(|(a, b)| (b - a - mean).powi(2))
            .sum();
        (squares / n).sqrt() as f32
    } else {
        0.0
    };
    let mut gaps: Vec<f64> = times
        .iter()
        .zip(times.iter().skip(1))
        .map(|(a, b)| b - a)
        .filter(|g| *g > 0.0)
        .collect();
    let low_1pct = if gaps.len() >= 20 {
        gaps.sort_by(|a, b| b.total_cmp(a));
        let slowest = &gaps[..gaps.len().div_ceil(100)];
        let mean = slowest.iter().sum::<f64>() / slowest.len() as f64;
        (1_000.0 / mean) as f32
    } else {
        0.0
    };
    AppFrames {
        pid: 0,
        fps,
        frame_ms,
        low_1pct,
        last_frame_ms: tick_of(last),
        frame_sd,
        ..AppFrames::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_60_fps_reads_60() {
        let mut log = FrameLog::default();
        let mut t = 0.0;
        while t < 3_000.0 {
            log.frame(42, t);
            t += 1_000.0 / 60.0;
        }
        let s = log.snapshot(t, |x| x as u64);
        assert_eq!(s.len(), 1);
        assert!((s[0].fps - 60.0).abs() <= 1.0, "{:?}", s[0]);
        assert!((s[0].frame_ms - 16.67).abs() < 0.1, "{:?}", s[0]);
        assert!((s[0].low_1pct - 60.0).abs() < 1.0, "{:?}", s[0]);
        // Every frame as long: no spread.
        assert!(s[0].frame_sd < 0.01, "{:?}", s[0]);
    }

    #[test]
    fn the_spread_of_frame_times_is_their_standard_deviation() {
        let mut log = FrameLog::default();
        let mut t = 0.0;
        // 10 ms and 20 ms in turn: a mean of 15 and a deviation of 5.
        for i in 0..400 {
            t += if i % 2 == 0 { 10.0 } else { 20.0 };
            log.frame(3, t);
        }
        let s = log.snapshot(t, |x| x as u64);
        assert!((s[0].frame_ms - 15.0).abs() < 0.2, "{:?}", s[0]);
        assert!((s[0].frame_sd - 5.0).abs() < 0.2, "{:?}", s[0]);
    }

    #[test]
    fn a_stutter_shows_in_the_1_percent_low() {
        let mut log = FrameLog::default();
        let mut t = 0.0;
        for i in 0..600 {
            t += if i % 100 == 50 { 50.0 } else { 1_000.0 / 120.0 };
            log.frame(1, t);
        }
        let s = log.snapshot(t, |x| x as u64);
        assert!(s[0].low_1pct < 30.0, "{:?}", s[0]);
        assert!(s[0].fps > 100.0, "{:?}", s[0]);
    }

    #[test]
    fn a_program_that_stopped_is_forgotten() {
        let mut log = FrameLog::default();
        log.frame(5, 0.0);
        log.frame(5, 10.0);
        assert_eq!(log.snapshot(100.0, |x| x as u64).len(), 1);
        assert!(log.snapshot(10_000.0, |x| x as u64).is_empty());
    }

    #[test]
    fn the_most_recent_comes_first() {
        let mut log = FrameLog::default();
        log.frame(1, 100.0);
        log.frame(2, 200.0);
        let s = log.snapshot(300.0, |x| x as u64);
        assert_eq!(s.iter().map(|a| a.pid).collect::<Vec<_>>(), vec![2, 1]);
    }
}
