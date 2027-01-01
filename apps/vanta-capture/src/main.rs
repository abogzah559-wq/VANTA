//! `vanta-capture`: instant replay, recording and screenshots, started
//! by VANTA with its options on the command line. Commands come in on
//! standard input, events go out on standard output (see
//! `vanta_capture::protocol`). It ends when the app closes its input.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(not(windows))]
fn main() {
    eprintln!("vanta-capture runs on Windows only");
}

#[cfg(windows)]
fn main() {
    std::process::exit(app::run());
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod app {
    use std::io::{BufRead, Write};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::{Duration, Instant};
    use vanta_capture::check::Check;
    use vanta_capture::codec::busiest;
    use vanta_capture::film::{self, End, Film, Plan, Split, Why};
    use vanta_capture::mp4::{AudioParams, Colour, VideoParams};
    use vanta_capture::names::{self, What};
    use vanta_capture::protocol::{self, Command, Event, Keep, Options, Running, Tested};
    use vanta_capture::ring::{Kind, Ring};
    use vanta_capture::shot::LIGHT;
    use vanta_capture::sound::RATE;
    use vanta_capture::source::Source;
    use vanta_capture::turns::Unruly;
    use vanta_capture::win::audio::{AudioNews, AudioOptions, AudioRequest};
    use vanta_capture::win::shots::{copy, write, write_light, Shot};
    use vanta_capture::win::video::{Requests, VideoNews};
    use vanta_capture::win::{self, audio, video};
    use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_FULL, MF_VERSION};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    /// What the main thread waits for.
    enum Msg {
        Command(Command),
        /// The app closed our input: it is gone, or done with us.
        InputClosed,
        /// The video side ended on its own (an error).
        VideoEnded,
    }

    /// A recording that runs.
    struct Recording {
        film: Film,
        /// Which of this process's it is.
        number: u32,
        marks: u32,
    }

    /// What is said with a file that is not what it is to be.
    #[derive(Default)]
    struct Facts {
        card: String,
        /// Pictures come from inside the game.
        inside: bool,
        /// How often an encoder was replaced for its pictures' order, and
        /// for the key frames it did not make.
        order: u32,
        deaf: u32,
    }

    impl Facts {
        fn lines(&self, opts: &Options, made: Option<Running>) -> Vec<String> {
            let mut lines = vec![format!("Graphics card: {}", self.card)];
            if let Some(m) = made {
                lines.push(format!(
                    "Video: {}{}, {} x {}, {} pictures a second, {}",
                    m.codec.word(),
                    if m.hdr { " in HDR" } else { "" },
                    m.width,
                    m.height,
                    m.fps,
                    if m.software {
                        "encoded by the processor"
                    } else {
                        "encoded by the graphics card"
                    }
                ));
                lines.push(format!(
                    "Replay: {} s, {}",
                    m.seconds,
                    if m.memory {
                        "in memory"
                    } else {
                        "on the drive"
                    }
                ));
            }
            let source = match &opts.source {
                Source::Window { .. } if self.inside => "a game, from inside it",
                Source::Window { .. } => "a window",
                Source::Screen(_) => "a screen",
                Source::Part { .. } => "a part of a screen",
            };
            lines.push(format!("Captured: {source}"));
            lines.push(format!(
                "Encoders replaced: {} for the order, {} for the key frames",
                self.order, self.deaf
            ));
            lines
        }
    }

    struct State {
        ring: Ring,
        recording: Option<Recording>,
        /// How many recordings there were.
        recordings: u32,
        video: Option<VideoParams>,
        audio: Vec<AudioParams>,
        /// Up to when sound came.
        heard: i64,
        /// How it runs, and what a test recording comes to.
        made: Option<Running>,
        check: Option<Check>,
        facts: Facts,
        /// Files that are being looked at.
        looks: Vec<std::thread::JoinHandle<()>>,
        /// The program whose window is captured, for the files' names: it
        /// may have ended, or not be in front, when a clip is saved.
        program: Option<String>,
    }

    impl State {
        fn program(&self) -> Option<String> {
            self.program.clone().or_else(win::foreground_name)
        }

        /// A packet of the video or of a sound.
        fn take(&mut self, kind: Kind, time: i64, data: &[u8]) {
            if let Err(e) = self.ring.push(kind, time, data) {
                emit(&buffer(&e));
            }
            if let Some(r) = &mut self.recording {
                r.film.push(kind, time, data);
                if let Some(check) = &mut self.check {
                    check.take(kind, time);
                }
            }
        }
    }

    fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
        state.lock().unwrap_or_else(|e| e.into_inner())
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

    /// The replay's folder cannot be used: it goes on in memory.
    fn buffer(e: &std::io::Error) -> Event {
        Event::Error(format!("replay buffer: {e}"))
    }

    /// A new video file with `long` bytes in it to begin with.
    fn plan(state: &State, opts: &Options, what: What, long: u64) -> std::io::Result<Plan> {
        let video = state
            .video
            .clone()
            .ok_or_else(|| std::io::Error::other("the capture has not started yet"))?;
        let program = state.program();
        let kind = (what, opts.form.word());
        let (folder, names) = (opts.folder.clone(), opts.names);
        let new = move || names::new_file(&folder, program.as_deref(), &stamp(), kind, names);
        let path = new();
        let split = (what == What::Recording && opts.split > 0).then(|| Split {
            long: i64::from(opts.split) * 60 * 10_000_000,
            next: Box::new(new),
        });
        Ok(Plan {
            path,
            form: opts.form,
            video,
            audio: state.audio.clone(),
            long,
            live: what == What::Recording,
            open: opts.open.clone(),
            split,
        })
    }

    /// What was asked for could not begin.
    fn refused(what: &str, opts: &Options, e: &std::io::Error) {
        if e.kind() == std::io::ErrorKind::StorageFull {
            emit(&Event::Full(opts.folder.clone()));
        } else {
            emit(&Event::Error(format!("{what}: {e}")));
        }
    }

    /// Sound comes a little after its picture: waits until all up to now is
    /// there, so that a video does not end in silence.
    fn hear_out(state: &Mutex<State>) {
        let now = win::clock::now();
        let until = Instant::now() + Duration::from_millis(400);
        let waits = || {
            let s = lock(state);
            !s.audio.is_empty() && s.heard < now
        };
        while !win::clock::paused() && waits() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Looks at a file that was just saved, and says so if it is not what it
    /// is to be; `secs`: no longer than this.
    fn look_at(state: &Arc<Mutex<State>>, opts: &Options, path: PathBuf, secs: Option<u32>) {
        let (ours, opts) = (Arc::clone(state), opts.clone());
        let look = std::thread::spawn(move || {
            com();
            // SAFETY: this thread's own. A game comes first.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            let proof = win::prove(&path, secs);
            let faults = proof.faults();
            if faults.is_empty() {
                return;
            }
            let s = lock(&ours);
            let mut lines = s.facts.lines(&opts, s.made);
            drop(s);
            lines.extend(proof.lines());
            emit(&Event::Wrong(path, faults, lines));
        });
        let mut s = lock(state);
        s.looks.retain(|l| !l.is_finished());
        s.looks.push(look);
    }

    fn save(state: &Arc<Mutex<State>>, opts: &Options, secs: Option<u32>) {
        hear_out(state);
        // The packets are listed under the lock; the file is written
        // without it, so the capture never waits for the drive.
        let taken = {
            let mut s = lock(state);
            let clip = s.ring.snapshot(secs.unwrap_or(opts.seconds));
            clip.and_then(|clip| Ok((plan(&s, opts, What::Clip, clip.bytes())?, clip)))
        };
        let most = secs.unwrap_or(opts.seconds).min(opts.seconds);
        let (ours, its) = (Arc::clone(state), opts.clone());
        let ended = move |end: End| {
            let Err(e) = end.result else {
                emit(&Event::Saved(end.path.clone()));
                look_at(&ours, &its, end.path, Some(most));
                return;
            };
            let _ = std::fs::remove_file(&end.path);
            match end.why {
                Why::Full => emit(&Event::Full(end.path)),
                _ => emit(&Event::Error(format!("save: {e}"))),
            }
        };
        let film = taken.and_then(|(plan, clip)| Ok((Film::begin(plan, ended)?, clip)));
        match film {
            Ok((film, clip)) => {
                film.clip(clip);
                film.end();
            }
            Err(e) => refused("save", opts, &e),
        }
    }

    /// Has what is to be over the video drawn there while a recording runs:
    /// for a replay the webcam stays off and nobody follows the keys.
    fn draw_over(requests: &video::Requests, opts: &Options, source: Option<&Source>) {
        if opts.over.is_empty() {
            return;
        }
        let of = |source: &Source| {
            let screen = !matches!(source, Source::Window { .. });
            opts.over.of(screen)
        };
        let over = source.map(of).unwrap_or_default();
        let _ = requests.send(video::VideoRequest::Over(over));
    }

    /// Starts a recording, or ends the one running. `lead_in` starts it at
    /// the last key frame kept (now, rather than at the next one); without
    /// it the recording waits for the next key frame.
    fn record(state: &Arc<Mutex<State>>, opts: &Options, lead_in: bool, to: &Requests) {
        let mut s = lock(state);
        if s.recording.is_some() {
            drop(s);
            hear_out(state);
            // It may have ended by itself meanwhile: that is all that was
            // asked for.
            let r = lock(state).recording.take();
            if let Some(r) = r {
                r.film.end();
            }
            return;
        }
        s.recordings += 1;
        let number = s.recordings;
        let plan = plan(&s, opts, What::Recording, 0);
        drop(s);
        let (ours, to, over) = (Arc::clone(state), to.clone(), opts.clone());
        // The app knows it by the file it began with.
        let first = plan.as_ref().map(|p| p.path.clone()).unwrap_or_default();
        let ended = move |end: End| {
            if end.goes_on {
                return match end.result {
                    Ok(()) => {
                        emit(&Event::RecordingPart(end.path.clone()));
                        look_at(&ours, &over, end.path, None);
                    }
                    Err(e) => emit(&Event::Error(format!("recording: {e}"))),
                };
            }
            // It may have ended by itself.
            let mut s = lock(&ours);
            s.recording.take_if(|r| r.number == number);
            let tests = s.check.is_some();
            if tests {
                names::unmake(&end.path, &over.folder);
                if end.result.is_err() || end.why != Why::Asked {
                    s.check = None;
                }
            }
            if s.recording.is_none() {
                draw_over(&to, &over, None);
            }
            drop(s);
            match end.why {
                Why::Full => emit(&Event::Full(first.clone())),
                Why::Slow => emit(&Event::Slow(first.clone())),
                Why::Asked => {}
            }
            match end.result {
                Ok(()) if tests => {}
                Ok(()) => {
                    emit(&Event::RecordingSaved(end.path.clone()));
                    look_at(&ours, &over, end.path, None);
                }
                Err(e) => emit(&Event::Error(format!("recording: {e}"))),
            }
        };
        // The file is made without the lock: the capture goes on.
        let begun = plan.and_then(|plan| {
            let path = plan.path.clone();
            Ok((Film::begin(plan, ended)?, path))
        });
        let (film, path) = match begun {
            Ok(begun) => begun,
            Err(e) => return refused("recording", opts, &e),
        };
        emit(&Event::RecordingStarted(path));
        let mut s = lock(state);
        if lead_in {
            // From the last key frame: the recording starts now, not at the
            // next one.
            match s.ring.snapshot(0) {
                Ok(clip) => film.clip(clip),
                Err(e) => emit(&buffer(&e)),
            }
        }
        if !film.is_over() {
            s.recording = Some(Recording {
                film,
                number,
                marks: 0,
            });
        }
    }

    /// Holds the recording that runs, or lets it go on. True: it goes on
    /// with the next key frame.
    fn hold(state: &Mutex<State>, held: bool) -> bool {
        let mut s = lock(state);
        let now = win::clock::now();
        let new = |r: &mut Recording| r.film.hold(held, now);
        if !s.recording.as_mut().is_some_and(new) {
            return false;
        }
        emit(&Event::Held(held));
        !held
    }

    fn mark(state: &Mutex<State>) {
        if let Some(r) = &mut lock(state).recording {
            r.film.mark(win::clock::now());
            r.marks += 1;
            emit(&Event::Marked(r.marks));
        }
    }

    /// The process whose window is recorded; `None`: a screen is.
    fn game_of(source: &Source) -> Option<u32> {
        match source {
            Source::Window { handle, .. } => win::process_of(*handle),
            _ => None,
        }
    }

    fn program_of(source: &Source) -> Option<String> {
        game_of(source).and_then(win::program_of)
    }

    /// A screenshot's files, and the clipboard.
    fn keep(shot: &Shot, opts: &Options, program: Option<&str>) {
        let shots = &opts.shots;
        let kind = (What::Screenshot, shots.kind.word());
        let path = names::new_file(&opts.folder, program, &stamp(), kind, opts.names);
        let written = || {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            write(&path, shots.kind, shot)
        };
        // On the clipboard it needs no drive.
        if shots.copy {
            if let Err(e) = copy(shot) {
                emit(&Event::Error(format!("clipboard: {e}")));
            }
        }
        match written() {
            Ok(()) => {
                let light = write_light(&path.with_extension(LIGHT), shot);
                emit(&Event::Screenshot(path));
                if let Err(e) = light {
                    refused("screenshot in HDR", opts, &e);
                }
            }
            Err(e) => refused("screenshot", opts, &e),
        }
    }

    /// One screenshot, and nothing else ([`protocol::SHOT`]).
    fn one(opts: &Options) -> i32 {
        let program = program_of(&opts.source).or_else(win::foreground_name);
        match video::one(&opts.source, opts.cursor, opts.shots.hdr) {
            Ok(shot) => keep(&shot, opts, program.as_deref()),
            Err(e) => {
                emit(&Event::Error(format!("screenshot: {e}")));
                return 1;
            }
        }
        0
    }

    /// A part of a video, and nothing else ([`protocol::TRIM`]).
    fn cut() -> i32 {
        let Some(ask) = protocol::Trim::parse(std::env::args()) else {
            return 2;
        };
        match win::trim::trim(&ask) {
            Ok(exact) => {
                emit(&Event::Trimmed(exact, ask.to));
                0
            }
            Err(e) if e.kind() == std::io::ErrorKind::StorageFull => {
                emit(&Event::Full(ask.to));
                1
            }
            Err(e) => {
                emit(&Event::Error(format!("trim: {e}")));
                1
            }
        }
    }

    /// Takes one and has a thread write it.
    fn screenshot(
        requests: &video::Requests,
        opts: &Options,
        program: Option<String>,
    ) -> Option<std::thread::JoinHandle<()>> {
        let (to, rx) = mpsc::channel();
        let light = opts.shots.hdr;
        if !requests.send(video::VideoRequest::Screenshot { to, light }) {
            emit(&Event::Error(
                "screenshot: the capture is not running".into(),
            ));
            return None;
        }
        let opts = opts.clone();
        let Ok(shot) = rx.recv_timeout(Duration::from_secs(3)) else {
            emit(&Event::Error("screenshot: no picture".into()));
            return None;
        };
        Some(std::thread::spawn(move || {
            com();
            keep(&shot, &opts, program.as_deref());
        }))
    }

    /// Records for a while, as if the app asked for it, and ends
    /// ([`protocol::TEST`]).
    fn test(state: &Mutex<State>, to: &mpsc::Sender<Msg>) {
        let until = Instant::now() + Duration::from_secs(10);
        while lock(state).made.is_none() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        let fps = lock(state).made.map_or(1, |made| made.fps);
        lock(state).check = Some(Check::new(fps));
        let _ = to.send(Msg::Command(Command::Record));
        std::thread::sleep(Duration::from_secs(protocol::TEST_SECS.into()));
        let _ = to.send(Msg::InputClosed);
    }

    /// How far the sound is from its picture, milliseconds.
    fn off(sound: &audio::Requests) -> Option<f32> {
        let (to, from) = mpsc::channel();
        sound.send(AudioRequest::Off(to));
        let secs = from.recv_timeout(Duration::from_secs(1)).ok()??;
        Some((secs * 1000.0) as f32)
    }

    pub fn run() -> i32 {
        let opts = Options::parse(std::env::args().skip(1));
        // Only what a crash cut off, and nothing is captured.
        if std::env::args().any(|a| a == protocol::MEND) {
            for list in opts.open.iter() {
                for path in film::finish_open(list, film::noted(list)) {
                    emit(&Event::Mended(path));
                }
            }
            return 0;
        }
        // Windows' places and sizes are asked for in true pixels, whatever
        // the screens' scales.
        // SAFETY: before anything here has a window.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        com();
        if std::env::args().any(|a| a == protocol::SHOT) {
            return one(&opts);
        }
        // SAFETY: start-up calls with valid arguments.
        unsafe {
            if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
                emit(&Event::Error("Media Foundation is not available".into()));
                return 2;
            }
        }
        if std::env::args().any(|a| a == protocol::TRIM) {
            return cut();
        }
        if std::env::args().any(|a| a == protocol::WEBCAMS) {
            for (link, name) in win::webcam::list() {
                emit(&Event::Webcam(link, name));
            }
            return 0;
        }
        if std::env::args().any(|a| a == "--encoders") {
            let has = win::encoders().unwrap_or_default();
            emit(&Event::Encoders(has));
            return 0;
        }
        // The process stays at normal priority: the game and the sound of
        // other programs come first, a late frame of ours is only skipped.
        //
        // What a crash cut off is finished beside everything else.
        if let Some(list) = opts.open.clone() {
            let files = film::noted(&list);
            std::thread::spawn(move || {
                for path in film::finish_open(&list, files) {
                    emit(&Event::Mended(path));
                }
            });
        }
        // In memory until the video's bitrate is known: where the replay
        // is kept is settled then (`protocol::place`).
        let limit = u64::from(opts.memory_mb.max(64)) << 20;
        let ring = match Ring::new(None, opts.seconds) {
            Ok(r) => r.limited(limit),
            Err(e) => {
                emit(&buffer(&e));
                return 2;
            }
        };
        let state = Arc::new(Mutex::new(State {
            ring,
            recording: None,
            recordings: 0,
            video: None,
            audio: Vec::new(),
            heard: i64::MIN,
            made: None,
            check: None,
            facts: Facts::default(),
            looks: Vec::new(),
            program: program_of(&opts.source),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (req_tx, inbox) = match video::requests() {
            Ok(r) => r,
            Err(e) => {
                emit(&Event::Error(format!("video: {e}")));
                return 2;
            }
        };

        // Sound first, so the first clip already has it.
        let (sound_tx, sound_rx) = mpsc::channel::<bool>();
        let (hear_tx, hear_inbox) = match audio::requests() {
            Ok(r) => r,
            Err(e) => {
                emit(&Event::Error(format!("sound: {e}")));
                return 2;
            }
        };
        let names = opts.tracks();
        if names.is_empty() {
            let _ = sound_tx.send(false);
        } else {
            let wanted = AudioOptions {
                listen: opts.listen.clone(),
                mic: opts.mic,
                gains: opts.gains,
                apart: names.len() > 1,
                game: game_of(&opts.source),
            };
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                com();
                let ready_tx = sound_tx.clone();
                let s2 = Arc::clone(&state);
                let ready = move || {
                    let one = |name: &&'static str| AudioParams {
                        name,
                        sample_rate: RATE,
                        channels: 2,
                    };
                    let mut s = lock(&s2);
                    s.audio = names.iter().map(one).collect();
                    let _ = ready_tx.send(true);
                };
                let packet = |p: audio::Packet| {
                    let mut s = lock(&state);
                    s.take(Kind::Sound(p.track as u8), p.time, &p.data);
                    s.heard = s.heard.max(p.time);
                };
                let news = |n: AudioNews| match n {
                    AudioNews::Levels(levels) => emit(&Event::Levels(levels)),
                    AudioNews::Missing(voice, why) => emit(&Event::Missing(voice, why)),
                };
                if let Err(e) = audio::run(wanted, &stop, &hear_inbox, ready, packet, news) {
                    let _ = sound_tx.send(false);
                    emit(&Event::Error(format!("sound: {e}")));
                }
            });
        }
        let sound = sound_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or(false);
        let tracks = if sound { names.len() as u32 } else { 0 };

        let (cmd_tx, cmd_rx) = mpsc::channel::<Msg>();
        let video_thread = {
            let state = Arc::clone(&state);
            let stop = Arc::clone(&stop);
            let ended = cmd_tx.clone();
            let ropts = opts.clone();
            let vopts = video::VideoOptions {
                source: opts.source.clone(),
                video: opts.video,
                cursor: opts.cursor,
                enter: opts.enter.clone(),
            };
            std::thread::spawn(move || {
                com();
                let s2 = Arc::clone(&state);
                let again = ended.clone();
                let r = video::run(
                    &vopts,
                    &stop,
                    &inbox,
                    move |news| {
                        let made = match news {
                            VideoNews::Ready(made) => made,
                            VideoNews::SourceGone(source) => {
                                emit(&Event::SourceGone(source));
                                return;
                            }
                            VideoNews::NotOver(why) => {
                                emit(&Event::NotOver(why));
                                return;
                            }
                            VideoNews::Inside(on) => {
                                lock(&s2).facts.inside = on;
                                emit(&Event::Inside(on));
                                return;
                            }
                            VideoNews::Card(card) => {
                                lock(&s2).facts.card = card;
                                return;
                            }
                            VideoNews::TookOver(what) => {
                                let facts = &mut lock(&s2).facts;
                                match what {
                                    Unruly::Order => facts.order += 1,
                                    Unruly::Deaf => facts.deaf += 1,
                                }
                                return;
                            }
                        };
                        let (width, height) = made.size;
                        let most = busiest(ropts.video.rate, made.about);
                        let per_sec = protocol::bytes_per_sec(most, tracks);
                        let place = |keep| {
                            protocol::place(
                                keep,
                                ropts.buffer.is_some(),
                                ropts.seconds,
                                per_sec,
                                ropts.memory_mb,
                            )
                        };
                        let (mut memory, mut seconds) = place(ropts.keep);
                        let ring = if memory {
                            Ring::new(None, seconds).map(|r| r.limited(limit))
                        } else {
                            Ring::new(ropts.buffer.as_deref(), seconds)
                                .map(|r| r.limited(limit).allocated(per_sec))
                        };
                        let mut s = lock(&s2);
                        match ring {
                            Ok(r) => s.ring.go_on_in(r),
                            Err(e) => {
                                // The folder cannot be used: memory, as far
                                // as the limit goes.
                                (memory, seconds) = place(Keep::Memory);
                                emit(&buffer(&e));
                            }
                        }
                        // Another encoder's video from here on: a file has
                        // one's, and the recording goes on in the next.
                        let other = s.video.is_some();
                        let cut = s.recording.take_if(|_| other);
                        s.video = Some(VideoParams {
                            width,
                            height,
                            codec: made.codec,
                            colour: made.colour,
                        });
                        let runs = Running {
                            width,
                            height,
                            fps: made.fps,
                            bitrate: made.about,
                            codec: made.codec,
                            hdr: matches!(made.colour, Colour::Hdr(_)),
                            software: made.software,
                            tracks,
                            memory,
                            seconds,
                        };
                        s.made = Some(runs);
                        drop(s);
                        emit(&Event::Ready(runs));
                        if let Some(r) = cut {
                            r.film.end();
                            let _ = again.send(Msg::Command(Command::Record));
                        }
                    },
                    |p| {
                        lock(&state).take(Kind::Video { key: p.key }, p.time, &p.data);
                    },
                );
                if let Err(e) = r {
                    emit(&Event::Error(format!("video: {e}")));
                }
                stop.store(true, Ordering::Relaxed);
                let _ = ended.send(Msg::VideoEnded);
            })
        };

        // Commands until the app closes our input (or quits).
        let tests = std::env::args().any(|a| a == protocol::TEST);
        let ours = Arc::clone(&state);
        std::thread::spawn(move || {
            if tests {
                return test(&ours, &cmd_tx);
            }
            for line in std::io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if let Some(c) = Command::parse(line.trim()) {
                    let _ = cmd_tx.send(Msg::Command(c));
                }
            }
            let _ = cmd_tx.send(Msg::InputClosed);
        });
        let mut code = 0;
        let mut paused = false;
        // When the source was changed last, and what it is.
        let mut turned = i64::MIN;
        let mut source_now = opts.source.clone();
        let mut saves = Vec::new();
        // Asleep until there is something to do.
        while let Ok(msg) = cmd_rx.recv() {
            let command = match msg {
                Msg::Command(c) => c,
                Msg::InputClosed => break,
                Msg::VideoEnded => {
                    code = 3;
                    break;
                }
            };
            match command {
                Command::Save(secs) => {
                    let (state, opts) = (Arc::clone(&state), opts.clone());
                    saves.retain(|s: &std::thread::JoinHandle<()>| !s.is_finished());
                    saves.push(std::thread::spawn(move || save(&state, &opts, secs)));
                }
                Command::Record => {
                    // A recording never waits for the game to come back.
                    let resumed = std::mem::take(&mut paused);
                    if resumed {
                        let _ = req_tx.send(video::VideoRequest::Resume);
                    }
                    // Nothing of what was captured before the source is in it.
                    let s = lock(&state);
                    let old = s.ring.last_key().is_some_and(|key| key < turned);
                    let begins = s.recording.is_none();
                    drop(s);
                    if begins && old && !resumed {
                        let _ = req_tx.send(video::VideoRequest::KeyFrame);
                    }
                    if begins {
                        draw_over(&req_tx, &opts, Some(&source_now));
                    }
                    record(&state, &opts, !resumed && !old, &req_tx);
                    if begins && lock(&state).recording.is_none() {
                        draw_over(&req_tx, &opts, None);
                    }
                }
                Command::Hold(held) => {
                    if hold(&state, held) {
                        let _ = req_tx.send(video::VideoRequest::KeyFrame);
                    }
                }
                Command::Mark => mark(&state),
                Command::Screenshot => {
                    let s = lock(&state);
                    let program = s.program();
                    drop(s);
                    saves.retain(|s| !s.is_finished());
                    saves.extend(screenshot(&req_tx, &opts, program));
                }
                Command::Source(source) => {
                    turned = win::clock::now();
                    let program = program_of(&source);
                    let mut s = lock(&state);
                    s.program = program;
                    drop(s);
                    hear_tx.send(AudioRequest::Game(game_of(&source)));
                    // First: the keys pressed in a game are nobody's to see.
                    // Asked for under the lock: a recording that ends by
                    // itself takes it away after this, not before.
                    let s = lock(&state);
                    if s.recording.is_some() {
                        draw_over(&req_tx, &opts, Some(&source));
                    }
                    drop(s);
                    let _ = req_tx.send(video::VideoRequest::Source(source.clone()));
                    source_now = source;
                }
                Command::Pause => {
                    let recording = lock(&state).recording.is_some();
                    if !recording && !paused {
                        paused = true;
                        let _ = req_tx.send(video::VideoRequest::Pause);
                    }
                }
                Command::Resume => {
                    if std::mem::take(&mut paused) {
                        let _ = req_tx.send(video::VideoRequest::Resume);
                    }
                }
                Command::Gain(voice, gain) => hear_tx.send(AudioRequest::Gain(voice, gain)),
                Command::Meters(on) => hear_tx.send(AudioRequest::Meters(on)),
                Command::Quit => break,
            }
        }
        if lock(&state).recording.is_some() {
            hear_out(&state);
        }
        let off = (tests && tracks > 0).then(|| off(&hear_tx)).flatten();
        stop.store(true, Ordering::Relaxed);
        // A paused video side sleeps on its requests.
        let _ = req_tx.send(video::VideoRequest::Wake);
        hear_tx.send(AudioRequest::Wake);
        // A recording running is kept.
        let rec = lock(&state).recording.take();
        if let Some(r) = rec {
            r.film.end();
        }
        let s = lock(&state);
        let video = s.check.as_ref().and_then(Check::result);
        if let (Some(made), Some(video)) = (s.made, video) {
            emit(&Event::Tested(Tested { made, video, off }));
        }
        drop(s);
        // So is a clip or a screenshot that is being saved.
        for save in saves {
            let _ = save.join();
        }
        // What was saved last is looked at, but not for long.
        let until = Instant::now() + Duration::from_secs(5);
        let looks = std::mem::take(&mut lock(&state).looks);
        while looks.iter().any(|l| !l.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        // The encoder may wait for input forever once stopped; don't wait long.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !video_thread.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        // The replay's pieces on the drive go with the replay, now: the
        // process ends without waiting for the sound and video threads,
        // which would otherwise still hold them.
        if let Ok(empty) = Ring::new(None, opts.seconds) {
            lock(&state).ring = empty;
        }
        code
    }
}
