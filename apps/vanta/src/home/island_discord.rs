//! The Island page's Discord: how the island stands with it, the user's
//! own application (Discord lets no other speak with its app,
//! [`crate::discord`]), how to make one, and whether direct messages show.
//!
//! The Client ID is a setting. The Client Secret, which few need, goes
//! straight to Windows' Credential Manager and never shows again.

use std::rc::Rc;

use vanta_core::settings::Settings;
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::field::{Level, Note, TextField};
use vanta_ui::widgets::frame::{Disclosure, SettingRow};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::island;
use super::island_page::{group, save, saved, Spots};
use super::island_pages::trouble;
use crate::discord::client::{Status, Trouble};
use crate::i18n::tr;

/// Where an application is made.
pub const SITE: &str = "https://discord.com/developers/applications";

/// How one is made, step by step.
const STEPS: [&str; 6] = [
    "1. Open Discord's site and sign in with the account you use in the Discord app.",
    "2. Press New Application, give it any name and create it.",
    "3. Choose OAuth2, copy the Client ID and paste it above.",
    "4. On the same page turn on Public Client.",
    "5. Under Redirects add exactly http://localhost and save the changes.",
    "6. Press Connect here, then Authorize in Discord's window.",
];

const NOTES: [&str; 2] = [
    "VANTA speaks only with the Discord app on this PC; your sign-in is kept in Windows' Credential Manager.",
    "Discord may undo a mute made from the island when VANTA closes.",
];

/// What the status row says, and its button's word and deed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Says {
    line: &'static str,
    word: &'static str,
    does: Option<Does>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Connect,
    Cancel,
    Disconnect,
}

/// `kept`: a sign-in is kept, whether it is used now or not.
fn says(s: &Settings, status: Status, kept: bool) -> Says {
    let connect = |line, can: bool| Says {
        line,
        word: "Connect",
        does: can.then_some(Does::Connect),
    };
    let end = |line| Says {
        line,
        word: "Disconnect",
        does: Some(Does::Disconnect),
    };
    if s.island.discord.client_id.trim().is_empty() {
        return connect("Not connected: it needs an application of your own.", false);
    }
    if !s.island_enabled || s.island.discord_id().is_none() {
        let line = "Turn on the island and its Discord page to connect.";
        return if kept {
            end(line)
        } else {
            connect(line, false)
        };
    }
    match status {
        Status::SignedOut => connect("Not connected.", true),
        // It goes on by itself once the network is back or the secret is
        // given.
        Status::Failed(why @ (Trouble::Offline | Trouble::Secret)) if kept => end(trouble(why)),
        Status::Failed(why) => connect(trouble(why), true),
        Status::NoDiscord => end("Waiting for the Discord app to open."),
        Status::Connecting => Says {
            line: "Connecting…",
            word: "Cancel",
            does: Some(Does::Cancel),
        },
        Status::Asking => Says {
            line: "Press Authorize in Discord's window.",
            word: "Cancel",
            does: Some(Does::Cancel),
        },
        Status::Connected => end("Connected."),
    }
}

/// A Client ID as Discord gives it: digits. None for anything else.
fn client_id(text: &str) -> Option<String> {
    let text = text.trim();
    let digits = text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.to_owned())
}

/// The section's controls.
pub struct Controls {
    cx: Rc<Context>,
    status: (SettingRow, Button),
    id: TextField,
    secret: TextField,
    messages: Toggle,
}

