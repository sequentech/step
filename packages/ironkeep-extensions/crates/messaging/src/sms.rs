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
    fn read(environment: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let read = |name: &str| {
            let value = environment(name).filter(|value| !value.trim().is_empty());
            if value.is_none() {
                tracing::warn!(name, "The provider for SMS needs a variable, so none are sent");
            }
            value
        };
        Some(Self {
            base: "https://verify.twilio.com".to_owned(),
            account: read("TWILIO_ACCOUNT_SID")?,
            service: read("TWILIO_SERVICE_SID")?,
            token: Secret::new(read("TWILIO_AUTH_TOKEN")?),
        })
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
