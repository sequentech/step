// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! reCAPTCHA v3 in front of a form: Google says how much somebody looks like a person. Whatever goes wrong there, nobody
//! gets past it: it stands in front of what programs could try out.

use crate::settings::{Settings, Unreadable};
use ironkeep::{
    ik_core::App,
    ik_crypto::Secret,
    ik_login::{Field, Page, Turn},
    ik_web::Params,
};
use serde::Deserialize;
use serde_json::json;
use std::net::IpAddr;
use url::form_urlencoded::Serializer;

const SERVICE: &str = "https://www.google.com/recaptcha/api/siteverify";
/// Where its script is. That one loads another from the second place, and opens frames from the last two. These are the
/// folders that the documentation names for the policy of a page: <https://developers.google.com/recaptcha/docs/faq>.
const SCRIPTS: [&str; 2] = ["https://www.google.com/recaptcha/", "https://www.gstatic.com/recaptcha/"];
const FRAMES: [&str; 2] = ["https://www.google.com/recaptcha/", "https://recaptcha.google.com/recaptcha/"];
/// Asks for an answer when the form is sent.
const WIDGET: (&str, &str) = ("sequent-recaptcha", "recovery/web/recaptcha.js");
/// The field of the form.
const ANSWER: &str = "g-recaptcha-response";
/// Bytes of an answer, and of what the service says about it.
const LONGEST: usize = 8 << 10;

/// The settings of a step that has it switched on.
#[derive(Debug)]
pub struct Recaptcha {
    site_key: String,
    secret: Secret,
    min_score: f64,
    action: String,
}

#[derive(Deserialize)]
struct Judgement {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    score: f64,
    /// What the page that asked was for.
    #[serde(default)]
    action: String,
}

impl Recaptcha {
    /// Nothing if it is off.
    pub fn read(settings: &impl Settings) -> Result<Option<Self>, Unreadable> {
        if !settings.is_on("recaptchaEnabled") {
            return Ok(None);
        }
        let text = |name: &'static str| {
            let text = settings.text(name).map(str::trim).filter(|text| !text.is_empty());
            text.ok_or(Unreadable(name))
        };
        let min_score = match text("recaptchaMinScore") {
            Ok(text) => text.parse().ok().filter(|score: &f64| (0.0..=1.0).contains(score)),
            // What the console proposes for a new step.
            Err(_) => Some(0.5),
        };
        Ok(Some(Self {
            site_key: text("recaptchaSiteKey")?.to_owned(),
            secret: Secret::new(text("siteSecret")?),
            min_score: min_score.ok_or(Unreadable("recaptchaMinScore"))?,
            action: text("recaptchaActionName").unwrap_or("login").to_owned(),
        }))
    }

    /// Adds what a page needs to ask Google, which nothing but this page may do. The answer goes into a field of the form.
    /// Interfaces that ask by themselves find in the data what they need for that.
    pub fn dress(&self, mut page: Page, turn: &Turn) -> Page {
        if let Some(form) = &mut page.form {
            form.fields.push(Field::hidden(ANSWER, ""));
        }
        let locale = turn.texts.locale();
        let query =
            Serializer::new(String::new()).append_pair("render", &self.site_key).append_pair("hl", locale).finish();
        let [folder, _] = SCRIPTS;
        let widget = json!({
            "script": format!("{folder}api.js?{query}"), "siteKey": self.site_key, "action": self.action,
            "failed": turn.texts.get("recaptchaFailed", &[]),
        });
        let own = json!({"siteKey": self.site_key, "action": self.action, "locale": locale});
        let page = page.data(json!({"recaptcha": own})).widget(WIDGET.0, WIDGET.1, widget).connect(folder);
        let page = SCRIPTS.into_iter().fold(page, Page::script);
        FRAMES.into_iter().fold(page, Page::frame)
    }

    pub async fn accepts(&self, app: &App, ip: IpAddr, form: &Params) -> bool {
        let answer = form.given(ANSWER).map(str::trim).unwrap_or_default();
        if answer.is_empty() || answer.len() > LONGEST {
            return false;
        }
        let body = Serializer::new(String::new())
            .append_pair("secret", self.secret.expose())
            .append_pair("response", answer)
            .append_pair("remoteip", &ip.to_string())
            .finish();
        let request = app.http.post(SERVICE).header("content-type", "application/x-www-form-urlencoded");
        match app.fetch(request.body(body), LONGEST).await {
            Ok((200, body)) => self.is_enough(&body),
            Ok((status, _)) => {
                tracing::error!(status, "reCAPTCHA did not judge an answer");
                false
            }
            Err(error) => {
                tracing::error!(%error, "reCAPTCHA did not answer");
                false
            }
        }
    }

    fn is_enough(&self, body: &[u8]) -> bool {
        serde_json::from_slice(body).is_ok_and(|judged: Judgement| {
            judged.success && judged.score > self.min_score && judged.action == self.action
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::settings::tests::table;

    const ON: [(&str, &str); 3] = [("recaptchaEnabled", "true"), ("recaptchaSiteKey", "key"), ("siteSecret", "secret")];

    #[test]
    fn settings_are_complete_or_nothing_works() {
        assert!(Recaptcha::read(&table(&ON[1..])).unwrap().is_none());
        assert!(Recaptcha::read(&table(&ON)).unwrap().is_some());
        for (settings, name) in [
            (ON[..2].to_vec(), "siteSecret"),
            (vec![ON[0], ON[2]], "recaptchaSiteKey"),
            ([&ON[..], &[("recaptchaMinScore", "high")]].concat(), "recaptchaMinScore"),
            ([&ON[..], &[("recaptchaMinScore", "2")]].concat(), "recaptchaMinScore"),
        ] {
            assert_eq!(Recaptcha::read(&table(&settings)).err(), Some(Unreadable(name)));
        }
    }

    #[test]
    fn only_a_good_score_is_enough() {
        let own = [&ON[..], &[("recaptchaMinScore", "0.6")]].concat();
        let recaptcha = Recaptcha::read(&table(&own)).unwrap().unwrap();
        for (body, wanted) in [
            (r#"{"success": true, "score": 0.7, "action": "login"}"#, true),
            (r#"{"success": true, "score": 0.6, "action": "login"}"#, false),
            (r#"{"success": true, "action": "login"}"#, false),
            // One for another page of the same site.
            (r#"{"success": true, "score": 0.7, "action": "contact"}"#, false),
            (r#"{"success": true, "score": 0.7}"#, false),
            (r#"{"success": false, "score": 0.9, "action": "login"}"#, false),
            (r#"{"score": 0.9, "action": "login"}"#, false),
            ("nonsense", false),
        ] {
            assert_eq!(recaptcha.is_enough(body.as_bytes()), wanted, "{body}");
        }
    }
}
