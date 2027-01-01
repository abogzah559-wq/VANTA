//! A Discord that speaks its local RPC on a pipe of the test's own: it
//! greets, asks (the test answers for the user), lets in, says which voice
//! channel the user is in, and passes on whatever the test has it say. The
//! pipe's name is not Discord's: one that runs on this PC is left alone.

#![allow(unsafe_code, dead_code)]

use std::collections::{HashMap, VecDeque};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use vanta::discord::client::{Pace, Setup};
use vanta::discord::pipe::{Pipe, Signal, Woken};
use vanta::discord::vault::{InMemory, Kept, Vault};
use vanta::discord::web::{Form, Offline, Web};
use vanta::discord::wire::{frame, Frames, Op};
use windows::core::HSTRING;
use windows::Win32::Foundation::{ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// The user's application, as the tests have it.
pub const CLIENT: &str = "100000000000000001";
/// The user.
pub const ME: &str = "200000000000000001";

/// How the fake answers, changed by the test at any time.
#[derive(Clone)]
pub struct World {
    pub me: String,
    /// The tokens it lets in.
    pub good: Vec<String>,
    /// What the user answers when asked: a code, or an error's number.
    pub asked: Result<String, i64>,
    /// What an error says with its number.
    pub why: &'static str,
    pub scopes: Vec<&'static str>,
    /// The channel the user is in, as GET_SELECTED_VOICE_CHANNEL has it.
    pub channel: Value,
    /// Each channel's kind.
    pub kinds: HashMap<String, i64>,
    pub voice: Value,
}

impl Default for World {
    fn default() -> Self {
        Self {
            me: ME.to_owned(),
            good: vec!["access-1".to_owned()],
            asked: Ok("code-1".to_owned()),
            why: "no",
            scopes: vec![
                "rpc",
                "rpc.voice.read",
                "rpc.voice.write",
                "rpc.notifications.read",
                "identify",
            ],
            channel: Value::Null,
            kinds: HashMap::new(),
            voice: json!({"mute": false, "deaf": false}),
        }
    }
}

enum Order {
    Say(Vec<u8>),
    /// The line breaks, as when Discord restarts.
    Hang,
    Stop,
}

struct Inner {
    world: Mutex<World>,
    heard: Mutex<Vec<Value>>,
    /// The lines taken, and the answers to its questions.
    lines: AtomicU32,
    pongs: Mutex<Vec<Value>>,
    orders: Mutex<VecDeque<Order>>,
    signal: Signal,
}

/// The fake, until it is dropped.
pub struct Discord {
    inner: Arc<Inner>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// A pipe's name of this test's own, without its number.
pub fn pipes() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let prefix = "//./pipe/".replace('/', "\\");
    format!("{prefix}vanta-test-{}-{n}-", std::process::id())
}

/// A server's end of the pipe `name`, once someone opens it; none when the
/// fake is to stop.
fn accept(name: &str, inner: &Inner) -> Option<Pipe> {
    // SAFETY: a pipe of this test's own name; its handle is ours.
    let handle = unsafe {
        let h = CreateNamedPipeW(
            &HSTRING::from(name),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            // The end before this one lives until the client let go of it.
            PIPE_UNLIMITED_INSTANCES,
            64 * 1024,
            64 * 1024,
            0,
            None,
        );
        assert!(!h.is_invalid(), "{}", std::io::Error::last_os_error());
        OwnedHandle::from_raw_handle(h.0)
    };
    let raw = HANDLE(handle.as_raw_handle());
    // SAFETY: the event and the OVERLAPPED outlive the connection's wait;
    // it is taken back before they go.
    unsafe {
        let event = CreateEventW(None, true, false, None).unwrap();
        let _event = OwnedHandle::from_raw_handle(event.0);
        let mut over = OVERLAPPED {
            hEvent: event,
            ..Default::default()
        };
        match ConnectNamedPipe(raw, Some(&mut over)) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                while WaitForSingleObject(event, 10).0 != 0 {
                    let stop = {
                        let orders = inner.orders.lock().unwrap();
                        orders.iter().any(|o| matches!(o, Order::Stop))
                    };
                    if stop {
                        let _ = CancelIoEx(raw, Some(&over));
                        let mut n = 0;
                        let _ = GetOverlappedResult(raw, &over, &mut n, true);
                        return None;
                    }
                }
            }
            Err(e) => panic!("{e}"),
        }
    }
    Some(Pipe::of(handle).unwrap())
}

impl Discord {
    /// A Discord at number `n` of `pipes`.
    pub fn start(pipes: &str, n: u32, world: World) -> Self {
        let inner = Arc::new(Inner {
            world: Mutex::new(world),
            heard: Mutex::default(),
            lines: AtomicU32::new(0),
            pongs: Mutex::default(),
            orders: Mutex::default(),
            signal: Signal::waker().unwrap(),
        });
        let name = format!("{pipes}{n}");
        let shared = Arc::clone(&inner);
        let thread = std::thread::spawn(move || {
            while let Some(pipe) = accept(&name, &shared) {
                if serve(pipe, &shared) {
                    return;
                }
            }
        });
        Self {
            inner,
            thread: Some(thread),
        }
    }

