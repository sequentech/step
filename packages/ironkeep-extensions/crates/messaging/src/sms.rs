// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ways in which this server sends SMS by itself.

use crate::{
    aws,
    channel::{Channel, Reason},
    destination::mask,
};
use ironkeep::{
    ik_core::{App, text::Texts},
    ik_crypto::Secret,
};
use sequent_common::remote::{Failure, exchange};
use serde::Deserialize;
use std::sync::{Arc, Mutex, PoisonError};

/// The text with a code. It is the only one that a service for codes sends, and in its own words.
pub const CODE_KEY: &str = "messageOtp.sendCode.sms.text";
/// Bytes of an answer.
const LARGEST: usize = 64 << 10;

/// The provider of the option `spi-sms-sender-provider`.
#[derive(Clone, Debug, Default)]
pub enum Sms {
    #[default]
    None,
    Aws(aws::sns::Sns),
    Twilio(Twilio),
    /// Writes to the log that there was something to send, for servers of developers.
    Dummy,
    /// Keeps what it should send, for tests.
    Kept(Outbox),
}

/// What tests find instead of SMS: number and text.
pub type Outbox = Arc<Mutex<Vec<(String, String)>>>;

/// Why an SMS was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SmsError {
    #[error("There is no provider for SMS")]
    NoProvider,
    #[error("{}", Reason::OnlyCodes)]
    OnlyCodes,
    #[error("SMS delivery failed: {0}")]
    NoAnswer(#[from] Failure),
    #[error("SMS delivery failed with status {0}")]
    Refused(u16),
    #[error("SMS delivery failed: there are no credentials")]
    NoCredentials,
}

impl Sms {
    pub(crate) fn read(
        option: &impl Fn(&str) -> Option<String>,
        environment: &impl Fn(&str) -> Option<String>,
    ) -> Self {
        let provider = option("spi-sms-sender--provider").unwrap_or_default();
        match provider.trim() {
            "aws" => {
                let find = |name: &str| option(&format!("spi-sms-sender--aws--{name}"));
                let setting = |names: [&str; 2]| names.into_iter().find_map(find);
                Self::Aws(aws::sns::Sns {
                    sender_id: setting(["sender-id", "senderId"]),
                    origination_number: setting(["origination-number", "originationNumber"]),
                })
            }
            "dummy" => Self::Dummy,
            "twilio-verify" => Twilio::read(environment).map_or(Self::None, Self::Twilio),
            "" => Self::None,
            other => {
                tracing::warn!(other, "There is no such provider for SMS, so none are sent");
                Self::None
            }
        }
    }

    /// Whether it can send nothing but codes, in words that are not ours.
    pub fn sends_only_codes(&self) -> bool {
        matches!(self, Self::Twilio(_))
    }

    /// Sends one of our texts to a number. The answer is what the provider calls the message, if it needs to hear later
    /// whether the code was right.
    pub async fn send(
        &self,
        app: &App,
        texts: &Texts,
        number: &str,
        key: &str,
        args: &[&str],
    ) -> Result<Option<String>, SmsError> {
        let number = number.trim();
        let result = match self {
            Self::None => Err(SmsError::NoProvider),
            Self::Aws(sns) => sns.publish(app, number, &texts.get(key, args)).await.map(|()| None),
            Self::Twilio(twilio) => twilio.send(app, number, key, args).await.map(Some),
            Self::Dummy => Ok(None),
            Self::Kept(outbox) => {
                let message = (number.to_owned(), texts.get(key, args).into_owned());
                outbox.lock().unwrap_or_else(PoisonError::into_inner).push(message);
                Ok(None)
            }
        };
        let to = mask(Channel::Sms, number);
        match &result {
            Ok(_) => tracing::info!(to, key, "An SMS was sent"),
            Err(error) => tracing::warn!(to, key, %error, "An SMS was not sent"),
        }
        result
    }

    /// Whether [`Self::feedback`] tells anybody anything.
    pub fn wants_feedback(&self) -> bool {
        matches!(self, Self::Twilio(_))
    }

