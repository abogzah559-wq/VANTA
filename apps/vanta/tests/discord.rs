//! VANTA and Discord, over a pipe of the test's own that speaks as
//! Discord's does (`support/fake_discord.rs`). No Discord, no network and
//! no Credential Manager is touched.

#![cfg(windows)]

#[path = "support/fake_discord.rs"]
mod fake;

use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use fake::{channel, message, person, pipes, setup, signed_in, until, Discord, FakeWeb, World, ME};
use serde_json::{json, Value};
use vanta::discord::call::{Press, Voice};
use vanta::discord::client::{self, Client, Seen, Status, Trouble};
use vanta::discord::vault::{InMemory, Kept, Vault};
use vanta::discord::wire::{frame, Op};

const ONE: &str = "300000000000000001";
const TWO: &str = "300000000000000002";
const ROOM: &str = "400000000000000001";
const OTHER: &str = "400000000000000002";

fn start(pipes: &str, web: &Arc<FakeWeb>, vault: &Arc<InMemory>) -> Client {
    Client::start(setup(pipes, web, vault), || {}).unwrap()
}

fn wait(c: &Client, what: &str, f: impl Fn(&Seen) -> bool) -> Seen {
    until(what, || f(&c.seen()));
    c.seen()
}

fn is(status: Status) -> impl Fn(&Seen) -> bool {
    move |s| s.status == status
}

/// The names in the call, and who of them speaks.
fn people(s: &Seen) -> Vec<(String, bool)> {
    let call = s.call.as_ref();
    call.map(|c| {
        c.people
            .iter()
            .map(|p| (p.name.clone(), p.speaking))
            .collect()
    })
    .unwrap_or_default()
}

fn named(names: &[(&str, bool)]) -> Vec<(String, bool)> {
    names.iter().map(|(n, s)| ((*n).to_owned(), *s)).collect()
}

/// A Discord the user is signed in to, and a client of it.
fn connected(world: World) -> (Discord, Client, Arc<FakeWeb>, Arc<InMemory>) {
    let pipes = pipes();
    let discord = Discord::start(&pipes, 0, world);
    let (web, vault) = (Arc::new(FakeWeb::default()), signed_in(1, ME));
    let client = start(&pipes, &web, &vault);
    wait(&client, "connected", is(Status::Connected));
    (discord, client, web, vault)
}

/// A data folder of this test's own, with what is logged in it.
struct Logs(std::path::PathBuf);

impl Logs {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("vanta-discord-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("VANTA_DATA_DIR", &dir);
        Self(dir)
    }

    fn text(&self) -> String {
        std::fs::read_to_string(vanta_core::debug::debug_log_path(&self.0)).unwrap_or_default()
    }
}

