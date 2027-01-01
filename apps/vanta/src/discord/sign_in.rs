//! Signing in to the user's Discord with an application of their own: the
//! forms sent for a token, and what their answers mean. The code comes over
//! the pipe ([`super::client`]); PKCE stands in for the application's
//! secret, which is sent only when the user gave one.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::web::Form;

/// What VANTA asks the user's leave for.
pub const SCOPES: [&str; 5] = [
    "identify",
    "rpc",
    "rpc.voice.read",
    "rpc.voice.write",
    "rpc.notifications.read",
];

/// The address the guide has the user enter; nothing listens there.
pub const REDIRECT: &str = "http://localhost";

/// A token is renewed this long before it ends, seconds.
const EARLY: u64 = 24 * 60 * 60;

/// A sign-in, as it is kept.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    /// When `access` ends, seconds since 1970.
    pub ends: u64,
    /// The application it was made with.
    pub client: String,
    /// The user who signed in, once Discord said who.
    #[serde(default)]
    pub user: String,
}

/// Never the tokens themselves.
impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tokens(until {})", self.ends)
    }
}

impl Tokens {
    pub fn old(&self, now: u64) -> bool {
        now + EARLY >= self.ends
    }

    pub fn over(&self, now: u64) -> bool {
        now >= self.ends
    }

    /// The tokens an answer gives; `before`'s refresh token stays when it
    /// gives no new one.
    fn said(text: &str, client: &str, before: Option<&Tokens>, now: u64) -> Option<Self> {
        let v: Value = serde_json::from_str(text).ok()?;
        let word = |k: &str| v[k].as_str().filter(|t| !t.is_empty()).map(str::to_owned);
        Some(Self {
            access: word("access_token")?,
            refresh: word("refresh_token").or_else(|| before.map(|b| b.refresh.clone()))?,
            ends: now + v["expires_in"].as_u64().unwrap_or(604_800),
            client: client.to_owned(),
            user: before.map(|b| b.user.clone()).unwrap_or_default(),
        })
    }
}

/// What a sign-in keeps to itself until its code came back.
pub struct Verifier(String);

impl Verifier {
    pub fn new() -> Option<Self> {
        let mut bytes = [0u8; 32];
        ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes).ok()?;
        Some(Self(URL_SAFE_NO_PAD.encode(bytes)))
    }

    /// What is shown of it before.
    pub fn challenge(&self) -> String {
        let hash = ring::digest::digest(&ring::digest::SHA256, self.0.as_bytes());
        URL_SAFE_NO_PAD.encode(hash.as_ref())
    }
}

/// The user's application.
#[derive(Clone, Default)]
pub struct Application {
    pub client: String,
    pub secret: Option<String>,
}

impl Application {
    fn form(&self, fields: &[(&'static str, &str)]) -> Form {
        let mut form: Form = fields.iter().map(|(k, v)| (*k, (*v).to_owned())).collect();
        form.push(("client_id", self.client.clone()));
        if let Some(secret) = &self.secret {
            form.push(("client_secret", secret.clone()));
        }
        form
    }

    /// The form that changes `code` for a token, naming the address the
    /// user entered or (some applications are refused with it) not.
    pub fn exchange(&self, code: &str, verifier: &Verifier, redirect: bool) -> Form {
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("code", code),
            ("code_verifier", verifier.0.as_str()),
        ];
        if redirect {
            fields.push(("redirect_uri", REDIRECT));
        }
        self.form(&fields)
    }

    pub fn renew(&self, tokens: &Tokens) -> Form {
        self.form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &tokens.refresh),
        ])
    }

    pub fn revoke(&self, tokens: &Tokens) -> Form {
        self.form(&[("token", &tokens.refresh)])
    }
}

/// Why Discord gave no token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The address entered in the application is another one.
    Redirect,
    /// The application's secret is needed, or is not the one given.
    Secret,
    /// The code or the refresh token is not taken (any more).
    Code,
    /// Discord is busy.
    Busy,
}