    /// Tells the provider what became of a code that it sent: whether it was right in the end.
    pub async fn feedback(&self, app: &App, reference: &str, was_right: bool) -> Result<(), SmsError> {
        match self {
            Self::Twilio(twilio) => twilio.feedback(app, reference, was_right).await,
            _ => Ok(()),
        }
    }
}

/// The service of Twilio that sends codes.
#[derive(Clone, Debug)]
pub struct Twilio {
    base: String,
    account: String,
    service: String,
    token: Secret,
}

#[derive(Deserialize)]
struct Verification {
    sid: String,
}

impl Twilio {
    /// `base` is where the service is, for tests that stand in for it.
    pub fn new(base: String, account: String, service: String, token: Secret) -> Self {
        Self { base, account, service, token }
    }

    fn read(environment: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let read = |name: &str| {
            let value = environment(name).filter(|value| !value.trim().is_empty());
            if value.is_none() {
                tracing::warn!(name, "The provider for SMS needs a variable, so none are sent");
            }
            value
        };
        Some(Self::new(
            "https://verify.twilio.com".to_owned(),
            read("TWILIO_ACCOUNT_SID")?,
            read("TWILIO_SERVICE_SID")?,
            Secret::new(read("TWILIO_AUTH_TOKEN")?),
        ))
    }

    async fn send(&self, app: &App, number: &str, key: &str, args: &[&str]) -> Result<String, SmsError> {
        // The code comes after the name of the realm.
        let code = args.get(1).filter(|_| key == CODE_KEY).ok_or(SmsError::OnlyCodes)?;
        let form = [("To", number), ("Channel", "sms"), ("CustomCode", code)];
        let answer = self.post(app, "", &form).await?;
        answer.json::<Verification>().map(|verification| verification.sid).ok_or(SmsError::NoAnswer(Failure::Broken))
    }

    async fn feedback(&self, app: &App, reference: &str, was_right: bool) -> Result<(), SmsError> {
        let is_reference = !reference.is_empty() && reference.bytes().all(|byte| byte.is_ascii_alphanumeric());
        if !is_reference {
            return Ok(());
        }
        let status = if was_right { "approved" } else { "canceled" };
        self.post(app, &format!("/{reference}"), &[("Status", status)]).await.map(drop)
    }

