//! The thread that talks to the Discord app on this PC: finds its pipe,
//! signs in with the user's own application, follows the call and the
//! direct messages, and comes back when Discord was away. It waits on the
//! pipe; a timer runs only while there is no Discord to talk to.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::call::{Call, Can, Message, Out, Press, Session, Voice};
use super::pipe::{self, Pipe, Signal, Woken};
use super::sign_in::{answer, Application, Refused, Tokens, Verifier, SCOPES};
use super::vault::{Credentials, Kept, Vault};
use super::web::{Form, Offline, Servers, Web};
use super::wire::{frame, Frames, Op};

/// How it stands with Discord.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Not signed in.
    #[default]
    SignedOut,
    /// Signed in, or asked to, and no Discord runs here.
    NoDiscord,
    Connecting,
    /// Discord asks the user in a window of its own.
    Asking,
    Connected,
    Failed(Trouble),
}

/// Why it did not work, as the user can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Discord knows no application with this Client ID.
    Application,
    /// It wants the application's secret, or another one.
    Secret,
    /// The address entered in the application is not the guide's.
    Redirect,
    /// The user said no, or the application may not ask for this.
    Refused,
    /// The Discord app is signed in with another account.
    Account,
    /// Discord's servers did not answer.
    Offline,
}

/// What the island shows of Discord.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub status: Status,
    pub can: Can,
    pub call: Option<Call>,
    pub voice: Voice,
}

/// What the user wants of the thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Connect,
    Cancel,
    Disconnect,
    Press(Press),
    Stop,
}

/// What counts of everything the user wanted meanwhile: the end, or else
/// the last that is no button; none when there were only buttons.
fn wanted(asks: &[Ask]) -> Option<Ask> {
    if asks.contains(&Ask::Stop) {
        return Some(Ask::Stop);
    }
    asks.iter().rfind(|a| !matches!(a, Ask::Press(_))).copied()
}

/// How long it waits before it looks for Discord again, and after a line
/// that broke once, twice, and from then on (Discord takes two connections
/// a minute).
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    pub look: Duration,
    pub again: [Duration; 3],
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(5),
            again: [5, 30, 60].map(Duration::from_secs),
        }
    }
}

/// How long Discord may take to answer.
const ANSWER: Duration = Duration::from_secs(15);

/// What the client talks to and with.
pub struct Setup {
    /// The user's application.
    pub client_id: String,
    /// Discord's pipes, without their number.
    pub pipes: String,
    pub web: Arc<dyn Web>,
    pub vault: Arc<dyn Vault>,
    pub pace: Pace,
}

impl Setup {
    /// Discord itself, for the application `client_id`.
    pub fn new(client_id: &str) -> Self {
        Self {
            client_id: client_id.to_owned(),
            pipes: pipe::PREFIX.to_owned(),
            web: Arc::new(Servers),
            vault: Arc::new(Credentials),
            pace: Pace::default(),
        }
    }
}

/// What the thread and its owner share.
struct Shared {
    seen: Mutex<Seen>,
    messages: Mutex<VecDeque<Message>>,
    asks: Mutex<VecDeque<Ask>>,
    signal: Signal,
}

/// The connection, while it lives: dropping it ends the thread.
pub struct Client(Arc<Shared>);

impl Client {
    /// Starts it; `wake` runs on its thread after every change. None when
    /// Windows gives no thread.
    pub fn start(setup: Setup, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let shared = Arc::new(Shared {
            seen: Mutex::default(),
            messages: Mutex::default(),
            asks: Mutex::default(),
            signal: Signal::waker().ok()?,
        });
        let worker = Worker {
            setup,
            shared: Arc::clone(&shared),
            wake: Box::new(wake),
        };
        std::thread::Builder::new()
            .name("discord".into())
            .spawn(move || worker.run())
            .ok()?;
        Some(Self(shared))
    }

