//! What Discord says once VANTA is let in, made into what the island
//! shows: the call the user is in, who is in it and who speaks, their own
//! microphone, and direct messages. Nothing here reads or writes: it takes
//! what was said and answers with what to say next.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use serde_json::{json, Value};

/// A picture on Discord's picture host.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture(String);

impl Picture {
    /// The picture of `user`: their own, or the one Discord gives someone
    /// without.
    pub fn of(user: &Value) -> Option<Self> {
        let id = digits(&user["id"])?;
        if let Some(hash) = user["avatar"].as_str() {
            if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return Some(Self(format!("avatars/{id}/{hash}.png?size=128")));
            }
        }
        let old = user["discriminator"]
            .as_str()
            .and_then(|d| d.parse::<u64>().ok())
            .filter(|d| *d != 0);
        let n = match old {
            Some(d) => d % 5,
            None => (id.parse::<u64>().ok()? >> 22) % 6,
        };
        Some(Self(format!("embed/avatars/{n}.png")))
    }

    /// Where it is on the host.
    pub fn path(&self) -> &str {
        &self.0
    }
}

/// An id of Discord's: digits.
fn digits(v: &Value) -> Option<String> {
    let text = v.as_str()?;
    (!text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.to_owned())
}

/// The first of `names` that says something.
fn first(names: &[&Value]) -> String {
    names
        .iter()
        .filter_map(|v| v.as_str())
        .map(str::trim)
        .find(|n| !n.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// A message's text as the one line it is shown in, its start when it is a
/// long one.
fn line(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(LINE) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

/// Someone in the call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub picture: Option<Picture>,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
}

impl Person {
    fn of(state: &Value) -> Option<Self> {
        let user = &state["user"];
        let on = |k: &str| state["voice_state"][k].as_bool().unwrap_or(false);
        Some(Self {
            id: digits(&user["id"])?,
            name: first(&[&state["nick"], &user["global_name"], &user["username"]]),
            picture: Picture::of(user),
            muted: on("mute") || on("self_mute") || on("suppress"),
            deafened: on("deaf") || on("self_deaf"),
            speaking: false,
        })
    }
}

/// The call the user is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    channel: String,
    /// The channel's name; empty for a call with one person.
    pub name: String,
    pub people: Vec<Person>,
    /// When the user joined; none when they were in it before VANTA
    /// connected (Discord does not say since when).
    pub since: Option<Instant>,
}

impl Call {
    /// A made-up one, for a preview.
    pub fn sample(people: Vec<Person>, since: Option<Instant>) -> Self {
        Self {
            channel: String::new(),
            name: String::new(),
            people,
            since,
        }
    }
}

/// The user's own microphone and headphones, as Discord has them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voice {
    pub mute: bool,
    pub deaf: bool,
}

/// A direct message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub name: String,
    pub text: String,
    pub picture: Option<Picture>,
}

/// What the user let VANTA do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub hear_call: bool,
    pub press: bool,
    pub messages: bool,
}

impl Can {
    /// From the scopes of the answer to AUTHENTICATE.
    pub fn of(scopes: &Value) -> Self {
        let has = |s: &str| {
            scopes
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(s)))
        };
        let rpc = has("rpc");
        Self {
            hear_call: rpc || has("rpc.voice.read"),
            press: rpc || has("rpc.voice.write"),
            messages: rpc && has("rpc.notifications.read"),
        }
    }
}

/// A button of the island's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Mute(bool),
    Deafen(bool),
    Leave,
}

/// What follows from something said.
#[derive(Debug, PartialEq)]
pub enum Out {
    /// To be sent.
    Say(Value),
    /// The call, its people or the microphone are others now.
    Changed,
    Message(Message),
    /// Discord did not take the last button (another program holds the
    /// voice settings).
    NotTaken,
    /// The token ended while the line was open.
    OldToken,
    /// The sign-in is not good any more.
    SignedOut,
}

/// What an answer is to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asked {
    Call,
    Voice,
    /// What kind of channel this is.
    Kind(String),
    Press,
    Event,
}

/// The events of one channel.
const OF_CHANNEL: [&str; 5] = [
    "VOICE_STATE_CREATE",
    "VOICE_STATE_UPDATE",
    "VOICE_STATE_DELETE",
    "SPEAKING_START",
    "SPEAKING_STOP",
];

/// Messages held until their channel's kind is known, and the messages
/// remembered so none shows twice.
const HELD: usize = 20;
const REMEMBERED: usize = 50;

