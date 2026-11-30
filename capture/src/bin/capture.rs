//! `3zt-rig-capture`: instant replay, recording and screenshots, started
//! by 3zT Rig with its options on the command line. Commands come in on
//! standard input, events go out on standard output (see
//! `tzt_capture::protocol`). It ends when the app closes its input.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("3zt-rig-capture runs on Windows only");
}

#[cfg(windows)]
fn main() {
    std::process::exit(app::run());
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod app {
    use std::fs::File;
    use std::io::{BufRead, BufWriter, Write};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tzt_capture::mp4::{AudioParams, Mp4Writer, VideoParams};
    use tzt_capture::names;
    use tzt_capture::protocol::{Command, Event, Options};
    use tzt_capture::ring::Ring;
    use tzt_capture::win::{self, audio, video};
    use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_FULL, MF_VERSION};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
    };

    type Recording = (Mp4Writer<BufWriter<File>>, PathBuf);

    struct State {
        ring: Ring,
        recording: Option<Recording>,
        video: Option<VideoParams>,
        audio: Option<AudioParams>,
    }

    fn emit(event: &Event) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", event.line());
        let _ = out.flush();
    }

    fn stamp() -> String {
        // SAFETY: no arguments.
        let t = unsafe { GetLocalTime() };
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }

    fn com() {
        // SAFETY: each thread joins the multithreaded apartment once.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    fn new_writer(
        state: &State,
        path: &std::path::Path,
    ) -> std::io::Result<Mp4Writer<BufWriter<File>>> {
        let video = state
            .video
            .clone()
            .ok_or_else(|| std::io::Error::other("the capture has not started yet"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = BufWriter::with_capacity(4 << 20, File::create(path)?);
        Mp4Writer::new(file, video, state.audio.clone())
    }

    fn save(state: &Arc<Mutex<State>>, opts: &Options, secs: Option<u32>) {
        let program = win::foreground_name();
        let path = names::new_file(&opts.folder, program.as_deref(), &stamp(), "mp4");
        // The packets are listed under the lock; the file is written
        // without it, so the capture never waits for the drive.
        let taken = {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            let writer = new_writer(&s, &path);
            let snap = s.ring.snapshot(secs.unwrap_or(opts.seconds));
            writer.and_then(|w| snap.map(|snap| (w, snap)))
        };
        let done = taken.and_then(|(mut w, snap)| {
            snap.write(&mut w)?;
            w.finish()?;
            Ok(())
        });
        match done {
            Ok(()) => emit(&Event::Saved(path)),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                emit(&Event::Error(format!("save: {e}")));
            }
        }
    }

    fn record(state: &Arc<Mutex<State>>, opts: &Options) {
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((w, path)) = s.recording.take() {
            drop(s);
            match w.finish() {
                Ok(_) => emit(&Event::RecordingSaved(path)),
                Err(e) => emit(&Event::Error(format!("recording: {e}"))),
            }
            return;
        }
        let program = win::foreground_name();
        let path = names::new_file(&opts.folder, program.as_deref(), &stamp(), "mp4");
        // From the last key frame: the recording starts now, not at the
        // next one.
        let started = new_writer(&s, &path).and_then(|mut w| {
            s.ring.snapshot(0)?.write(&mut w)?;
            Ok(w)
        });
        match started {
            Ok(w) => {
                s.recording = Some((w, path.clone()));
                emit(&Event::RecordingStarted(path));
            }
            Err(e) => emit(&Event::Error(format!("recording: {e}"))),
        }
    }

    fn screenshot(requests: &mpsc::Sender<video::VideoRequest>, opts: &Options) {
        let (tx, rx) = mpsc::channel();
        if requests.send(video::VideoRequest::Screenshot(tx)).is_err() {
            emit(&Event::Error(
                "screenshot: the capture is not running".into(),
            ));
            return;
        }
        let program = win::foreground_name();
        let folder = opts.folder.clone();
        let Ok((w, h, px)) = rx.recv_timeout(Duration::from_secs(3)) else {
            emit(&Event::Error("screenshot: no picture".into()));
            return;
        };
        std::thread::spawn(move || {
            com();
            let path = names::new_file(&folder, program.as_deref(), &stamp(), "png");
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match win::write_png(&path, w, h, &px) {
                Ok(()) => emit(&Event::Screenshot(path)),
                Err(e) => emit(&Event::Error(format!("screenshot: {e}"))),
            }
        });
    }

    pub fn run() -> i32 {
        let opts = Options::parse(std::env::args().skip(1));
        com();
        // SAFETY: start-up calls with valid arguments.
        unsafe {
            if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
                emit(&Event::Error("Media Foundation is not available".into()));
                return 2;
            }
            // Frames on time while a game takes the processor.
            let _ = SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
        }
        let ring = match Ring::new(opts.buffer.as_deref(), opts.seconds) {
            Ok(r) => r,
            Err(e) => {
                emit(&Event::Error(format!("replay buffer: {e}")));
                return 2;
            }
        };
        let state = Arc::new(Mutex::new(State {
            ring,
            recording: None,
            video: None,
            audio: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (req_tx, req_rx) = mpsc::channel();

        // Sound first, so the first clip already has it.
        let (sound_tx, sound_rx) = mpsc::channel::<bool>();
        if opts.sound || opts.mic > 0.0 {
            let opts_mic = opts.mic;
            let opts_sound = opts.sound;
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                com();
                let ready_tx = sound_tx.clone();
                let s2 = Arc::clone(&state);
                let mic = (opts_mic > 0.0).then_some(opts_mic);
                let r = audio::run(
                    &stop,
                    opts_sound,
                    mic,
                    move |rate| {
                        s2.lock().unwrap_or_else(|e| e.into_inner()).audio = Some(AudioParams {
                            sample_rate: rate,
                            channels: 2,
                        });
                        let _ = ready_tx.send(true);
                    },
                    |p| {
                        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = s.ring.push(false, p.time, false, &p.data);
                        if let Some((w, _)) = &mut s.recording {
                            let _ = w.write_audio(p.time, &p.data);
                        }
                    },
                );
                if let Err(e) = r {
                    let _ = sound_tx.send(false);
                    emit(&Event::Error(format!("sound: {e}")));
                }
            });
        } else {
            let _ = sound_tx.send(false);
        }
        let sound = sound_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or(false);

        let video_thread = {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            let vopts = video::VideoOptions {
                monitor: opts.monitor,
                fps: opts.fps,
                bits_per_pixel: opts.quality,
                max_height: opts.max_height,
                cursor: opts.cursor,
            };
            std::thread::spawn(move || {
                com();
                let s2 = Arc::clone(&state);
                let r = video::run(
                    &vopts,
                    &stop,
                    &req_rx,
                    move |width, height, bitrate| {
                        s2.lock().unwrap_or_else(|e| e.into_inner()).video =
                            Some(VideoParams { width, height });
                        emit(&Event::Ready {
                            width,
                            height,
                            bitrate,
                            sound,
                        });
                    },
                    |p| {
                        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = s.ring.push(true, p.time, p.key, &p.data);
                        if let Some((w, _)) = &mut s.recording {
                            let _ = w.write_video(p.time, p.key, &p.data);
                        }
                    },
                );
                if let Err(e) = r {
                    emit(&Event::Error(format!("video: {e}")));
                }
                stop.store(true, Ordering::Relaxed);
            })
        };

        // Commands until the app closes our input (or quits).
        let (cmd_tx, cmd_rx) = mpsc::channel::<Option<Command>>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if let Some(c) = Command::parse(line.trim()) {
                    let _ = cmd_tx.send(Some(c));
                }
            }
            let _ = cmd_tx.send(None);
        });
        let mut code = 0;
        loop {
            if stop.load(Ordering::Relaxed) {
                code = 3;
                break;
            }
            match cmd_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(Some(Command::Save(secs))) => {
                    let (state, opts) = (Arc::clone(&state), opts.clone());
                    std::thread::spawn(move || save(&state, &opts, secs));
                }
                Ok(Some(Command::Record)) => record(&state, &opts),
                Ok(Some(Command::Screenshot)) => screenshot(&req_tx, &opts),
                Ok(Some(Command::Quit)) | Ok(None) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        stop.store(true, Ordering::Relaxed);
        // A recording running is kept.
        let rec = state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .recording
            .take();
        if let Some((w, path)) = rec {
            if w.finish().is_ok() {
                emit(&Event::RecordingSaved(path));
            }
        }
        // The encoder may wait for input forever once stopped; don't wait long.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !video_thread.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        code
    }
}