    pub fn seen(&self) -> Seen {
        self.0.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// The direct messages that came since it was last asked.
    pub fn messages(&self) -> Vec<Message> {
        self.0
            .messages
            .lock()
            .map(|mut m| m.drain(..).collect())
            .unwrap_or_default()
    }

    fn ask(&self, ask: Ask) {
        if let Ok(mut asks) = self.0.asks.lock() {
            asks.push_back(ask);
        }
        self.0.signal.set();
    }

    /// Signs in anew: Discord asks the user in a window of its own.
    pub fn connect(&self) {
        self.ask(Ask::Connect);
    }

    /// Gives up a sign-in under way.
    pub fn cancel(&self) {
        self.ask(Ask::Cancel);
    }

    /// Ends the sign-in and forgets it.
    pub fn disconnect(&self) {
        self.ask(Ask::Disconnect);
    }

    pub fn press(&self, press: Press) {
        self.ask(Ask::Press(press));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.ask(Ask::Stop);
    }
}

/// Why a line to Discord ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Stop,
    /// The user wants to sign in anew.
    Connect,
    Cancel,
    Disconnect,
    NoDiscord,
    Broken,
    SignedOut,
    Failed(Trouble),
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// An open line to Discord.
struct Line<'a> {
    pipe: Pipe,
    frames: Frames,
    count: u32,
    shared: &'a Shared,
}

impl Line<'_> {
    fn send(&mut self, op: Op, said: &Value) -> Result<(), End> {
        self.pipe.write(frame(op, said)).map_err(|_| End::Broken)
    }

    /// The next thing Discord says; none when `until` came first, or the
    /// user wants something (see [`Line::asks`]).
    fn hear(&mut self, until: Option<Instant>) -> Result<Option<Value>, End> {
        loop {
            while let Some((op, said)) = self.frames.take().map_err(|_| End::Broken)? {
                match op {
                    Op::Frame => return Ok(Some(said)),
                    Op::Ping => self.send(Op::Pong, &said)?,
                    Op::Close => {
                        return Err(match said["code"].as_i64() {
                            Some(4000) => End::Failed(Trouble::Application),
                            Some(4003) => End::SignedOut,
                            _ => End::Broken,
                        })
                    }
                    Op::Handshake | Op::Pong => {}
                }
            }
            let left = until.map(|u| u.saturating_duration_since(Instant::now()));
            match self.pipe.wait(&self.shared.signal, left) {
                Ok(Woken::Bytes(b)) => self.frames.push(&b),
                Ok(Woken::Signal | Woken::Time) => return Ok(None),
                Err(_) => return Err(End::Broken),
            }
        }
    }

    /// What the user wants: the presses; anything else ends the line.
    fn asks(&self) -> Result<Vec<Press>, End> {
        let asks: Vec<Ask> = self
            .shared
            .asks
            .lock()
            .map(|mut a| a.drain(..).collect())
            .unwrap_or_default();
        match wanted(&asks) {
            Some(Ask::Stop) => return Err(End::Stop),
            Some(Ask::Connect) => return Err(End::Connect),
            Some(Ask::Cancel) => return Err(End::Cancel),
            Some(Ask::Disconnect) => return Err(End::Disconnect),
            Some(Ask::Press(_)) | None => {}
        }
        Ok(asks
            .into_iter()
            .filter_map(|a| match a {
                Ask::Press(p) => Some(p),
                _ => None,
            })
            .collect())
    }

    /// Discord's answer to the command `cmd`; no answer in `for_` (none: it
    /// waits for the user) is a broken line.
    fn ask(&mut self, cmd: &str, args: Value, for_: Option<Duration>) -> Result<Value, End> {
        self.count += 1;
        let nonce = format!("s{}", self.count);
        self.send(
            Op::Frame,
            &json!({"cmd": cmd, "args": args, "nonce": nonce}),
        )?;
        let until = for_.map(|f| Instant::now() + f);
        loop {
            match self.hear(until)? {
                Some(v) if v["nonce"].as_str() == Some(&nonce) => return Ok(v),
                Some(_) => {}
                None => {
                    self.asks()?;
                }
            }
            if until.is_some_and(|u| Instant::now() >= u) {
                return Err(End::Broken);
            }
        }
    }
}

/// The code of an answer that is a refusal.
fn error(v: &Value) -> Option<i64> {
    (v["evt"].as_str() == Some("ERROR")).then(|| v["data"]["code"].as_i64().unwrap_or_default())
}

/// The token given is not good.
const BAD_TOKEN: i64 = 4009;

/// Ends the sign-in kept for `setup`'s application, here at once and at
/// Discord in its own time, and forgets the application's secret.
pub fn sign_out(setup: Setup) {
    if let Some(form) = forgotten(&setup) {
        std::thread::spawn(move || setup.web.revoke(&form));
    }
}

/// Forgets what is kept for the application; what ends the sign-in at
/// Discord, when there was one.
fn forgotten(setup: &Setup) -> Option<Form> {
    let form = tokens(setup).map(|t| application(setup).revoke(&t));
    setup.vault.forget(Kept::Tokens);
    setup.vault.forget(Kept::Secret);
    form
}

