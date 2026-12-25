// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The page that asks for a code, for the step and for the required actions.

use crate::{
    challenge::Challenge,
    messenger::{self, Chat},
    settings::{Courier, Settings},
};
use ironkeep::ik_login::{Button, Field, FieldKind, Href, Kind, Level, Page, Turn, Weight, rel};
use serde_json::json;

/// Fields of the form.
pub(crate) const CODE: &str = "code";
pub(crate) const RESEND: &str = "resend";
pub(crate) const BACK: &str = "back";
/// Asks how far the user got in a chat of Messenger.
pub(crate) const CHECK: &str = "messengerStatus";

/// What differs between the pages for codes.
pub(crate) struct Look<'a> {
    pub title: String,
    /// Where the code went, or that nobody says it.
    pub text: String,
    /// The label of the button that leads back, with the name of its field.
    pub back: Option<(&'static str, String)>,
    /// What is wrong with the last answer.
    pub wrong: Option<String>,
    /// Which of the codes of this login it is, from one, and how many there are. None if nobody should or can say it.
    pub place: Option<(usize, usize)>,
    /// Where the user gets the code, if it is Messenger.
    pub chat: Option<&'a Chat>,
}

impl Look<'_> {
    /// The text, after what says which code it is: without that, the page for the next one looks as if this one was wrong.
    fn words(&self, turn: &Turn) -> String {
        let Some((at, all)) = self.place else { return self.text.clone() };
        let (at, all) = (at.to_string(), all.to_string());
        let part = |key: &str, args: &[&str]| turn.texts.get(&format!("messageOtp.auth.{key}"), args).into_owned();
        let note = if at == all { part("codeLast", &[]) } else { part("codeNext", &[&all]) };
        [part("codeProgress", &[&at, &all]), note, self.text.clone()].join("\n")
    }
}

/// The page works without scripts: the buttons send the form, and whoever asks too early for another code sees the time
/// that is left. For interfaces with a page of their own, such as the widget `sequent-otp-input`, its `data` has:
///
/// - `digits`: how many digits the code has,
/// - `method`: always `message`,
/// - `resend.seconds`: how long to count down until the button `resend` works, 0 if it does,
/// - `resend.every`: how long that is after each message,
/// - `minutes`: how long the code counts,
/// - `progress.step` and `progress.of`: which of the codes of this login it is, from one, and how many there are. It is
///   null where the page does not say it.
pub(crate) fn code_page(turn: &Turn, settings: &Settings, challenge: &Challenge, look: Look) -> Page {
    let texts = &turn.texts;
    let (minutes, text) = (settings.ttl.as_secs() / 60, look.words(turn));
    let code = Field::new(CODE, FieldKind::Code, texts.get("messageOtp.auth.label", &[]))
        .autocomplete("one-time-code")
        .autofocus()
        .help(Some(texts.get("messageOtp.auth.ttlTime", &[&minutes.to_string()])))
        .error(look.wrong);
    let mut buttons =
        vec![Button::primary(texts.get("doSubmit", &[])), resend_button(turn, settings, challenge, "auth")];
    buttons.extend(look.back.map(|(name, label)| Button::new(Weight::Link, label).named(name, "true")));
    let progress = look.place.map(|(step, of)| json!({"step": step, "of": of}));
    let data = json!({
        "digits": settings.length, "method": "message", "minutes": minutes,
        "resend": {"seconds": challenge.wait(turn, settings), "every": settings.resend_after.as_secs()},
        "progress": progress,
    });
    let mut chat = None;
    if let Some(own) = look.chat.filter(|chat| messenger::is_open(chat)) {
        let label = |part: &str| texts.get(&format!("messageOtp.messenger.{part}"), &[]).into_owned();
        chat = Some((label("open"), Href::To(own.address.clone())));
        buttons.push(Button::new(Weight::Link, label("check")).named(CHECK, "true"));
    }
    let page = Page::new(Kind::Code, look.title).text(text).data(data).form(vec![code], buttons);
    match chat {
        Some((label, address)) => page.link("messenger", label, address),
        None => page,
    }
}

/// Sends another message, and counts down until that works. `kind` is `auth` for codes and `otl` for links.
fn resend_button(turn: &Turn, settings: &Settings, challenge: &Challenge, kind: &str) -> Button {
    let text =
        |part: &str, args: &[&str]| turn.texts.get(&format!("messageOtp.{kind}.resend.{part}"), args).into_owned();
    let seconds = challenge.wait(turn, settings).unsigned_abs();
    // The page puts what is left into the place.
    Button::new(Weight::Link, text("button", &[])).named(RESEND, "true").wait(seconds, text("timer", &["{0}"]))
}

/// The page that waits for a link: there is nothing to type, and the login goes on where somebody opens the link.
pub(crate) fn link_page(turn: &Turn, settings: &Settings, challenge: &Challenge, look: Look) -> Page {
    let minutes = settings.ttl.as_secs() / 60;
    let text = format!("{} {}", look.words(turn), turn.texts.get("messageOtp.otl.ttlTime", &[&minutes.to_string()]));
    let mut buttons = vec![resend_button(turn, settings, challenge, "otl")];
    buttons.extend(look.back.map(|(name, label)| Button::new(Weight::Link, label).named(name, "true")));
    let page = Page::new(Kind::Info, look.title).text(text).form(Vec::new(), buttons);
    match look.wrong {
        Some(wrong) => page.message(Level::Error, wrong),
        None => page,
    }
}

/// Where the messages of a step go, in general: this tells nothing about the account. `kind` is as for the button. Nothing
/// if the user has chosen a channel, because that would tell which one.
pub(crate) fn instruction(turn: &Turn, courier: Courier, kind: &str) -> Option<String> {
    let way = match courier {
        Courier::Both => "Both",
        Courier::Sms => "Sms",
        Courier::Email => "Email",
        // The page has nothing else that speaks of a link.
        Courier::Chosen if kind == "otl" => "Both",
        Courier::Chosen | Courier::None => return None,
    };
    Some(turn.texts.get(&format!("messageOtp.{kind}.instruction{way}"), &[]).into_owned())
}

/// There were too many wrong codes. The only way on is to begin again.
pub(crate) fn over_page(turn: &Turn, title: String) -> Page {
    let texts = &turn.texts;
    Page::new(Kind::Error, title).message(Level::Error, texts.get("messageOtp.auth.tooManyAttempts", &[])).link(
        rel::RESTART,
        texts.get("messageOtp.auth.restart", &[]),
        Href::here("login-actions/restart"),
    )
}

/// A text about a wrong answer, with the name of the login: people who ask for help read it to us.
pub(crate) fn with_code_id(turn: &Turn, key: &str) -> String {
    format!("{} code_id: {}", turn.texts.get(key, &[]), turn.id())
}