impl Controls {
    pub(super) fn build(b: &mut Builder, spots: &mut Spots, s: &Settings) -> Result<Self> {
        let cx = Rc::clone(b.cx());
        let column = spots.section(b, "Discord on the island");

        let connect = Button::new(&cx, b.tree(), tr("Connect"), Variant::Secondary)?;
        connect.on_invoke(pressed);
        let first = spots.control(b, "Connection", tr("Not connected."), connect.node())?;

        let id = TextField::new(&cx, b.tree(), tr("Client ID"), tr("Digits"))?.as_code();
        id.set_text(&s.island.discord.client_id)?;
        id.on_submit(keep_id);
        id.on_leave(keep_id);
        let second = spots.control(
            b,
            "Client ID",
            tr("Of your own Discord application."),
            id.node(),
        )?;
        let secret = TextField::new(&cx, b.tree(), tr("Client Secret"), "")?.as_code();
        secret.on_submit(keep_secret);
        secret.on_leave(keep_secret);
        let third = spots.control(
            b,
            "Client Secret",
            tr("Only if Discord asks for it."),
            secret.node(),
        )?;
        let (fourth, messages) = spots.switch(
            b,
            "Direct messages",
            tr("One drops from the island for a moment."),
            s.island.discord.messages,
        )?;
        messages.on_change(|on| save(|i| i.discord.messages = on));
        group(
            b,
            column,
            "Discord on the island",
            vec![first.clone(), second, third, fourth],
        )?;
        b.live(connect.clone());
        b.live(id.clone());
        b.live(secret.clone());

        // How to make the application, open until there is one.
        let open = s.island.discord.client_id.is_empty();
        let guide = Disclosure::new(&cx, b.tree(), tr("How to make an application"), open)?;
        let lines = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Start)),
            Props::default(),
        );
        b.tree().append(guide.content(), lines);
        b.tree().append(column, guide.node());
        // The disclosure first: what it holds is shown in it.
        b.live(guide);
        let site = Button::new(&cx, b.tree(), tr("Open Discord's site"), Variant::Secondary)?;
        site.on_invoke(|| crate::report::open(SITE));
        for (i, line) in STEPS.iter().chain(&NOTES).enumerate() {
            let label = Label::new(&cx, b.tree(), tr(line), Style::BODY, TEXT_SECONDARY);
            b.tree().append(lines, label.node());
            b.still(label);
            if i == 0 {
                b.tree().append(lines, site.node());
            }
        }
        b.live(site);
        Ok(Self {
            cx,
            status: (first, connect),
            id,
            secret,
            messages,
        })
    }

    /// Shows how it stands.
    pub fn show(&self, s: &Settings) -> Result<()> {
        let status = island::shared().discord.borrow().status;
        let says = says(s, status, kept(s));
        let (row, button) = &self.status;
        row.set_text(tr("Connection"), Some(tr(says.line)))?;
        button.set_label(tr(says.word))?;
        button.set_enabled(says.does.is_some())?;
        self.messages.set_on(s.island.discord.messages)?;
        let secret = if island::has_secret() {
            "Kept"
        } else {
            "Not needed"
        };
        self.secret.set_placeholder(tr(secret))
    }

    /// Says what is wrong with the Client ID, or nothing.
    fn note(&self, wrong: bool) {
        let note = wrong.then(|| Note {
            level: Level::Danger,
            text: tr("A Client ID is digits only.").to_owned(),
        });
        if self.id.note() == note {
            return;
        }
        let id = self.id.clone();
        self.cx.change_tree(move |tree| {
            if let Err(e) = id.set_note(tree, note) {
                crate::log::error("island page", &e);
            }
        });
    }
}

/// Whether a sign-in with the application in `s` is kept.
fn kept(s: &Settings) -> bool {
    let id = s.island.discord.client_id.trim();
    !id.is_empty() && island::signed_in(id)
}

/// The status row's button.
fn pressed() {
    let status = island::shared().discord.borrow().status;
    let s = saved();
    match says(&s, status, kept(&s)).does {
        Some(Does::Connect) => island::connect(),
        Some(Does::Cancel) => island::cancel(),
        Some(Does::Disconnect) => {
            island::disconnect();
            super::island_page::discord_changed();
        }
        None => {}
    }
}

fn keep_id(text: String) {
    let id = client_id(&text);
    super::island_page::with_discord(|c| c.note(id.is_none()));
    let Some(id) = id else {
        return;
    };
    let old = saved().island.discord.client_id;
    if old != id {
        // Another application, or none: the one before signs out, and its
        // secret is not the new one's.
        if !old.is_empty() {
            island::forget(&old);
        }
        save(|i| i.discord.client_id = id);
    }
}

fn keep_secret(text: String) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    island::keep_secret(text);
    super::island_page::with_discord(|c| {
        // It is kept, and not shown again.
        let done = c.secret.set_text("").and_then(|()| c.show(&saved()));
        if let Err(e) = done {
            crate::log::error("island page", &e);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_id_is_digits() {
        assert_eq!(
            client_id(" 123456789012345678 ").as_deref(),
            Some("123456789012345678")
        );
        // Empty takes it away.
        assert_eq!(client_id("").as_deref(), Some(""));
        for bad in ["abc", "12 34", "123456789012345678901"] {
            assert_eq!(client_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn its_button_does_what_the_line_asks_for() {
        let mut s = Settings::default();
        s.island_enabled = true;
        assert_eq!(says(&s, Status::SignedOut, false).does, None);
        s.island.discord.client_id = "1".to_owned();
        for (status, does) in [
            (Status::SignedOut, Does::Connect),
            (Status::Failed(Trouble::Secret), Does::Connect),
            (Status::Asking, Does::Cancel),
            (Status::NoDiscord, Does::Disconnect),
            (Status::Connected, Does::Disconnect),
        ] {
            assert_eq!(says(&s, status, false).does, Some(does), "{status:?}");
        }
        // Signed in and the network away: it waits, and is not asked anew.
        let offline = Status::Failed(Trouble::Offline);
        assert_eq!(says(&s, offline, true).does, Some(Does::Disconnect));
        // With the island off nobody would answer; a sign-in can still be
        // ended.
        s.island_enabled = false;
        assert_eq!(says(&s, Status::SignedOut, false).does, None);
        let off = says(&s, Status::SignedOut, true);
        assert_eq!(off.does, Some(Does::Disconnect));
    }
}