fn application(setup: &Setup) -> Application {
    Application {
        client: setup.client_id.clone(),
        secret: setup.vault.read(Kept::Secret),
    }
}

/// The sign-in kept, when it is this application's.
fn tokens(setup: &Setup) -> Option<Tokens> {
    let text = setup.vault.read(Kept::Tokens)?;
    let tokens: Tokens = serde_json::from_str(&text).ok()?;
    (tokens.client == setup.client_id).then_some(tokens)
}

/// Whether the user is signed in, connected or not.
pub fn signed_in(setup: &Setup) -> bool {
    tokens(setup).is_some()
}

struct Worker {
    setup: Setup,
    shared: Arc<Shared>,
    wake: Box<dyn Fn() + Send>,
}

impl Worker {
    fn show(&self, seen: Seen) {
        let changed = self.shared.seen.lock().is_ok_and(|mut s| {
            let changed = *s != seen;
            *s = seen;
            changed
        });
        if changed {
            (self.wake)();
        }
    }

    fn status(&self, status: Status) {
        self.show(Seen {
            status,
            ..Seen::default()
        });
    }

    fn application(&self) -> Application {
        application(&self.setup)
    }

    fn tokens(&self) -> Option<Tokens> {
        tokens(&self.setup)
    }

    fn keep(&self, tokens: &Tokens) {
        let kept = serde_json::to_string(tokens)
            .map_err(std::io::Error::other)
            .and_then(|text| self.setup.vault.write(Kept::Tokens, &text));
        if let Err(e) = kept {
            crate::log::error("discord", &e);
        }
    }

    fn forget(&self) {
        self.setup.vault.forget(Kept::Tokens);
    }

    /// Waits for the user, `for_` at most: what they want that is no
    /// button; none when the time passed.
    fn idle(&self, for_: Option<Duration>) -> Option<Ask> {
        let until = for_.map(|f| Instant::now() + f);
        loop {
            let asks: Vec<Ask> = self
                .shared
                .asks
                .lock()
                .map(|mut a| a.drain(..).collect())
                .unwrap_or_default();
            if let Some(wanted) = wanted(&asks) {
                return Some(wanted);
            }
            let left = until.map(|u| u.saturating_duration_since(Instant::now()));
            if left == Some(Duration::ZERO) {
                return None;
            }
            self.shared.signal.wait(left);
        }
    }

    fn run(self) {
        // The user pressed Connect, and has not signed in yet.
        let mut asked = false;
        // Lines that broke one after the other.
        let mut broken = 0;
        let mut pause = None;
        if self.tokens().is_none() {
            self.status(Status::SignedOut);
            pause = Some(None);
        }
        loop {
            if let Some(for_) = pause.take() {
                let end = match self.idle(for_) {
                    Some(Ask::Stop) => return,
                    Some(Ask::Connect) => Some(End::Connect),
                    Some(Ask::Cancel) => Some(End::Cancel),
                    Some(Ask::Disconnect) => Some(End::Disconnect),
                    Some(Ask::Press(_)) | None => None,
                };
                if let Some(end) = end {
                    pause = self.ended(end, &mut asked, &mut broken);
                    continue;
                }
            }
            let begun = Instant::now();
            let end = self.once(&mut asked);
            if begun.elapsed() > Duration::from_secs(60) {
                broken = 0;
            }
            if end == End::Stop {
                return;
            }
            pause = self.ended(end, &mut asked, &mut broken);
        }
    }

    /// What follows from `end`: how long it waits before the next line
    /// (none: not at all; some none: until the user wants something).
    fn ended(&self, end: End, asked: &mut bool, broken: &mut usize) -> Option<Option<Duration>> {
        let pace = self.setup.pace;
        match end {
            End::Stop => Some(None),
            End::Connect => {
                self.forget();
                *asked = true;
                *broken = 0;
                None
            }
            // The sign-in stays: it is tried again later.
            End::Cancel if self.tokens().is_some() => {
                *asked = false;
                self.status(Status::NoDiscord);
                Some(Some(pace.again[2]))
            }
            End::Cancel | End::SignedOut => {
                if end == End::SignedOut {
                    self.forget();
                }
                *asked = false;
                self.status(Status::SignedOut);
                Some(None)
            }
            End::Disconnect => {
                let form = forgotten(&self.setup);
                *asked = false;
                self.status(Status::SignedOut);
                if let Some(form) = form {
                    self.setup.web.revoke(&form);
                }
                Some(None)
            }
            End::NoDiscord => {
                self.status(Status::NoDiscord);
                Some(Some(pace.look))
            }
            End::Broken => {
                let wait = pace.again[(*broken).min(2)];
                *broken += 1;
                self.status(Status::NoDiscord);
                Some(Some(wait))
            }
            End::Failed(why) => {
                self.status(Status::Failed(why));
                *asked = false;
                // Another account may go, and the network come back.
                Some(self.tokens().is_some().then_some(pace.again[2]))
            }
        }
    }

