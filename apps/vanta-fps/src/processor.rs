//! The processor's temperature and power, read while a reader asks for
//! them (`vanta_fps::processor`), on a thread of its own: it sleeps until
//! asked, reads once for each time it is asked, and lets the driver go when
//! nobody asked for a while.

use std::time::{Duration, Instant};

use vanta_fps::cpu_sensors::CpuSensors;
use vanta_fps::memory::{asked, tick, Written};
use vanta_fps::processor::{Block, APART_MS, WANTED_FOR_MS, WANTED_NAME};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{WaitForMultipleObjects, INFINITE};

/// How long after the driver did not open it is tried again: it may have
/// been installed meanwhile.
const AGAIN: Duration = Duration::from_secs(10);

/// Starts the thread, which ends with the service. `print`: what it reads
/// is written to the console.
pub fn start(print: bool) {
    let started = std::thread::Builder::new()
        .name("processor".into())
        .spawn(move || {
            if let Err(e) = run(print) {
                eprintln!("vanta-fps: the processor's readings: {e}");
            }
        });
    if let Err(e) = started {
        eprintln!("vanta-fps: the processor's readings: {e}");
    }
}

fn run(print: bool) -> Result<(), String> {
    let ending = super::etw::stop_event().ok_or("no event to end with")?;
    let mut page = Written::create(&Block::new(&Default::default(), 0))?;
    // Lives as long as the process.
    let wanted = asked(WANTED_NAME)?;
    while asked_within(ending, wanted, INFINITE) == Some(true) {
        let mut driver: Option<CpuSensors> = None;
        let mut tried: Option<Instant> = None;
        let mut read: Option<Instant> = None;
        loop {
            if driver.is_none() && tried.is_none_or(|t| t.elapsed() > AGAIN) {
                driver = CpuSensors::open();
                tried = Some(Instant::now());
            }
            if read.is_none_or(|t| t.elapsed() >= Duration::from_millis(APART_MS)) {
                read = Some(Instant::now());
                if let Some(d) = driver.as_mut() {
                    let r = d.read();
                    page.publish(&Block::new(&r, tick()));
                    if print {
                        println!("processor: {r:?}");
                    }
                }
            }
            match asked_within(ending, wanted, WANTED_FOR_MS) {
                Some(true) => {}
                Some(false) => break,
                None => return Ok(()),
            }
        }
        if print {
            println!("processor: nobody asks");
        }
    }
    Ok(())
}

/// Whether a reader asks within `ms`; none when the service ends.
fn asked_within(ending: HANDLE, wanted: HANDLE, ms: u32) -> Option<bool> {
    // SAFETY: two live events of this process.
    let r = unsafe { WaitForMultipleObjects(&[ending, wanted], false, ms) };
    match r.0.wrapping_sub(WAIT_OBJECT_0.0) {
        0 => None,
        1 => Some(true),
        _ => Some(false),
    }
}