/// The characters of a message that are shown.
const LINE: usize = 200;

/// A conversation with Discord after the sign-in.
#[derive(Default)]
pub struct Session {
    me: String,
    pub can: Can,
    pub call: Option<Call>,
    pub voice: Voice,
    /// Who speaks, listed or not yet.
    speaking: HashSet<String>,
    asked: HashMap<String, Asked>,
    count: u64,
    /// Whether a channel is a direct message's.
    direct: HashMap<String, bool>,
    held: Vec<(String, Message)>,
    seen: VecDeque<String>,
}

impl Session {
    /// For the user `me`, who let VANTA do `can`.
    pub fn new(me: &str, can: Can) -> Self {
        Self {
            me: me.to_owned(),
            can,
            ..Self::default()
        }
    }

    fn ask(&mut self, what: Asked, mut said: Value) -> Out {
        self.count += 1;
        let nonce = format!("v{}", self.count);
        said["nonce"] = json!(nonce);
        self.asked.insert(nonce, what);
        Out::Say(said)
    }

    fn subscribe(&mut self, cmd: &str, event: &str, args: Value) -> Out {
        self.ask(
            Asked::Event,
            json!({"cmd": cmd, "evt": event, "args": args}),
        )
    }

    fn ask_call(&mut self) -> Out {
        self.ask(
            Asked::Call,
            json!({"cmd": "GET_SELECTED_VOICE_CHANNEL", "args": {}}),
        )
    }

    fn ask_voice(&mut self) -> Out {
        self.ask(
            Asked::Voice,
            json!({"cmd": "GET_VOICE_SETTINGS", "args": {}}),
        )
    }

    /// The first things to say: what to be told from now on, then how it
    /// stands.
    pub fn begin(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if self.can.messages {
            out.push(self.subscribe("SUBSCRIBE", "NOTIFICATION_CREATE", json!({})));
        }
        if self.can.hear_call {
            for event in ["VOICE_CHANNEL_SELECT", "VOICE_SETTINGS_UPDATE"] {
                out.push(self.subscribe("SUBSCRIBE", event, json!({})));
            }
            out.push(self.ask_voice());
            out.push(self.ask_call());
        }
        out
    }

    /// The user pressed a button.
    pub fn press(&mut self, press: Press) -> Option<Out> {
        if !self.can.press {
            return None;
        }
        let said = match press {
            // Nobody is heard by someone they do not hear: both go, as
            // Discord's own button has it.
            Press::Mute(false) if self.voice.deaf => {
                json!({"cmd": "SET_VOICE_SETTINGS", "args": {"mute": false, "deaf": false}})
            }
            Press::Mute(on) => json!({"cmd": "SET_VOICE_SETTINGS", "args": {"mute": on}}),
            Press::Deafen(on) => json!({"cmd": "SET_VOICE_SETTINGS", "args": {"deaf": on}}),
            Press::Leave => {
                json!({"cmd": "SELECT_VOICE_CHANNEL", "args": {"channel_id": null}})
            }
        };
        Some(self.ask(Asked::Press, said))
    }

    /// Discord said `v` at `now`.
    pub fn said(&mut self, v: &Value, now: Instant) -> Vec<Out> {
        let data = &v["data"];
        let event = v["evt"].as_str().unwrap_or_default();
        if v["cmd"].as_str() == Some("DISPATCH") {
            return self.told(event, data, now);
        }
        let Some(asked) = v["nonce"].as_str().and_then(|n| self.asked.remove(n)) else {
            return Vec::new();
        };
        if event == "ERROR" {
            return self.refused(asked, data["code"].as_i64().unwrap_or_default());
        }
        match asked {
            Asked::Call => self.stands(data),
            Asked::Voice => self.voice_is(data),
            Asked::Kind(channel) => self.kind_is(channel, data["type"].as_i64()),
            Asked::Press | Asked::Event => Vec::new(),
        }
    }

    fn refused(&mut self, asked: Asked, code: i64) -> Vec<Out> {
        // 4006: not let in; 4009: the token is not good.
        if code == 4009 {
            return vec![Out::OldToken];
        }
        if code == 4006 && asked == Asked::Call {
            return vec![Out::SignedOut];
        }
        match asked {
            // Who is in it is not known: no call without people is shown.
            Asked::Call => self.left(),
            Asked::Press => vec![Out::NotTaken, self.ask_voice()],
            Asked::Kind(channel) => self.kind_is(channel, None),
            _ => Vec::new(),
        }
    }

