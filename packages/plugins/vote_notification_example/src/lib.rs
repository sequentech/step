// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! An example vote notification plugin. When a voter has cast all their
//! ballots it posts a signed notification to the endpoint of its
//! configuration:
//!
//! ```json
//! {"endpoint": "https://example.org/notifications", "issuer": "voting", "audience": "receiver"}
//! ```
//!
//! Each hook takes a JSON object in a string and answers with JSON in a
//! string. The contract itself is in [`contract`].

#[allow(warnings)]
mod bindings;
pub mod contract;

use bindings::exports::plugins_manager::common::plugin_common::Guest as PluginCommonGuest;
use bindings::plugins_manager::common::types::Manifest;
use bindings::plugins_manager::signing::jws::sign;
use bindings::Guest;
use chrono::Utc;
use contract::{
    classify, notification_claims, notification_key, reconciliation_claims, Config, Reading,
    Record, VoterEvent, JWS_CONTENT_TYPE, JWT_TYPE, PLUGIN_NAME, REQUEST_TIMEOUT_MS,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Deserialize)]
struct KeyInput {
    event: VoterEvent,
}

#[derive(Deserialize)]
struct RequestInput {
    notification_id: String,
    event: VoterEvent,
    config: Config,
}

#[derive(Deserialize)]
struct ResponseInput {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

#[derive(Deserialize)]
struct ReconciliationInput {
    tenant_id: String,
    election_event_id: String,
    notifications: Vec<Record>,
    config: Config,
}

fn parse<T: DeserializeOwned>(input: &str) -> Result<T, String> {
    serde_json::from_str(input).map_err(|err| format!("Error reading the hook's input: {err}"))
}

struct Component;

impl Guest for Component {
    fn vote_notification_key(input: String) -> Result<String, String> {
        let input: KeyInput = parse(&input)?;
        Ok(json!({"key": notification_key(&input.event)?}).to_string())
    }

    fn vote_notification_request(input: String) -> Result<String, String> {
        let input: RequestInput = parse(&input)?;
        let claims = notification_claims(
            &input.notification_id,
            &input.event,
            &input.config,
            Utc::now(),
        )?;
        Ok(json!({
            "method": "POST",
            "url": input.config.endpoint,
            "headers": [["Content-Type", JWS_CONTENT_TYPE]],
            "body": sign(&claims.to_string(), Some(JWT_TYPE))?,
            "timeout_ms": REQUEST_TIMEOUT_MS,
        })
        .to_string())
    }

    fn vote_notification_response(input: String) -> Result<String, String> {
        let input: ResponseInput = parse(&input)?;
        Ok(
            match classify(input.status, &input.headers, &input.body, Utc::now()) {
                Reading::Delivered(code) => json!({"outcome": "delivered", "code": code}),
                Reading::Retry(seconds) => json!({"outcome": "retry", "retry_after_secs": seconds}),
                Reading::Failed(code) => json!({"outcome": "failed", "code": code}),
            }
            .to_string(),
        )
    }

    fn vote_notification_reconciliation(input: String) -> Result<String, String> {
        let input: ReconciliationInput = parse(&input)?;
        let claims = reconciliation_claims(
            &input.tenant_id,
            &input.election_event_id,
            &input.notifications,
            &input.config,
            &Uuid::new_v4().to_string(),
            Utc::now(),
        )?;
        sign(&claims.to_string(), Some(JWT_TYPE))
    }
}

impl PluginCommonGuest for Component {
    fn get_manifest() -> Manifest {
        Manifest {
            plugin_name: PLUGIN_NAME.to_string(),
            hooks: vec![
                "vote-notification-key".to_string(),
                "vote-notification-request".to_string(),
                "vote-notification-response".to_string(),
                "vote-notification-reconciliation".to_string(),
            ],
            routes: vec![],
            tasks: vec![],
        }
    }
}

bindings::export!(Component with_types_in bindings);