impl Drop for Logs {
    fn drop(&mut self) {
        std::env::remove_var("VANTA_DATA_DIR");
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn it_signs_in_once_and_keeps_it_out_of_sight() {
    let logs = Logs::new();
    let pipes = pipes();
    let discord = Discord::start(&pipes, 0, World::default());
    let (web, vault) = (Arc::new(FakeWeb::default()), Arc::new(InMemory::default()));
    web.tokens(1);
    let client = start(&pipes, &web, &vault);
    wait(&client, "nothing asked", is(Status::SignedOut));
    // Nothing is said to Discord before the user presses Connect.
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!((discord.lines(), discord.heard().len()), (0, 0));

    client.connect();
    wait(&client, "connected", is(Status::Connected));
    let asked = &discord.commands("AUTHORIZE")[0];
    assert_eq!(asked["client_id"], fake::CLIENT);
    let scopes = asked["scopes"].as_array().unwrap();
    for s in [
        "rpc",
        "rpc.voice.read",
        "rpc.voice.write",
        "rpc.notifications.read",
    ] {
        assert!(scopes.iter().any(|v| v == s), "{s}");
    }
    // The code was changed with the word its challenge came from, and with
    // no secret: the user gave none.
    let verifier = web.form(0, "code_verifier").unwrap();
    let hash = vanta::elevated::sha256(verifier.as_bytes());
    assert_eq!(asked["code_challenge"], URL_SAFE_NO_PAD.encode(hash));
    assert_eq!(web.form(0, "code").as_deref(), Some("code-1"));
    assert_eq!(
        web.form(0, "redirect_uri").as_deref(),
        Some("http://localhost")
    );
    assert_eq!(web.form(0, "client_secret"), None);
    assert!(vault.read(Kept::Tokens).unwrap().contains("refresh-1"));

    // The next start asks nobody anything.
    drop(client);
    let client = start(&pipes, &web, &vault);
    wait(&client, "connected again", is(Status::Connected));
    assert_eq!(discord.commands("AUTHORIZE").len(), 1);
    assert_eq!(web.forms.lock().unwrap().len(), 1);

    // Signing out ends it at Discord too, and forgets it here.
    client.disconnect();
    wait(&client, "signed out", is(Status::SignedOut));
    until("ended at Discord", || !web.ended.lock().unwrap().is_empty());
    assert_eq!(vault.read(Kept::Tokens), None);

    // Nothing of it is in VANTA's log.
    vanta::log::info("the end");
    let text = logs.text();
    assert!(text.contains("the end"), "no log was read");
    for secret in ["access-1", "refresh-1", "code-1", verifier.as_str()] {
        assert!(!text.contains(secret));
    }
}

/// The network is away, or something in between answers: the sign-in is
/// kept whatever Discord says meanwhile, and is good again afterwards.
#[test]
fn a_sign_in_outlives_a_network_that_is_away() {
    let pipes = pipes();
    let world = World {
        good: vec!["access-2".to_owned()],
        ..World::default()
    };
    let discord = Discord::start(&pipes, 0, world);
    let (web, vault) = (Arc::new(FakeWeb::default()), signed_in(1, ME));
    let client = start(&pipes, &web, &vault);
    let tries = || discord.commands("AUTHENTICATE").len();
    until("three tries without a network", || tries() >= 3);
    let offline = is(Status::Failed(Trouble::Offline));
    wait(&client, "offline", &offline);
    web.says(403, "<html>");
    web.says(429, "");
    until("the page in between", || {
        web.answers.lock().unwrap().is_empty()
    });
    wait(&client, "offline still", &offline);
    assert!(vault.read(Kept::Tokens).unwrap().contains("refresh-1"));
    web.tokens(2);
    wait(&client, "connected", is(Status::Connected));

    // The token ends while the line is open: renewed, not signed out.
    discord.world(|w| w.good = vec!["access-3".to_owned()]);
    web.tokens(3);
    discord.hang();
    until("the third", || {
        vault
            .read(Kept::Tokens)
            .is_some_and(|t| t.contains("access-3"))
    });
    wait(&client, "connected", is(Status::Connected));

    // The application is no public one: renewing needs its secret, and the
    // sign-in waits for it.
    discord.world(|w| w.good = vec!["access-4".to_owned()]);
    for _ in 0..40 {
        web.says(401, r#"{"error": "invalid_client"}"#);
    }
    discord.hang();
    wait(&client, "the secret", is(Status::Failed(Trouble::Secret)));
    vault.write(Kept::Secret, "hush").unwrap();
    {
        let mut answers = web.answers.lock().unwrap();
        answers.clear();
    }
    web.tokens(4);
    wait(&client, "connected", is(Status::Connected));
    assert_eq!(discord.commands("AUTHORIZE").len(), 0);
}

/// Everything the user wanted while it was busy: turned off it ends, and
/// nothing is left behind that signs in for nobody.
#[test]
fn it_ends_whatever_was_wanted_before() {
    let (discord, client, _, vault) = connected(World::default());
    client.connect();
    client.cancel();
    client.connect();
    drop(client);
    std::thread::sleep(Duration::from_millis(300));
    let lines = discord.lines();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(discord.lines(), lines, "a line nobody has");
    // At most the first of them was heard before the end.
    assert!(discord.commands("AUTHORIZE").len() <= 1);
    drop(vault);

    // A Cancel that comes when it is connected cancels nothing.
    let (discord, client, _, vault) = connected(World::default());
    client.cancel();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(client.seen().status, Status::Connected);
    assert_eq!(discord.lines(), 1);

    // Signing out takes the application's secret along.
    vault.write(Kept::Secret, "hush").unwrap();
    client.disconnect();
    wait(&client, "signed out", is(Status::SignedOut));
    assert_eq!(vault.read(Kept::Secret), None);
}

/// The application was changed, or its page is off: the sign-in ends
/// without a line to Discord.
#[test]
fn a_sign_in_ends_without_a_client_too() {
    let (web, vault) = (Arc::new(FakeWeb::default()), signed_in(1, ME));
    vault.write(Kept::Secret, "hush").unwrap();
    assert!(client::signed_in(&setup("", &web, &vault)));
    client::sign_out(setup("", &web, &vault));
    assert_eq!(vault.read(Kept::Tokens), None);
    assert_eq!(vault.read(Kept::Secret), None);
    until("ended at Discord", || !web.ended.lock().unwrap().is_empty());
    let forms = web.ended.lock().unwrap();
    let said = |k: &str| {
        forms[0]
            .iter()
            .find(|(n, _)| *n == k)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(said("token").as_deref(), Some("refresh-1"));
    assert_eq!(said("client_secret").as_deref(), Some("hush"));
}

#[test]
fn it_says_what_is_wrong_with_the_application() {
    let pipes = pipes();
    let discord = Discord::start(&pipes, 0, World::default());
    let (web, vault) = (Arc::new(FakeWeb::default()), Arc::new(InMemory::default()));
    let client = start(&pipes, &web, &vault);
    let failed = |why| is(Status::Failed(why));

    // The application is no public one: its secret is asked for.
    web.says(401, r#"{"error": "invalid_client"}"#);
    client.connect();
    wait(&client, "the secret", failed(Trouble::Secret));
    vault.write(Kept::Secret, "hush").unwrap();
    // The address is not entered, named or not.
    for _ in 0..2 {
        web.says(
            400,
            r#"{"error": "invalid_request", "error_description": "Invalid \"redirect_uri\" in request."}"#,
        );
    }
    client.connect();
    wait(&client, "the address", failed(Trouble::Redirect));
    assert_eq!(web.form(1, "client_secret").as_deref(), Some("hush"));
    assert!(web.form(1, "redirect_uri").is_some());
    assert!(web.form(2, "redirect_uri").is_none());
    // The user says no.
    discord.world(|w| w.asked = Err(5000));
    client.connect();
    wait(&client, "refused", failed(Trouble::Refused));
    // Discord itself says that the address is missing.
    discord.world(|w| w.why = "OAuth2 Error: invalid_request: Missing redirect_uri");
    client.connect();
    wait(&client, "no address", failed(Trouble::Redirect));
    // The network is away.
    discord.world(|w| w.asked = Ok("code-2".to_owned()));
    client.connect();
    wait(&client, "offline", failed(Trouble::Offline));
    // All is well in the end.
    web.tokens(1);
    client.connect();
    wait(&client, "connected", is(Status::Connected));

    // An id Discord does not know.
    let mut wrong = setup(&pipes, &web, &Arc::new(InMemory::default()));
    wrong.client_id = "1".to_owned();
    drop(client);
    let client = Client::start(wrong, || {}).unwrap();
    client.connect();
    wait(&client, "no such application", failed(Trouble::Application));
}

#[test]
fn a_token_that_ended_is_renewed_and_a_refused_one_signs_out() {
    let pipes = pipes();
    let discord = Discord::start(
        &pipes,
        0,
        World {
            good: vec!["access-2".to_owned()],
            ..World::default()
        },
    );
    let (web, vault) = (Arc::new(FakeWeb::default()), signed_in(1, ME));
    web.tokens(2);
    let client = start(&pipes, &web, &vault);
    wait(&client, "connected", is(Status::Connected));
    assert_eq!(web.form(0, "refresh_token").as_deref(), Some("refresh-1"));
    assert!(vault.read(Kept::Tokens).unwrap().contains("access-2"));

    // Later Discord takes neither: the user signs in again.
    discord.world(|w| w.good.clear());
    web.says(400, r#"{"error": "invalid_grant"}"#);
    discord.hang();
    wait(&client, "signed out", is(Status::SignedOut));
    assert_eq!(vault.read(Kept::Tokens), None);
}

#[test]
fn it_shows_who_is_in_the_call_and_who_speaks() {
    let room = channel(
        ROOM,
        "Lounge",
        &[person(ME, "Me"), person(ONE, "Noor"), person(TWO, "Sam")],
    );
    // In it before VANTA connected: since when is not known.
    let (discord, client, ..) = connected(World {
        channel: room,
        ..World::default()
    });
    let seen = wait(&client, "three people", |s| people(s).len() == 3);
    let call = seen.call.unwrap();
    assert_eq!(call.name, "Lounge");
    assert_eq!(call.since, None);
    let picture = call.people[1].picture.as_ref().unwrap();
    assert_eq!(picture.path(), format!("avatars/{ONE}/a{ONE}.png?size=128"));

    let speaks = |event: &str, who: &str, room: &str| {
        discord.tell(event, json!({"channel_id": room, "user_id": who}));
    };
    speaks("SPEAKING_START", ONE, ROOM);
    let all = named(&[("Me", false), ("Noor", true), ("Sam", false)]);
    wait(&client, "Noor speaks", |s| people(s) == all);
    speaks("SPEAKING_STOP", ONE, ROOM);
    speaks("SPEAKING_START", TWO, ROOM);
    let all = named(&[("Me", false), ("Noor", false), ("Sam", true)]);
    wait(&client, "Sam speaks", |s| people(s) == all);

    // Someone mutes, someone goes, someone comes.
    let mut muted = person(ONE, "Noor");
    muted["voice_state"]["self_mute"] = json!(true);
    discord.tell("VOICE_STATE_UPDATE", muted);
    wait(&client, "Noor is muted", |s| {
        s.call.as_ref().is_some_and(|c| c.people[1].muted)
    });
    discord.tell("VOICE_STATE_DELETE", person(TWO, "Sam"));
    discord.tell("VOICE_STATE_CREATE", person("300000000000000003", "Lee"));
    let all = named(&[("Me", false), ("Noor", false), ("Lee", false)]);
    wait(&client, "Lee came for Sam", |s| people(s) == all);

    // To another channel while someone speaks: nobody does there.
    speaks("SPEAKING_START", ONE, ROOM);
    discord.join(channel(
        OTHER,
        "Games",
        &[person(ME, "Me"), person(ONE, "Noor")],
    ));
    let all = named(&[("Me", false), ("Noor", false)]);
    let seen = wait(&client, "the other channel", |s| people(s) == all);
    assert!(seen.call.unwrap().since.is_some(), "joined just now");
    // What is late from the first one is nothing of this one's.
    speaks("SPEAKING_START", ONE, ROOM);
    speaks("SPEAKING_START", ME, OTHER);
    let all = named(&[("Me", true), ("Noor", false)]);
    wait(&client, "only Me", |s| people(s) == all);
    let gone = discord
        .heard()
        .iter()
        .filter(|v| v["cmd"] == "UNSUBSCRIBE" && v["args"]["channel_id"] == ROOM)
        .count();
    assert_eq!(gone, 5);

    discord.join(Value::Null);
    wait(&client, "no call", |s| s.call.is_none());
}

#[test]
fn its_buttons_are_discords() {
    let (discord, client, ..) = connected(World {
        channel: channel(ROOM, "Lounge", &[person(ME, "Me")]),
        ..World::default()
    });
    wait(&client, "the call", |s| people(s).len() == 1);
    client.press(Press::Mute(true));
    let on = Voice {
        mute: true,
        deaf: false,
    };
    wait(&client, "muted", |s| s.voice == on);
    client.press(Press::Deafen(true));
    wait(&client, "deafened", |s| s.voice.deaf);
    assert_eq!(
        discord.commands("SET_VOICE_SETTINGS"),
        [json!({"mute": true}), json!({"deaf": true})]
    );
    // Muted in Discord itself: it shows here.
    discord.tell(
        "VOICE_SETTINGS_UPDATE",
        json!({"mute": false, "deaf": false}),
    );
    wait(&client, "not muted", |s| s.voice == Voice::default());
    client.press(Press::Leave);
    wait(&client, "left", |s| s.call.is_none());
    assert_eq!(
        discord.commands("SELECT_VOICE_CHANNEL"),
        [json!({"channel_id": null})]
    );
}

#[test]
fn a_direct_message_comes_through_and_a_servers_does_not() {
    let (discord, client, ..) = connected(World {
        kinds: [(ROOM.to_owned(), 1), (OTHER.to_owned(), 0)].into(),
        ..World::default()
    });
    let got = std::cell::RefCell::new(Vec::new());
    let come = |n: usize| {
        until("a message", || {
            got.borrow_mut().extend(client.messages());
            got.borrow().len() >= n
        });
    };
    discord.tell(
        "NOTIFICATION_CREATE",
        message(OTHER, "1", "Noor (#general)", "Hi all"),
    );
    discord.tell(
        "NOTIFICATION_CREATE",
        message(ROOM, "2", "Noor", "Are you there?"),
    );
    come(1);
    // The same one again is not shown again; the channel is known by now.
    discord.tell(
        "NOTIFICATION_CREATE",
        message(ROOM, "2", "Noor", "Are you there?"),
    );
    discord.tell(
        "NOTIFICATION_CREATE",
        message(OTHER, "3", "Noor (#general)", "Hm"),
    );
    discord.tell("NOTIFICATION_CREATE", message(ROOM, "4", "Noor", "Call me"));
    come(2);
    std::thread::sleep(Duration::from_millis(80));
    got.borrow_mut().extend(client.messages());
    let texts: Vec<String> = got.borrow().iter().map(|m| m.text.clone()).collect();
    assert_eq!(texts, ["Are you there?", "Call me"]);
    assert_eq!(got.borrow()[0].name, "Noor");
    assert!(got.borrow()[0].picture.is_some());
    // Each channel was asked about once.
    assert_eq!(discord.commands("GET_CHANNEL").len(), 2);
}

#[test]
fn it_comes_back_when_discord_does() {
    let (discord, client, ..) = connected(World {
        channel: channel(ROOM, "Lounge", &[person(ME, "Me"), person(ONE, "Noor")]),
        ..World::default()
    });
    wait(&client, "the call", |s| people(s).len() == 2);
    // Discord updates itself in the middle of a word.
    let half = frame(Op::Frame, &json!({"cmd": "DISPATCH"}));
    discord.bytes(half[..9].to_vec());
    discord.hang();
    wait(&client, "the call again", |s| people(s).len() == 2);
    until("a second sign-in", || {
        discord.commands("AUTHENTICATE").len() >= 2
    });
    // A question is answered, and nonsense is a line that broke.
    discord.bytes(frame(Op::Ping, &json!({"n": 7})));
    until("an answer", || discord.pongs() == [json!({"n": 7})]);
    discord.bytes(vec![9; 64]);
    until("a third sign-in", || {
        discord.commands("AUTHENTICATE").len() >= 3
    });
    wait(&client, "the call still", |s| people(s).len() == 2);
    // It is closed: nothing of the call stays.
    drop(discord);
    let seen = wait(&client, "closed", is(Status::NoDiscord));
    assert_eq!(seen.call, None);
}

#[test]
fn of_two_discords_it_takes_the_users() {
    let pipes = pipes();
    let other = Discord::start(
        &pipes,
        0,
        World {
            me: "200000000000000002".to_owned(),
            ..World::default()
        },
    );
    let (web, vault) = (Arc::new(FakeWeb::default()), signed_in(1, ME));
    let client = start(&pipes, &web, &vault);
    // Only another account's is there.
    wait(
        &client,
        "another account",
        is(Status::Failed(Trouble::Account)),
    );
    let mine = Discord::start(&pipes, 1, World::default());
    wait(&client, "connected", is(Status::Connected));
    assert!(other.heard().is_empty(), "nothing was said to the other");
    assert_eq!(mine.commands("AUTHENTICATE").len(), 1);
}

/// By hand, in a machine of its own: a Discord for the installed VANTA, on
/// Discord's own pipe and with a sign-in in Windows' Credential Manager. A
/// call comes, its people speak in turn, a message comes, the call ends,
/// and so on until the time is over (`VANTA_FAKE_DISCORD`, seconds); the
/// sign-in is taken away then. VANTA's Client ID is `fake::CLIENT`.
#[test]
#[ignore = "by hand: stands in for Discord on its own pipe"]
fn it_stands_in_for_discord() {
    let Some(secs) = std::env::var("VANTA_FAKE_DISCORD")
        .ok()
        .and_then(|s| s.parse().ok())
    else {
        panic!("VANTA_FAKE_DISCORD is not set: this is for a test machine");
    };
    let kept = signed_in(1, ME).read(Kept::Tokens).unwrap();
    let vault = vanta::discord::vault::Credentials;
    vault.write(Kept::Tokens, &kept).unwrap();
    let discord = Discord::start(
        vanta::discord::pipe::PREFIX,
        0,
        World {
            kinds: [(OTHER.to_owned(), 1)].into(),
            ..World::default()
        },
    );
    let begun = std::time::Instant::now();
    let end = Duration::from_secs(secs);
    let rest = |s: f32| std::thread::sleep(Duration::from_secs_f32(s));
    let names = [
        (ME, "Alex"),
        (ONE, "Noor"),
        (TWO, "Sam"),
        ("300000000000000003", "Mia"),
    ];
    let mut n = 0u64;
    while begun.elapsed() < end {
        rest(8.0);
        let people: Vec<Value> = names.iter().map(|(id, name)| person(id, name)).collect();
        discord.join(channel(ROOM, "Lounge", &people));
        for turn in 0..12 {
            let who = json!({"channel_id": ROOM, "user_id": names[turn % 4].0});
            discord.tell("SPEAKING_START", who.clone());
            rest(1.4);
            discord.tell("SPEAKING_STOP", who);
            rest(0.3);
        }
        n += 1;
        let id = (500_000_000_000_000_000 + n).to_string();
        discord.tell(
            "NOTIFICATION_CREATE",
            message(OTHER, &id, "Noor", "Are you joining the next round?"),
        );
        rest(8.0);
        discord.join(Value::Null);
    }
    println!("heard: {:?}", discord.heard().len());
    vault.forget(Kept::Tokens);
}