    fn told(&mut self, event: &str, data: &Value, now: Instant) -> Vec<Out> {
        let who = || digits(&data["user"]["id"]);
        match event {
            "VOICE_CHANNEL_SELECT" => match digits(&data["channel_id"]) {
                Some(channel) => self.joined(channel, Some(now)),
                None => self.left(),
            },
            "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
                let Some(mut p) = Person::of(data) else {
                    return Vec::new();
                };
                p.speaking = self.speaking.contains(&p.id);
                let Some(call) = &mut self.call else {
                    return Vec::new();
                };
                match call.people.iter_mut().find(|o| o.id == p.id) {
                    Some(old) if *old == p => return Vec::new(),
                    Some(old) => *old = p,
                    None => call.people.push(p),
                }
                vec![Out::Changed]
            }
            "VOICE_STATE_DELETE" => {
                let Some(id) = who() else {
                    return Vec::new();
                };
                self.speaking.remove(&id);
                if let Some(call) = &mut self.call {
                    call.people.retain(|p| p.id != id);
                }
                let mut out = vec![Out::Changed];
                // The user left, or was moved to another channel.
                if id == self.me {
                    out.push(self.ask_call());
                }
                out
            }
            "SPEAKING_START" | "SPEAKING_STOP" => {
                let Some(call) = &mut self.call else {
                    return Vec::new();
                };
                let elsewhere = digits(&data["channel_id"]).is_some_and(|c| c != call.channel);
                let Some(id) = digits(&data["user_id"]).filter(|_| !elsewhere) else {
                    return Vec::new();
                };
                let on = event == "SPEAKING_START";
                if on {
                    self.speaking.insert(id.clone());
                } else {
                    self.speaking.remove(&id);
                }
                match call.people.iter_mut().find(|p| p.id == id) {
                    Some(p) if p.speaking != on => {
                        p.speaking = on;
                        vec![Out::Changed]
                    }
                    _ => Vec::new(),
                }
            }
            "VOICE_SETTINGS_UPDATE" => {
                if data["mute"].is_boolean() && data["deaf"].is_boolean() {
                    self.voice_is(data)
                } else {
                    vec![self.ask_voice()]
                }
            }
            "NOTIFICATION_CREATE" => self.notified(data),
            _ => Vec::new(),
        }
    }

    fn voice_is(&mut self, data: &Value) -> Vec<Out> {
        let on = |k: &str| data[k].as_bool().unwrap_or(false);
        let voice = Voice {
            mute: on("mute"),
            deaf: on("deaf"),
        };
        if std::mem::replace(&mut self.voice, voice) == voice {
            Vec::new()
        } else {
            vec![Out::Changed]
        }
    }

    /// The user is in `channel` now: its events are asked for first, then
    /// who is in it, so nobody who comes in between is missed.
    fn joined(&mut self, channel: String, since: Option<Instant>) -> Vec<Out> {
        if self.call.as_ref().is_some_and(|c| c.channel == channel) {
            return Vec::new();
        }
        let mut out = self.out_of_call();
        for event in OF_CHANNEL {
            out.push(self.subscribe("SUBSCRIBE", event, json!({"channel_id": channel})));
        }
        out.push(self.ask_call());
        self.call = Some(Call {
            channel,
            name: String::new(),
            people: Vec::new(),
            since,
        });
        out.push(Out::Changed);
        out
    }

    fn left(&mut self) -> Vec<Out> {
        if self.call.is_none() {
            return Vec::new();
        }
        let mut out = self.out_of_call();
        out.push(Out::Changed);
        out
    }

    /// Nothing more of the channel the user was in.
    fn out_of_call(&mut self) -> Vec<Out> {
        self.speaking.clear();
        let Some(call) = self.call.take() else {
            return Vec::new();
        };
        OF_CHANNEL
            .iter()
            .map(|event| self.subscribe("UNSUBSCRIBE", event, json!({"channel_id": call.channel})))
            .collect()
    }

    /// The answer to which channel the user is in, and who else.
    fn stands(&mut self, data: &Value) -> Vec<Out> {
        let Some(channel) = digits(&data["id"]) else {
            return self.left();
        };
        if self.call.as_ref().is_none_or(|c| c.channel != channel) {
            // In it before VANTA connected, or moved: since when is not
            // known for the first, now for the second.
            let moved = self.call.is_some().then(Instant::now);
            return self.joined(channel, moved);
        }
        let speaking = &self.speaking;
        let people = data["voice_states"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Person::of)
            .map(|p| Person {
                speaking: speaking.contains(&p.id),
                ..p
            })
            .collect();
        if let Some(call) = &mut self.call {
            call.people = people;
            call.name = first(&[&data["name"]]);
        }
        vec![Out::Changed]
    }

    fn notified(&mut self, data: &Value) -> Vec<Out> {
        let message = &data["message"];
        let (Some(channel), Some(id)) = (digits(&data["channel_id"]), digits(&message["id"]))
        else {
            return Vec::new();
        };
        if self.seen.contains(&id) {
            return Vec::new();
        }
        self.seen.push_back(id);
        if self.seen.len() > REMEMBERED {
            self.seen.pop_front();
        }
        let author = &message["author"];
        let said = Message {
            name: first(&[&author["global_name"], &data["title"], &author["username"]]),
            text: line(&first(&[&data["body"], &message["content"]])),
            picture: Picture::of(author),
        };
        if said.text.is_empty() {
            return Vec::new();
        }
        match self.direct.get(&channel) {
            Some(true) => vec![Out::Message(said)],
            Some(false) => Vec::new(),
            None => {
                let asked = self.held.iter().any(|(c, _)| *c == channel);
                if self.held.len() < HELD {
                    self.held.push((channel.clone(), said));
                }
                if asked {
                    return Vec::new();
                }
                let ask = json!({"cmd": "GET_CHANNEL", "args": {"channel_id": channel}});
                vec![self.ask(Asked::Kind(channel), ask)]
            }
        }
    }

    /// A channel's kind is known: 1 a direct message's, 3 a group's. What
    /// was held for it shows, or never will.
    fn kind_is(&mut self, channel: String, kind: Option<i64>) -> Vec<Out> {
        let direct = matches!(kind, Some(1 | 3));
        let mut out = Vec::new();
        self.held.retain(|(c, m)| {
            if *c != channel {
                return true;
            }
            if direct {
                out.push(Out::Message(m.clone()));
            }
            false
        });
        // A refusal says nothing about the channel: asked again next time.
        if kind.is_some() {
            self.direct.insert(channel, direct);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Can = Can {
        hear_call: true,
        press: true,
        messages: true,
    };

    /// What is sent, without the changes and messages.
    fn says(out: &[Out]) -> Vec<&Value> {
        out.iter()
            .filter_map(|o| match o {
                Out::Say(v) => Some(v),
                _ => None,
            })
            .collect()
    }

    fn cmds(out: &[Out]) -> Vec<String> {
        says(out)
            .iter()
            .map(|v| {
                let evt = v["evt"].as_str().map_or(String::new(), |e| format!(" {e}"));
                format!("{}{evt}", v["cmd"].as_str().unwrap())
            })
            .collect()
    }

    fn event(name: &str, data: Value) -> Value {
        json!({"cmd": "DISPATCH", "evt": name, "data": data})
    }

    fn state(id: &str, name: &str, muted: bool) -> Value {
        json!({"nick": null, "mute": false, "volume": 100,
            "voice_state": {"mute": false, "deaf": false, "self_mute": muted, "self_deaf": false, "suppress": false},
            "user": {"id": id, "username": format!("{name}_1"), "global_name": name, "discriminator": "0", "avatar": null}})
    }

    /// Answers the last question `cmd` in `out` with `data`.
    fn answer(s: &mut Session, out: &[Out], cmd: &str, data: Value) -> Vec<Out> {
        let asked = says(out)
            .into_iter()
            .rfind(|v| v["cmd"].as_str() == Some(cmd))
            .unwrap_or_else(|| panic!("{cmd} not asked"));
        let v = json!({"cmd": cmd, "nonce": asked["nonce"], "data": data});
        s.said(&v, Instant::now())
    }

    fn in_call() -> Session {
        let mut s = Session::new("1", ALL);
        s.begin();
        let out = s.said(
            &event(
                "VOICE_CHANNEL_SELECT",
                json!({"channel_id": "333", "guild_id": "444"}),
            ),
            Instant::now(),
        );
        let list = json!({"id": "333", "name": "General", "type": 2,
            "voice_states": [state("1", "Me", false), state("2", "Mia", true)]});
        assert_eq!(
            answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", list),
            [Out::Changed]
        );
        s
    }

    #[test]
    fn joining_subscribes_first_and_then_asks_who_is_there() {
        let mut s = Session::new("1", ALL);
        assert_eq!(
            cmds(&s.begin()),
            [
                "SUBSCRIBE NOTIFICATION_CREATE",
                "SUBSCRIBE VOICE_CHANNEL_SELECT",
                "SUBSCRIBE VOICE_SETTINGS_UPDATE",
                "GET_VOICE_SETTINGS",
                "GET_SELECTED_VOICE_CHANNEL"
            ]
        );
        let out = s.said(
            &event("VOICE_CHANNEL_SELECT", json!({"channel_id": "333"})),
            Instant::now(),
        );
        assert_eq!(
            cmds(&out),
            [
                "SUBSCRIBE VOICE_STATE_CREATE",
                "SUBSCRIBE VOICE_STATE_UPDATE",
                "SUBSCRIBE VOICE_STATE_DELETE",
                "SUBSCRIBE SPEAKING_START",
                "SUBSCRIBE SPEAKING_STOP",
                "GET_SELECTED_VOICE_CHANNEL"
            ]
        );
        assert_eq!(says(&out)[0]["args"]["channel_id"], "333");
        let s = in_call();
        let call = s.call.unwrap();
        assert_eq!(call.name, "General");
        assert!(call.since.is_some());
        let seen: Vec<_> = call.people.iter().map(|p| (&*p.name, p.muted)).collect();
        assert_eq!(seen, [("Me", false), ("Mia", true)]);
    }

    /// In a call already when VANTA connects: who is there is shown, since
    /// when is not made up.
    #[test]
    fn a_call_from_before_has_no_time() {
        let mut s = Session::new("1", ALL);
        let out = s.begin();
        let list =
            json!({"id": "333", "name": "General", "voice_states": [state("1", "Me", false)]});
        let out = answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", list.clone());
        answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", list);
        let call = s.call.as_ref().unwrap();
        assert_eq!((call.people.len(), call.since), (1, None));
        // And in none: no call.
        let mut s = Session::new("1", ALL);
        let out = s.begin();
        assert!(answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", Value::Null).is_empty());
        assert!(s.call.is_none());
    }

    #[test]
    fn a_ring_is_on_exactly_while_someone_speaks() {
        let mut s = in_call();
        let now = Instant::now();
        let speaks = |s: &Session| -> Vec<bool> {
            s.call
                .as_ref()
                .map(|c| c.people.iter().map(|p| p.speaking).collect())
                .unwrap_or_default()
        };
        let who = json!({"user_id": "2", "channel_id": "333"});
        assert_eq!(
            s.said(&event("SPEAKING_START", who.clone()), now),
            [Out::Changed]
        );
        assert_eq!(speaks(&s), [false, true]);
        assert!(s
            .said(&event("SPEAKING_START", who.clone()), now)
            .is_empty());
        assert_eq!(
            s.said(&event("SPEAKING_STOP", who.clone()), now),
            [Out::Changed]
        );
        assert_eq!(speaks(&s), [false, false]);
        // Another channel's is nobody's here.
        let other = json!({"user_id": "2", "channel_id": "999"});
        assert!(s.said(&event("SPEAKING_START", other), now).is_empty());
        // Speaking before the list has them.
        let third = json!({"user_id": "3", "channel_id": "333"});
        assert!(s.said(&event("SPEAKING_START", third), now).is_empty());
        s.said(&event("VOICE_STATE_CREATE", state("3", "Leo", false)), now);
        assert_eq!(speaks(&s), [false, false, true]);
        // Leaving puts it out, also for when they come back.
        s.said(&event("VOICE_STATE_DELETE", state("3", "Leo", false)), now);
        s.said(&event("VOICE_STATE_CREATE", state("3", "Leo", false)), now);
        assert_eq!(speaks(&s), [false, false, false]);
    }

    #[test]
    fn another_channel_forgets_the_one_before() {
        let mut s = in_call();
        let now = Instant::now();
        s.said(&event("SPEAKING_START", json!({"user_id": "2"})), now);
        let out = s.said(
            &event("VOICE_CHANNEL_SELECT", json!({"channel_id": "555"})),
            now,
        );
        let cmds = cmds(&out);
        assert_eq!(
            cmds.iter().filter(|c| c.starts_with("UNSUBSCRIBE")).count(),
            5
        );
        assert_eq!(says(&out)[0]["args"]["channel_id"], "333");
        assert!(s.call.as_ref().unwrap().people.is_empty());
        let list =
            json!({"id": "555", "name": "Other", "voice_states": [state("2", "Mia", false)]});
        answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", list);
        assert!(!s.call.as_ref().unwrap().people[0].speaking);
        // Left.
        let out = s.said(
            &event("VOICE_CHANNEL_SELECT", json!({"channel_id": null})),
            now,
        );
        assert!(out.contains(&Out::Changed) && s.call.is_none());
    }

    #[test]
    fn a_user_moved_by_someone_is_asked_about_again() {
        let mut s = in_call();
        let out = s.said(
            &event("VOICE_STATE_DELETE", state("1", "Me", false)),
            Instant::now(),
        );
        assert_eq!(cmds(&out), ["GET_SELECTED_VOICE_CHANNEL"]);
        let out = answer(&mut s, &out, "GET_SELECTED_VOICE_CHANNEL", Value::Null);
        assert!(out.contains(&Out::Changed) && s.call.is_none());
    }

    #[test]
    fn the_buttons_show_what_discord_says_not_what_was_pressed() {
        let mut s = in_call();
        let Some(Out::Say(v)) = s.press(Press::Mute(true)) else {
            panic!("nothing sent");
        };
        assert_eq!(
            (&v["cmd"], &v["args"]),
            (&json!("SET_VOICE_SETTINGS"), &json!({"mute": true}))
        );
        assert!(!s.voice.mute);
        // Another program holds them: said, and asked how it stands.
        let no = json!({"cmd": "SET_VOICE_SETTINGS", "evt": "ERROR", "nonce": v["nonce"], "data": {"code": 4000, "message": ""}});
        let out = s.said(&no, Instant::now());
        assert_eq!(out[0], Out::NotTaken);
        assert_eq!(cmds(&out), ["GET_VOICE_SETTINGS"]);
        assert!(!s.voice.mute);
        let on = event(
            "VOICE_SETTINGS_UPDATE",
            json!({"mute": true, "deaf": false}),
        );
        assert_eq!(s.said(&on, Instant::now()), [Out::Changed]);
        assert_eq!(
            s.voice,
            Voice {
                mute: true,
                deaf: false
            }
        );
        // An update that leaves them out is asked about.
        let bare = event("VOICE_SETTINGS_UPDATE", json!({"input": {}}));
        assert_eq!(cmds(&s.said(&bare, Instant::now())), ["GET_VOICE_SETTINGS"]);
        let Some(Out::Say(v)) = s.press(Press::Leave) else {
            panic!("nothing sent");
        };
        assert_eq!(v["args"], json!({"channel_id": null}));
        // Deafened, the microphone's button gives both back.
        s.voice.deaf = true;
        let Some(Out::Say(v)) = s.press(Press::Mute(false)) else {
            panic!("nothing sent");
        };
        assert_eq!(v["args"], json!({"mute": false, "deaf": false}));
        // Not let: nothing to press.
        let mut s = Session::new(
            "1",
            Can {
                press: false,
                ..ALL
            },
        );
        assert_eq!(s.press(Press::Leave), None);
    }

    fn note(channel: &str, id: &str) -> Value {
        event(
            "NOTIFICATION_CREATE",
            json!({"channel_id": channel, "title": "Sam", "body": "are you there?", "icon_url": "https://example.test/x.png",
                "message": {"id": id, "content": "are you there?",
                    "author": {"id": "175928847299117063", "username": "sam_1", "global_name": "Sam", "avatar": "abc"}}}),
        )
    }

    #[test]
    fn only_direct_messages_show_and_each_once() {
        let mut s = Session::new("1", ALL);
        let now = Instant::now();
        let out = s.said(&note("555", "1"), now);
        assert_eq!(cmds(&out), ["GET_CHANNEL"]);
        // A second one while the channel is asked about: one question.
        assert!(s.said(&note("555", "2"), now).is_empty());
        let shown = answer(&mut s, &out, "GET_CHANNEL", json!({"id": "555", "type": 1}));
        assert_eq!(shown.len(), 2);
        let Out::Message(m) = &shown[0] else {
            panic!("{shown:?}");
        };
        assert_eq!((&*m.name, &*m.text), ("Sam", "are you there?"));
        // The picture is the person's on Discord's host, not the address
        // that came with the notification.
        assert_eq!(
            m.picture.as_ref().unwrap().path(),
            "avatars/175928847299117063/abc.png?size=128"
        );
        // Known now; the same message again is not shown.
        assert!(s.said(&note("555", "2"), now).is_empty());
        assert_eq!(s.said(&note("555", "3"), now).len(), 1);
        // A server's channel never shows.
        let out = s.said(&note("777", "4"), now);
        assert!(answer(&mut s, &out, "GET_CHANNEL", json!({"id": "777", "type": 0})).is_empty());
        assert!(s.said(&note("777", "5"), now).is_empty());
        // Refused: not shown, and asked again the next time.
        let out = s.said(&note("888", "6"), now);
        let no = json!({"cmd": "GET_CHANNEL", "evt": "ERROR", "nonce": says(&out)[0]["nonce"], "data": {"code": 4005}});
        assert!(s.said(&no, now).is_empty());
        assert_eq!(cmds(&s.said(&note("888", "7"), now)), ["GET_CHANNEL"]);
    }

    #[test]
    fn a_message_is_one_line_and_not_endless() {
        assert_eq!(line("Hi\n\n  there "), "Hi there");
        let long = "مرحبا ".repeat(400);
        let cut = line(&long);
        assert!(cut.chars().count() <= LINE + 1 && cut.ends_with('…'));
    }

    /// Asked who is in the call and refused: no call with nobody in it. A
    /// token that ended is no sign-in that ended.
    #[test]
    fn a_refusal_shows_no_empty_call() {
        let mut s = Session::new("1", ALL);
        let now = Instant::now();
        let out = s.said(
            &event("VOICE_CHANNEL_SELECT", json!({"channel_id": "333"})),
            now,
        );
        assert!(s.call.is_some());
        let nonce = &says(&out).last().unwrap()["nonce"];
        let no = |code: i64| json!({"cmd": "GET_SELECTED_VOICE_CHANNEL", "evt": "ERROR", "nonce": nonce, "data": {"code": code}});
        let out = s.said(&no(1000), now);
        assert!(out.contains(&Out::Changed) && s.call.is_none());
        let out = s.ask_call();
        let Out::Say(asked) = out else {
            panic!("{out:?}");
        };
        let no = json!({"cmd": "GET_SELECTED_VOICE_CHANNEL", "evt": "ERROR", "nonce": asked["nonce"], "data": {"code": 4009}});
        assert_eq!(s.said(&no, now), [Out::OldToken]);
    }

    #[test]
    fn someone_without_a_picture_has_discords() {
        let of = |v: Value| Picture::of(&v).map(|p| p.path().to_owned());
        assert_eq!(
            of(json!({"id": "175928847299117063", "avatar": null, "discriminator": "0"})).unwrap(),
            format!(
                "embed/avatars/{}.png",
                (175_928_847_299_117_063_u64 >> 22) % 6
            )
        );
        assert_eq!(
            of(json!({"id": "1", "avatar": null, "discriminator": "1337"})).unwrap(),
            "embed/avatars/2.png"
        );
        // Nothing but letters and digits goes into an address.
        assert_eq!(of(json!({"id": "../x", "avatar": "abc"})), None);
        assert_eq!(
            of(json!({"id": "1", "avatar": "../../x", "discriminator": "0"})).unwrap(),
            "embed/avatars/0.png"
        );
    }

    #[test]
    fn what_is_odd_is_left_out() {
        let mut s = in_call();
        let now = Instant::now();
        for odd in [
            json!(null),
            json!({"cmd": "DISPATCH"}),
            event("VOICE_STATE_UPDATE", json!({})),
            event("VOICE_STATE_DELETE", json!([])),
            event("SPEAKING_START", json!({"user_id": 2})),
            event("NOTIFICATION_CREATE", json!({"channel_id": "5"})),
            json!({"cmd": "GET_CHANNEL", "nonce": "never asked", "data": {}}),
        ] {
            assert!(s.said(&odd, now).is_empty(), "{odd}");
        }
        assert_eq!(s.call.unwrap().people.len(), 2);
    }

    #[test]
    fn what_was_let_is_what_is_offered() {
        assert_eq!(Can::of(&json!(["rpc", "rpc.notifications.read"])), ALL);
        assert_eq!(
            Can::of(&json!(["rpc.voice.read"])),
            Can {
                hear_call: true,
                ..Can::default()
            }
        );
        assert_eq!(Can::of(&Value::Null), Can::default());
    }
}