    async fn post(
        &self,
        app: &App,
        path: &str,
        form: &[(&str, &str)],
    ) -> Result<sequent_common::remote::Answer, SmsError> {
        let url = format!("{}/v2/Services/{}/Verifications{path}", self.base, self.service);
        let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
        let request = app
            .http
            .post(url)
            .basic_auth(&self.account, Some(self.token.expose()))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body);
        let answer = exchange(request, LARGEST).await?;
        if answer.is_good() { Ok(answer) } else { Err(SmsError::Refused(answer.status)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Messaging, Post, State,
        channel::Courier,
        post::{Code, CodeTo, NotSent},
        sender::Policy,
    };
    use axum::{
        Form, Json, Router,
        http::{HeaderMap, StatusCode, Uri},
        response::IntoResponse,
        routing::post,
    };
    use ik_testkit::TestApp;
    use ironkeep::ik_crypto::encoding::b64;
    use serde_json::json;
    use std::collections::BTreeMap;

    const NUMBER: &str = "+34600111222";

    fn provider(name: &str, environment: &[(&str, &str)]) -> Sms {
        let find = |name: &str| environment.iter().find(|(key, _)| *key == name).map(|(_, value)| (*value).to_owned());
        Sms::read(&|option: &str| (option == "spi-sms-sender--provider").then(|| name.to_owned()), &find)
    }

    /// Sends the code 123456, or a link, in the realm `acme`.
    async fn send(app: &App, sms: &Sms, is_link: bool) -> Result<crate::CodeOutcome, NotSent> {
        let messaging = Messaging { harvest: None, policy: Policy::KeycloakOnly, sms: sms.clone() };
        let realm = app.realm("acme").await.unwrap().unwrap();
        let post = Post { app, realm: &realm, texts: &realm.texts_for("en"), messaging: &messaging };
        let to = CodeTo::Courier { courier: Courier::Sms, email: None, number: Some(NUMBER) };
        post.send_code(None, None, to, Code { id: "1", secret: "123456", is_link, seconds: 300, until: 0 }).await
    }

    async fn app() -> TestApp {
        let app = TestApp::new().await;
        app.create(json!({"realm": "acme", "enabled": true})).await;
        app
    }

    #[tokio::test]
    async fn the_provider_of_developers_takes_every_code() {
        let app = app().await;
        for is_link in [false, true] {
            let outcome = send(&app, &provider("dummy", &[]), is_link).await.unwrap();
            assert_eq!((outcome.state, &*outcome.sent[0].to), (State::Accepted, "+34 ••• ••• 222"));
        }
        // Whoever has forgotten the option hears of it.
        for name in ["", "pigeon"] {
            assert!(matches!(send(&app, &provider(name, &[]), false).await, Err(NotSent::Sms(SmsError::NoProvider))));
        }
    }

    /// What it was asked: the address, who asks, and the form.
    type Asked = Arc<Mutex<Vec<(String, String, BTreeMap<String, String>)>>>;

    /// Answers like the service of Twilio.
    async fn twilio(status: Arc<Mutex<StatusCode>>) -> (String, Asked) {
        let asked = Asked::default();
        let kept = asked.clone();
        let answer = async move |uri: Uri, headers: HeaderMap, Form(form): Form<BTreeMap<String, String>>| {
            let who = headers["authorization"].to_str().unwrap().to_owned();
            kept.lock().unwrap().push((uri.path().to_owned(), who, form));
            (*status.lock().unwrap(), Json(json!({"sid": "VE1", "status": "pending"}))).into_response()
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, Router::new().fallback(post(answer))).await });
        (base, asked)
    }

    #[tokio::test]
    async fn twilio_sends_codes_and_hears_what_became_of_them() {
        let account = [("TWILIO_ACCOUNT_SID", "AC1"), ("TWILIO_SERVICE_SID", "VA1"), ("TWILIO_AUTH_TOKEN", "s3cret")];
        let status = Arc::new(Mutex::new(StatusCode::CREATED));
        let (base, asked) = twilio(status.clone()).await;
        let Sms::Twilio(twilio) = provider("twilio-verify", &account) else { panic!("there is no such provider") };
        assert_eq!(twilio.base, "https://verify.twilio.com");
        let sms = Sms::Twilio(Twilio { base, ..twilio });
        let app = app().await;

        let outcome = send(&app, &sms, false).await.unwrap();
        assert_eq!((outcome.state, outcome.sms_reference.as_deref()), (State::Accepted, Some("VE1")));
        sms.feedback(&app, "VE1", true).await.unwrap();
        sms.feedback(&app, "VE1", false).await.unwrap();
        // This is no id of theirs, so it does not become part of an address.
        sms.feedback(&app, "../VE1", true).await.unwrap();
        // They send nothing but codes, in words of their own.
        assert!(matches!(send(&app, &sms, true).await, Err(NotSent::Refused(Reason::OnlyCodes))));
        let texts = app.load("acme").await.texts_for("en");
        assert_eq!(sms.send(&app, &texts, NUMBER, "some.notice", &["acme", "5"]).await, Err(SmsError::OnlyCodes));

        let form = |fields: &[(&str, &str)]| {
            fields.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect::<BTreeMap<_, _>>()
        };
        let who = format!("Basic {}", b64("AC1:s3cret"));
        let all = "/v2/Services/VA1/Verifications";
        let expected = [
            (all.to_owned(), form(&[("To", NUMBER), ("Channel", "sms"), ("CustomCode", "123456")])),
            (format!("{all}/VE1"), form(&[("Status", "approved")])),
            (format!("{all}/VE1"), form(&[("Status", "canceled")])),
        ];
        assert_eq!(*asked.lock().unwrap(), expected.map(|(path, form)| (path, who.clone(), form)));

        *status.lock().unwrap() = StatusCode::TOO_MANY_REQUESTS;
        assert!(matches!(send(&app, &sms, false).await, Err(NotSent::Sms(SmsError::Refused(429)))));
        // Without all of its settings there is none.
        assert!(matches!(provider("twilio-verify", &account[..2]), Sms::None));
    }
}