    /// One line to Discord, from its pipe to its end.
    fn once(&self, asked: &mut bool) -> End {
        let there = (0..10).any(|n| pipe::there(&format!("{}{n}", self.setup.pipes)));
        if !there {
            return End::NoDiscord;
        }
        self.status(Status::Connecting);
        let (mut line, me) = match self.reach(*asked) {
            Ok(found) => found,
            Err(end) => return end,
        };
        let can = match self.enter(&mut line, &me, asked) {
            Ok(can) => can,
            Err(end) => return end,
        };
        *asked = false;
        match self.follow(&mut line, Session::new(&me, can)) {
            Ok(()) => End::Broken,
            Err(end) => end,
        }
    }

    /// The Discord that runs here, and who is signed in to it: the one the
    /// user signed in with when more than one runs.
    fn reach(&self, asked: bool) -> Result<(Line<'_>, String), End> {
        let wanted = self.tokens().map(|t| t.user).filter(|_| !asked);
        let mut end = End::NoDiscord;
        for n in 0..10 {
            let Some(pipe) = Pipe::open(&format!("{}{n}", self.setup.pipes)) else {
                continue;
            };
            if end == End::NoDiscord {
                end = End::Broken;
            }
            let mut line = Line {
                pipe,
                frames: Frames::default(),
                count: 0,
                shared: &self.shared,
            };
            match self.greet(&mut line) {
                Ok(me) => match &wanted {
                    Some(w) if !w.is_empty() && *w != me => end = End::Failed(Trouble::Account),
                    _ => return Ok((line, me)),
                },
                Err(End::Broken) => {}
                Err(other) => return Err(other),
            }
        }
        Err(end)
    }