    pub fn world(&self, change: impl FnOnce(&mut World)) {
        change(&mut self.inner.world.lock().unwrap());
    }

    fn order(&self, order: Order) {
        self.inner.orders.lock().unwrap().push_back(order);
        self.inner.signal.set();
    }

    /// It tells the event `event`.
    pub fn tell(&self, event: &str, data: Value) {
        let said = json!({"cmd": "DISPATCH", "evt": event, "data": data, "nonce": null});
        self.order(Order::Say(frame(Op::Frame, &said)));
    }

    /// These bytes come over the pipe as they are.
    pub fn bytes(&self, bytes: Vec<u8>) {
        self.order(Order::Say(bytes));
    }

    /// The line breaks; the next one is taken.
    pub fn hang(&self) {
        self.order(Order::Hang);
    }

    /// Everything said to it.
    pub fn heard(&self) -> Vec<Value> {
        self.inner.heard.lock().unwrap().clone()
    }

    /// How often someone said hello.
    pub fn lines(&self) -> u32 {
        self.inner.lines.load(Ordering::Relaxed)
    }

    /// What its questions were answered with.
    pub fn pongs(&self) -> Vec<Value> {
        self.inner.pongs.lock().unwrap().clone()
    }

    /// The commands `cmd` said to it: their arguments.
    pub fn commands(&self, cmd: &str) -> Vec<Value> {
        self.heard()
            .into_iter()
            .filter(|v| v["cmd"].as_str() == Some(cmd))
            .map(|v| v["args"].clone())
            .collect()
    }

    /// The user goes to `channel` (see [`channel`]; null: leaves).
    pub fn join(&self, channel: Value) {
        let id = channel["id"].clone();
        self.world(|w| w.channel = channel);
        self.tell(
            "VOICE_CHANNEL_SELECT",
            json!({"channel_id": id, "guild_id": null}),
        );
    }
}

