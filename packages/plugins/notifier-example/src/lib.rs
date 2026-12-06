// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! An example notifier plugin. When a voter has cast all their ballots it
//! posts a signed notification to the URL of its configuration:
//!
//! ```json
//! {"url": "https://example.org/notifications", "issuer": "voting"}
//! ```
//!
//! The body is a compact JWS with the claims `iss`, `jti` (the notification
//! ID, the same on every retry), `election_event_id` and `username`. Any 2xx
//! answer is a delivery, `429` and `5xx` are retried and anything else is
//! final.

#[allow(warnings)]
mod bindings;

use bindings::sequent::notifier::signing::jws_sign;
use bindings::sequent::notifier::types::{Outcome, Request, Response};
use bindings::Guest;
use serde::Deserialize;
use serde_json::json;

const NAME: &str = "notifier-example";
const JWS_CONTENT_TYPE: &str = "application/jose";
const JWT_TYPE: &str = "JWT";
const REQUEST_TIMEOUT_MS: u32 = 10_000;
const RETRY_AFTER: &str = "retry-after";

#[derive(Deserialize)]
struct Config {
    url: String,
    issuer: String,
}

#[derive(Deserialize)]
struct VoterEvent {
    election_event_id: String,
    voter_id: String,
    username: Option<String>,
    all_ballots_cast: bool,
}

fn parse<'a, T: Deserialize<'a>>(what: &str, text: &'a str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|err| format!("Error reading the {what}: {err}"))
}

struct Component;

impl Guest for Component {
    fn name() -> String {
        NAME.to_string()
    }

    fn notification_key(event: String, _config: String) -> Result<Option<String>, String> {
        let event: VoterEvent = parse("event", &event)?;
        Ok(event.all_ballots_cast.then_some(event.voter_id))
    }

    fn build_request(
        notification_id: String,
        event: String,
        config: String,
    ) -> Result<Request, String> {
        let event: VoterEvent = parse("event", &event)?;
        let config: Config = parse("configuration", &config)?;
        let claims = json!({
            "iss": config.issuer,
            "jti": notification_id,
            "election_event_id": event.election_event_id,
            "username": event.username,
        });
        let jws = jws_sign(&claims.to_string(), Some(JWT_TYPE))?;
        Ok(Request {
            method: "POST".to_string(),
            url: config.url,
            headers: vec![("Content-Type".to_string(), JWS_CONTENT_TYPE.to_string())],
            body: jws.into_bytes(),
            timeout_ms: REQUEST_TIMEOUT_MS,
        })
    }

    fn classify_response(response: Response) -> Outcome {
        match response.status {
            200..=299 => Outcome::Delivered(None),
            429 => Outcome::Retry(
                response
                    .headers
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case(RETRY_AFTER))
                    .and_then(|(_, value)| value.trim().parse().ok()),
            ),
            500..=599 => Outcome::Retry(None),
            status => Outcome::Failed(Some(status.to_string())),
        }
    }

    fn build_reconciliation(notifications: String, config: String) -> Result<Vec<u8>, String> {
        let config: Config = parse("configuration", &config)?;
        let notifications: Vec<serde_json::Value> = parse("notifications", &notifications)?;
        let delivered: Vec<_> = notifications
            .iter()
            .filter(|notification| notification["status"] == "delivered")
            .map(|notification| {
                json!({
                    "jti": notification["notification_id"],
                    "username": notification["event"]["username"],
                    "delivered_at": notification["delivered_at"],
                })
            })
            .collect();
        let claims = json!({
            "iss": config.issuer,
            "total": delivered.len(),
            "notifications": delivered,
        });
        Ok(jws_sign(&claims.to_string(), None)?.into_bytes())
    }
}

bindings::export!(Component with_types_in bindings);