    /// Says who VANTA is; who the user is to Discord.
    fn greet(&self, line: &mut Line) -> Result<String, End> {
        line.send(
            Op::Handshake,
            &json!({"v": 1, "client_id": self.setup.client_id}),
        )?;
        let until = Instant::now() + ANSWER;
        loop {
            match line.hear(Some(until))? {
                Some(v) if v["evt"].as_str() == Some("READY") => {
                    return Ok(v["data"]["user"]["id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned())
                }
                Some(_) => {}
                None => {
                    line.asks()?;
                    if Instant::now() >= until {
                        return Err(End::Broken);
                    }
                }
            }
        }
    }

    /// Signs in over `line`, with what is kept or, when the user `asked`,
    /// anew.
    fn enter(&self, line: &mut Line, me: &str, asked: &mut bool) -> Result<Can, End> {
        let mut renewed = false;
        loop {
            let mut tokens = match self.tokens() {
                Some(t) if t.old(now()) && !renewed => {
                    let new = self.renew(&t)?;
                    renewed = new.access != t.access;
                    new
                }
                Some(t) => t,
                None if *asked => self.authorize(line)?,
                None => return Err(End::SignedOut),
            };
            let said = line.ask(
                "AUTHENTICATE",
                json!({"access_token": tokens.access}),
                Some(ANSWER),
            )?;
            let Some(code) = error(&said) else {
                let user = said["data"]["user"]["id"].as_str().unwrap_or(me);
                if tokens.user != user {
                    user.clone_into(&mut tokens.user);
                    self.keep(&tokens);
                }
                return Ok(Can::of(&said["data"]["scopes"]));
            };
            // Not taken: renewed once. A new one not taken either ends the
            // sign-in, if it is the token Discord does not like.
            if renewed {
                return Err(if code == BAD_TOKEN {
                    End::SignedOut
                } else {
                    End::Broken
                });
            }
            if self.renew(&tokens)?.access == tokens.access {
                // The network is away, which says nothing about the token.
                return Err(End::Failed(Trouble::Offline));
            }
            renewed = true;
        }
    }

    /// New tokens for `old`; the old ones while the network is away and
    /// they are still good.
    fn renew(&self, old: &Tokens) -> Result<Tokens, End> {
        let form = self.application().renew(old);
        let said = self.setup.web.token(&form);
        let got = match &said {
            Ok((status, text)) => answer((*status, text), &old.client, Some(old), now()),
            Err(Offline) => Err(Refused::Busy),
        };
        match got {
            Ok(new) => {
                self.keep(&new);
                Ok(new)
            }
            Err(Refused::Busy) if !old.over(now()) => Ok(old.clone()),
            Err(Refused::Busy) => Err(End::Failed(Trouble::Offline)),
            // The sign-in waits until the user gives the secret.
            Err(Refused::Secret) => Err(End::Failed(Trouble::Secret)),
            Err(Refused::Code | Refused::Redirect) => Err(End::SignedOut),
        }
    }

    /// Discord asks the user; their yes comes back as a code, which is
    /// changed for tokens.
    fn authorize(&self, line: &mut Line) -> Result<Tokens, End> {
        let application = self.application();
        for redirect in [true, false] {
            let verifier = Verifier::new().ok_or(End::Failed(Trouble::Refused))?;
            self.status(Status::Asking);
            let said = line.ask(
                "AUTHORIZE",
                json!({
                    "client_id": application.client,
                    "scopes": SCOPES,
                    "code_challenge": verifier.challenge(),
                    "code_challenge_method": "S256",
                    "prompt": "none",
                }),
                None,
            )?;
            self.status(Status::Connecting);
            if let Some(code) = error(&said) {
                let why = said["data"]["message"].as_str().unwrap_or_default();
                return Err(End::Failed(match code {
                    4007 => Trouble::Application,
                    _ if why.to_ascii_lowercase().contains("redirect") => Trouble::Redirect,
                    _ => Trouble::Refused,
                }));
            }
            let code = said["data"]["code"].as_str().unwrap_or_default();
            let form = application.exchange(code, &verifier, redirect);
            let (status, text) = self
                .setup
                .web
                .token(&form)
                .map_err(|Offline| End::Failed(Trouble::Offline))?;
            match answer((status, &text), &application.client, None, now()) {
                Ok(tokens) => {
                    self.keep(&tokens);
                    return Ok(tokens);
                }
                // Some applications are refused with the address named: a
                // new code, without it.
                Err(Refused::Redirect) if redirect => {}
                Err(why) => {
                    return Err(End::Failed(match why {
                        Refused::Redirect => Trouble::Redirect,
                        Refused::Secret => Trouble::Secret,
                        Refused::Code => Trouble::Refused,
                        Refused::Busy => Trouble::Offline,
                    }))
                }
            }
        }
        Err(End::Failed(Trouble::Redirect))
    }

    /// Signed in: shows what Discord says until the line ends.
    fn follow(&self, line: &mut Line, mut session: Session) -> Result<(), End> {
        let first = session.begin();
        self.act(line, first)?;
        self.show_session(&session);
        loop {
            let out = match line.hear(None)? {
                Some(v) => session.said(&v, Instant::now()),
                None => {
                    let presses = match line.asks() {
                        // It came late: there is nothing to cancel now.
                        Err(End::Cancel) => Vec::new(),
                        other => other?,
                    };
                    presses
                        .into_iter()
                        .filter_map(|p| session.press(p))
                        .collect()
                }
            };
            let changed = self.act(line, out)?;
            if changed {
                self.show_session(&session);
            }
        }
    }

    fn show_session(&self, s: &Session) {
        self.show(Seen {
            status: Status::Connected,
            can: s.can,
            call: s.call.clone(),
            voice: s.voice,
        });
    }

    /// Does what follows from something said; whether what is shown
    /// changed.
    fn act(&self, line: &mut Line, out: Vec<Out>) -> Result<bool, End> {
        let mut changed = false;
        for o in out {
            match o {
                Out::Say(v) => line.send(Op::Frame, &v)?,
                Out::Changed => changed = true,
                Out::Message(m) => {
                    if let Ok(mut all) = self.shared.messages.lock() {
                        all.push_back(m);
                    }
                    (self.wake)();
                }
                Out::NotTaken => crate::log::info("discord did not take the button"),
                // The next line renews the token.
                Out::OldToken => return Err(End::Broken),
                Out::SignedOut => return Err(End::SignedOut),
            }
        }
        Ok(changed)
    }
}