/// What an answer of the token's address says.
pub fn answer(
    (status, text): (u16, &str),
    client: &str,
    before: Option<&Tokens>,
    now: u64,
) -> Result<Tokens, Refused> {
    if (200..300).contains(&status) {
        return Tokens::said(text, client, before, now).ok_or(Refused::Busy);
    }
    // A refusal is Discord's own only when it says so: anything else is
    // something in between (too many questions, a page that bars the way),
    // and nothing is known of the sign-in.
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let error = match status {
        400 | 401 => v["error"].as_str(),
        _ => None,
    };
    let Some(error) = error else {
        return Err(Refused::Busy);
    };
    if text.contains("redirect") {
        Err(Refused::Redirect)
    } else if matches!(error, "invalid_client" | "unauthorized_client") {
        Err(Refused::Secret)
    } else {
        Err(Refused::Code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(form: &'a Form, key: &str) -> Option<&'a str> {
        form.iter().find(|(k, _)| *k == key).map(|(_, v)| &**v)
    }

    /// RFC 7636, appendix B.
    #[test]
    fn the_challenge_is_the_verifiers_hash() {
        let v = Verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(v.challenge(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (a, b) = (Verifier::new().unwrap(), Verifier::new().unwrap());
        assert_ne!(a.0, b.0);
        assert_eq!(a.0.len(), 43);
        assert!(a
            .0
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)));
    }

    #[test]
    fn a_secret_is_sent_only_when_there_is_one() {
        let mut app = Application {
            client: "111".into(),
            secret: None,
        };
        let v = Verifier("v".into());
        let form = app.exchange("c", &v, true);
        assert_eq!(get(&form, "grant_type"), Some("authorization_code"));
        assert_eq!(get(&form, "code"), Some("c"));
        assert_eq!(get(&form, "code_verifier"), Some("v"));
        assert_eq!(get(&form, "client_id"), Some("111"));
        assert_eq!(get(&form, "redirect_uri"), Some("http://localhost"));
        assert_eq!(get(&form, "client_secret"), None);
        app.secret = Some("s".into());
        let form = app.exchange("c", &v, false);
        assert_eq!(get(&form, "redirect_uri"), None);
        assert_eq!(get(&form, "client_secret"), Some("s"));
    }

    #[test]
    fn an_answer_is_a_token_or_why_there_is_none() {
        let ok = r#"{"access_token":"a","token_type":"Bearer","expires_in":604800,"refresh_token":"r","scope":"rpc"}"#;
        let t = answer((200, ok), "111", None, 1000).unwrap();
        assert_eq!((t.access.as_str(), t.refresh.as_str()), ("a", "r"));
        assert_eq!(t.ends, 605_800);
        assert!(!t.old(1000) && t.old(1000 + 6 * 86_400) && !t.over(1000 + 6 * 86_400));
        assert!(t.over(605_800));
        // No new refresh token: the one before stays, and who signed in.
        let before = Tokens {
            user: "222".into(),
            ..t.clone()
        };
        let again = answer(
            (200, r#"{"access_token":"b","expires_in":10}"#),
            "111",
            Some(&before),
            0,
        )
        .unwrap();
        assert_eq!(
            (&*again.access, &*again.refresh, &*again.user),
            ("b", "r", "222")
        );
        for (status, text, why) in [
            (
                400,
                r#"{"error":"invalid_grant","error_description":"Invalid \"redirect_uri\" in request."}"#,
                Refused::Redirect,
            ),
            (401, r#"{"error":"invalid_client"}"#, Refused::Secret),
            (
                400,
                r#"{"error":"invalid_grant","error_description":"Invalid \"code\" in request."}"#,
                Refused::Code,
            ),
            (429, "", Refused::Busy),
            (503, "<html>", Refused::Busy),
            (403, "<html>", Refused::Busy),
            (404, r#"{"error":"invalid_grant"}"#, Refused::Busy),
            (400, "<html>", Refused::Busy),
            (200, "{}", Refused::Busy),
        ] {
            assert_eq!(answer((status, text), "111", None, 0), Err(why), "{text}");
        }
    }

    #[test]
    fn a_token_is_never_written_out() {
        let t = Tokens {
            access: "hidden-a".into(),
            refresh: "hidden-r".into(),
            ends: 5,
            client: "111".into(),
            user: String::new(),
        };
        assert!(!format!("{t:?}").contains("hidden"));
    }
}
