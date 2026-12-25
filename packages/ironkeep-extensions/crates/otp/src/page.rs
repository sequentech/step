// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The page that asks for a code, for the step and for the required actions.

use crate::{challenge::Challenge, settings::Settings};
use ironkeep::ik_login::{Button, Field, FieldKind, Href, Kind, Level, Page, Turn, Weight, rel};
use serde_json::json;

/// Fields of the form.
pub(crate) const CODE: &str = "code";
pub(crate) const RESEND: &str = "resend";
pub(crate) const BACK: &str = "back";

/// What differs between the pages for codes.
pub(crate) struct Look {
    pub title: String,
    /// Where the code went, or that nobody says it.
    pub text: String,
    /// The label of the button that leads back, with the name of its field.
    pub back: Option<(&'static str, String)>,
    /// What is wrong with the last answer.
    pub wrong: Option<String>,
}

/// The page works without scripts: the buttons send the form, and whoever asks too early for another code sees the time
/// that is left. For the widget `sequent-otp-input` its `data` has:
///
/// - `digits`: how many digits the code has,
/// - `method`: always `message`,
/// - `resend.seconds`: how long to count down until the button `resend` works, 0 if it does,
/// - `resend.every`: how long that is after each message,
/// - `minutes`: how long the code counts.
pub(crate) fn code_page(turn: &Turn, settings: &Settings, challenge: &Challenge, look: Look) -> Page {
    let texts = &turn.texts;
    let (minutes, wait) = (settings.ttl.as_secs() / 60, challenge.wait(turn, settings));
    let code = Field::new(CODE, FieldKind::Code, texts.get("messageOtp.auth.label", &[]))
        .autocomplete("one-time-code")
        .autofocus()
        .help(Some(texts.get("messageOtp.auth.ttlTime", &[&minutes.to_string()])))
        .error(look.wrong);
    let label = match wait {
        0 => texts.get("messageOtp.auth.resend.button", &[]).into_owned(),
        _ => texts.get("messageOtp.auth.resend.timer", &[&wait.to_string()]).into_owned(),
    };
    let mut buttons =
        vec![Button::primary(texts.get("doSubmit", &[])), Button::new(Weight::Link, label).named(RESEND, "true")];
    buttons.extend(look.back.map(|(name, label)| Button::new(Weight::Link, label).named(name, "true")));
    let data = json!({
        "digits": settings.length, "method": "message", "minutes": minutes,
        "resend": {"seconds": wait, "every": settings.resend_after.as_secs()},
    });
    Page::new(Kind::Code, look.title).text(look.text).data(data).form(vec![code], buttons)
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