impl Drop for Discord {
    fn drop(&mut self) {
        self.order(Order::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Serves one line; whether the fake is to stop.
fn serve(mut pipe: Pipe, inner: &Inner) -> bool {
    let mut frames = Frames::default();
    loop {
        loop {
            let order = inner.orders.lock().unwrap().pop_front();
            match order {
                Some(Order::Say(bytes)) => {
                    let _ = pipe.write(bytes);
                }
                Some(Order::Hang) => return false,
                Some(Order::Stop) => return true,
                None => break,
            }
        }
        match pipe.wait(&inner.signal, None) {
            Ok(Woken::Bytes(b)) => frames.push(&b),
            Ok(_) => continue,
            Err(_) => return false,
        }
        while let Some((op, said)) = frames.take().unwrap() {
            for answer in answers(op, &said, inner) {
                if pipe.write(answer).is_err() {
                    return false;
                }
            }
        }
    }
}

fn answers(op: Op, said: &Value, inner: &Inner) -> Vec<Vec<u8>> {
    let mut world = inner.world.lock().unwrap();
    if op == Op::Handshake {
        inner.lines.fetch_add(1, Ordering::Relaxed);
        if said["client_id"].as_str() != Some(CLIENT) {
            let why = json!({"code": 4000, "message": "Invalid Client ID"});
            return vec![frame(Op::Close, &why)];
        }
        let ready = json!({
            "cmd": "DISPATCH", "evt": "READY", "nonce": null,
            "data": {"v": 1, "user": {"id": world.me, "username": "me"}},
        });
        return vec![frame(Op::Frame, &ready)];
    }
    if op == Op::Pong {
        inner.pongs.lock().unwrap().push(said.clone());
    }
    if op != Op::Frame {
        return Vec::new();
    }
    inner.heard.lock().unwrap().push(said.clone());
    let cmd = said["cmd"].as_str().unwrap_or_default().to_owned();
    let args = &said["args"];
    let ok = |data: Value| json!({"cmd": cmd, "data": data, "evt": null, "nonce": said["nonce"]});
    let no = |code: i64| {
        json!({
            "cmd": cmd, "evt": "ERROR", "nonce": said["nonce"],
            "data": {"code": code, "message": world.why},
        })
    };
    let mut after = Vec::new();
    let answer = match cmd.as_str() {
        "AUTHORIZE" => match &world.asked {
            Ok(code) => ok(json!({ "code": code })),
            Err(code) => no(*code),
        },
        "AUTHENTICATE" => {
            let token = args["access_token"].as_str().unwrap_or_default();
            if world.good.iter().any(|g| g == token) {
                ok(json!({
                    "user": {"id": world.me, "username": "me"},
                    "scopes": world.scopes,
                }))
            } else {
                no(4009)
            }
        }
        "GET_SELECTED_VOICE_CHANNEL" => ok(world.channel.clone()),
        "GET_VOICE_SETTINGS" => ok(world.voice.clone()),
        "GET_CHANNEL" => {
            let id = args["channel_id"].as_str().unwrap_or_default();
            match world.kinds.get(id) {
                Some(kind) => ok(json!({"id": id, "type": kind})),
                None => no(4005),
            }
        }
        "SET_VOICE_SETTINGS" => {
            for k in ["mute", "deaf"] {
                if args[k].is_boolean() {
                    world.voice[k] = args[k].clone();
                }
            }
            after.push(json!({
                "cmd": "DISPATCH", "evt": "VOICE_SETTINGS_UPDATE",
                "data": world.voice, "nonce": null,
            }));
            ok(world.voice.clone())
        }
        "SELECT_VOICE_CHANNEL" => {
            world.channel = Value::Null;
            after.push(json!({
                "cmd": "DISPATCH", "evt": "VOICE_CHANNEL_SELECT",
                "data": {"channel_id": null}, "nonce": null,
            }));
            ok(Value::Null)
        }
        _ => ok(json!({ "evt": said["evt"] })),
    };
    std::iter::once(answer)
        .chain(after)
        .map(|v| frame(Op::Frame, &v))
        .collect()
}

/// Someone in a voice channel.
pub fn person(id: &str, name: &str) -> Value {
    json!({
        "nick": name,
        "user": {"id": id, "username": name, "avatar": format!("a{id}")},
        "voice_state": {
            "mute": false, "deaf": false, "self_mute": false, "self_deaf": false,
            "suppress": false,
        },
    })
}

/// A voice channel with `people` in it.
pub fn channel(id: &str, name: &str, people: &[Value]) -> Value {
    json!({"id": id, "name": name, "type": 2, "voice_states": people})
}

/// A message as NOTIFICATION_CREATE has it.
pub fn message(channel: &str, id: &str, from: &str, text: &str) -> Value {
    json!({
        "channel_id": channel,
        "title": from,
        "body": text,
        "message": {
            "id": id,
            "content": text,
            "author": {"id": "300000000000000009", "username": from, "avatar": "abc"},
        },
    })
}

/// Discord's servers, as the test has them answer.
#[derive(Default)]
pub struct FakeWeb {
    /// The answers to come, in order; then none (offline).
    pub answers: Mutex<VecDeque<(u16, String)>>,
    pub forms: Mutex<Vec<Form>>,
    pub ended: Mutex<Vec<Form>>,
    pub asked: Mutex<Vec<String>>,
    /// The pictures' bytes, each person's by their id's last digit; none:
    /// nobody has one.
    pub pictures: Mutex<Vec<Vec<u8>>>,
}

impl FakeWeb {
    pub fn says(&self, status: u16, text: &str) {
        self.answers
            .lock()
            .unwrap()
            .push_back((status, text.to_owned()));
    }

    /// Tokens number `n`, good for a week.
    pub fn tokens(&self, n: u32) {
        self.says(
            200,
            &json!({
                "access_token": format!("access-{n}"),
                "refresh_token": format!("refresh-{n}"),
                "token_type": "Bearer",
                "expires_in": 604_800,
                "scope": "rpc identify",
            })
            .to_string(),
        );
    }

    pub fn form(&self, n: usize, field: &str) -> Option<String> {
        let forms = self.forms.lock().unwrap();
        let (_, v) = forms.get(n)?.iter().find(|(k, _)| *k == field)?;
        Some(v.clone())
    }
}

impl Web for FakeWeb {
    fn token(&self, form: &Form) -> Result<(u16, String), Offline> {
        self.forms.lock().unwrap().push(form.clone());
        self.answers.lock().unwrap().pop_front().ok_or(Offline)
    }

    fn revoke(&self, form: &Form) {
        self.ended.lock().unwrap().push(form.clone());
    }

    fn picture(&self, path: &str) -> Option<Vec<u8>> {
        self.asked.lock().unwrap().push(path.to_owned());
        let pictures = self.pictures.lock().unwrap();
        let id = path.split('/').nth(1).unwrap_or_default();
        let digit = id.chars().next_back().and_then(|c| c.to_digit(10))?;
        pictures
            .get(digit as usize % pictures.len().max(1))
            .cloned()
    }
}

/// What a client of `pipes` is made with, in no hurry and no wait.
pub fn setup(pipes: &str, web: &Arc<FakeWeb>, vault: &Arc<InMemory>) -> Setup {
    Setup {
        client_id: CLIENT.to_owned(),
        pipes: pipes.to_owned(),
        web: Arc::clone(web) as Arc<dyn Web>,
        vault: Arc::clone(vault) as Arc<dyn Vault>,
        pace: Pace {
            look: Duration::from_millis(40),
            again: [Duration::from_millis(40); 3],
        },
    }
}

/// A vault that holds tokens number `n`, signed in as `user`.
pub fn signed_in(n: u32, user: &str) -> Arc<InMemory> {
    let vault = Arc::new(InMemory::default());
    let ends = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 604_800;
    let tokens = json!({
        "access": format!("access-{n}"),
        "refresh": format!("refresh-{n}"),
        "ends": ends,
        "client": CLIENT,
        "user": user,
    });
    vault.write(Kept::Tokens, &tokens.to_string()).unwrap();
    vault
}

/// Waits until `f` is so.
pub fn until(what: &str, f: impl Fn() -> bool) {
    let begun = Instant::now();
    while !f() {
        assert!(begun.elapsed() < Duration::from_secs(10), "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
