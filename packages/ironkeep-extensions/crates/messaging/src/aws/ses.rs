// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Mail through SES, instead of the mail server of a realm.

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
use sequent_common::remote::Failure;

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
        _settings: &'a Map<String>,
        mail: &'a Envelope,
    ) -> BoxFuture<'a, Result<(), MailError>> {
        Box::pin(async move {
            let request = Request {
                host: "email",
                path: "/",
                content_type: "application/x-www-form-urlencoded; charset=utf-8",
                body: form(mail).into_bytes(),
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

fn form(mail: &Envelope) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("Action", "SendRawEmail"),
            ("Version", "2010-12-01"),
            ("Source", &mail.from),
            ("Destinations.member.1", &mail.to),
            ("RawMessage.Data", &b64(&mail.message)),
        ])
        .finish()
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
