//! What of Discord's goes over the network: changing the code of a sign-in
//! for its tokens, and the pictures of the people shown. Everything else is
//! the pipe's ([`super::pipe`]).

use std::time::Duration;

/// The hosts asked (the About page lists them).
pub const ASKED: [&str; 2] = [TOKEN_URL, PICTURES_URL];

const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
const REVOKE_URL: &str = "https://discord.com/api/oauth2/token/revoke";
pub const PICTURES_URL: &str = "https://cdn.discordapp.com/";

/// The largest picture taken.
const PICTURE: u64 = 2 * 1024 * 1024;

/// No answer came.
#[derive(Debug, PartialEq, Eq)]
pub struct Offline;

/// A form as it is sent.
pub type Form = Vec<(&'static str, String)>;

/// What asks Discord's servers.
pub trait Web: Send + Sync {
    /// The answer to `form` at the token's address: its status and text.
    fn token(&self, form: &Form) -> Result<(u16, String), Offline>;
    /// Ends a sign-in; nothing waits for what it says.
    fn revoke(&self, form: &Form);
    /// The picture at `path` of the pictures' host.
    fn picture(&self, path: &str) -> Option<Vec<u8>>;
}

/// Discord's own servers.
pub struct Servers;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(30)))
        // Discord's own hosts alone, and never in the clear.
        .https_only(true)
        .max_redirects(0)
        .user_agent("VANTA")
        // An error is read for what it says.
        .http_status_as_error(false)
        .build()
        .new_agent()
}

fn post(url: &str, form: &Form) -> Result<(u16, String), Offline> {
    let fields = form.iter().map(|(k, v)| (*k, v.as_str()));
    let mut answer = agent().post(url).send_form(fields).map_err(|_| Offline)?;
    let text = answer
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .map_err(|_| Offline)?;
    Ok((answer.status().as_u16(), text))
}

impl Web for Servers {
    fn token(&self, form: &Form) -> Result<(u16, String), Offline> {
        post(TOKEN_URL, form)
    }

    fn revoke(&self, form: &Form) {
        // The sign-in is forgotten here either way; what stays at Discord
        // the user can end in its settings (Authorised Apps).
        match post(REVOKE_URL, form) {
            Ok((200..300, _)) => {}
            Ok((status, _)) => {
                crate::log::info(&format!("discord did not end the sign-in ({status})"));
            }
            Err(Offline) => crate::log::info("discord was not told that the sign-in ended"),
        }
    }

    fn picture(&self, path: &str) -> Option<Vec<u8>> {
        let mut answer = agent().get(format!("{PICTURES_URL}{path}")).call().ok()?;
        if !answer.status().is_success() {
            return None;
        }
        answer
            .body_mut()
            .with_config()
            .limit(PICTURE)
            .read_to_vec()
            .ok()
    }
}
