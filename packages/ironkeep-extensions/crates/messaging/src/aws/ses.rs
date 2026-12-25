// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Mail through SES, instead of the mail server of a realm.
//!
//! What this server writes itself goes there in parts, by `SendEmail`: the role of the server needs no more than that. A mail
//! that does not fit into those parts goes as it is, by `SendRawEmail`.

use super::{AwsError, Request, call};
use futures_util::future::BoxFuture;
use ironkeep::{
    ik_core::{
        App, Realm,
        extend::{Carrier, Envelope},
        mail::MailError,
    },
    ik_crypto::encoding::b64,
    ik_model::Map,
};
use mail_parser::{Message, MessageParser};
use sequent_common::remote::Failure;

/// The headers of the mails that this server writes. SES sets those itself that are not in the parts, or does without.
const USUAL: [&str; 11] = [
    "From",
    "Reply-To",
    "To",
    "Subject",
    "Date",
    "Message-ID",
    "MIME-Version",
    "Content-Type",
    "Content-Language",
    "Auto-Submitted",
    "X-Auto-Response-Suppress",
];

/// The provider `aws-ses` of the option `spi-email-sender--provider`.
pub struct Ses;

impl Carrier for Ses {
    fn id(&self) -> &'static str {
        "aws-ses"
    }

    fn send<'a>(
        &'a self,
        app: &'a App,
        _realm: &'a Realm,
        settings: &'a Map<String>,
        mail: &'a Envelope,
    ) -> BoxFuture<'a, Result<(), MailError>> {
        Box::pin(async move {
            let request = Request {
                host: "email",
                path: "/",
                content_type: "application/x-www-form-urlencoded; charset=utf-8",
                body: form(mail, settings).into_bytes(),
            };
            let answer = call(app, "ses", request).await.map_err(mail_error)?;
            match answer.status {
                200..300 => Ok(()),
                // The text of the answer may repeat addresses, so only the status goes on.
                status => Err(MailError::Refused(if status >= 500 { 451 } else { 554 })),
            }
        })
    }
}

fn form(mail: &Envelope, settings: &Map<String>) -> String {
    let message = MessageParser::default().parse(&mail.message);
    let fields = message.and_then(|message| in_parts(mail, &message, settings)).unwrap_or_else(|| as_it_is(mail));
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("Version", "2010-12-01")
        .extend_pairs(fields)
        .finish()
}

/// None if there is something in the mail that would get lost.
fn in_parts(mail: &Envelope, message: &Message<'_>, settings: &Map<String>) -> Option<Vec<(&'static str, String)>> {
    let is_usual = |name: &str| USUAL.iter().any(|usual| usual.eq_ignore_ascii_case(name));
    // Both texts, and what holds them together.
    let is_whole = message.parts().len() == 3 && message.is_content_type("multipart", "alternative");
    let headers = message.headers();
    if !is_whole || message.has_attachments() || !headers.iter().all(|header| is_usual(header.raw_name())) {
        return None;
    }
    // With the name, in the letters that a header can have, and in one line.
    let address = |header: &'static str| {
        let value = String::from_utf8_lossy(headers.get(header)?.raw_value()).replace("\r\n", "");
        Some(value.trim().to_owned())
    };
    let text = message.body_text(0)?.into_owned();
    let html = message.body_html(0)?.into_owned();
    let utf8 = || "UTF-8".to_owned();
    let mut fields = vec![
        ("Action", "SendEmail".to_owned()),
        ("Source", address("From")?),
        ("Destination.ToAddresses.member.1", mail.to.clone()),
        ("Message.Subject.Data", mail.subject.clone()),
        ("Message.Subject.Charset", utf8()),
        ("Message.Body.Text.Data", text),
        ("Message.Body.Text.Charset", utf8()),
        ("Message.Body.Html.Data", html),
        ("Message.Body.Html.Charset", utf8()),
    ];
    // Without one, answers go to the sender anyway.
    if settings.get("replyTo").is_some_and(|address| !address.trim().is_empty()) {
        fields.push(("ReplyToAddresses.member.1", address("Reply-To")?));
    }
    Some(fields)
}

fn as_it_is(mail: &Envelope) -> Vec<(&'static str, String)> {
    vec![
        ("Action", "SendRawEmail".to_owned()),
        ("Source", mail.from.clone()),
        ("Destinations.member.1", mail.to.clone()),
        ("RawMessage.Data", b64(&mail.message)),
    ]
}

fn mail_error(error: AwsError) -> MailError {
    match error {
        AwsError::NoCredentials(_) => MailError::Login,
        AwsError::NoRegion => MailError::NoServer,
        // Nothing arrived there, or nobody knows.
        AwsError::NoAnswer(Failure::Unreachable) => MailError::Unreachable,
        AwsError::NoAnswer(failure) => MailError::Internal(failure.to_string()),
    }
}
