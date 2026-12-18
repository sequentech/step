// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The vote completion webhook: a notification when a voter has cast all
//! their ballots, or one in an election, posted as a signed JWT. What is sent, and how
//! the answer is read.

use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, SecondsFormat, Utc};
use sequent_core::services::keycloak::get_event_realm;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

/// Part of what a notification's ID is made of.
pub(super) const NAME: &str = "vote-completion-webhook";
/// Seconds a signed notification is valid for.
pub(super) const SIGNATURE_LIFETIME_SECS: i64 = 300;
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const JWS_CONTENT_TYPE: &str = "application/jose";
pub(super) const JWT_TYPE: &str = "JWT";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    /// Where notifications are posted.
    pub endpoint: String,
    /// The `iss` claim: a name agreed with the receiver, not the realm's URL.
    pub issuer: String,
    /// The `aud` claim.
    pub audience: String,
    /// The `code`s of the `401` answers that are tried again. Without it
    /// every `401` is; with it, a `401` with any other code, or none, is
    /// final.
    #[serde(default)]
    pub retryable_unauthorized_codes: Option<Vec<String>>,
    /// Certificates, in PEM, the endpoint is trusted with besides the public
    /// certificate authorities: for an endpoint whose certificate is
    /// self-signed or issued by a private authority.
    #[serde(default)]
    pub trusted_certificates: Option<String>,
}

impl WebhookConfig {
    /// The certificates of `trusted_certificates`. Setting it without a
    /// certificate in it is an error.
    pub(super) fn trusted_certificates(&self) -> Result<Vec<reqwest::Certificate>> {
        let Some(pem) = &self.trusted_certificates else {
            return Ok(Vec::new());
        };
        let certificates =
            reqwest::Certificate::from_pem_bundle(pem.as_bytes()).map_err(|err| {
                anyhow!("webhook.trusted_certificates is not PEM certificates: {err}")
            })?;
        if certificates.is_empty() {
            bail!("webhook.trusted_certificates has no certificate");
        }
        Ok(certificates)
    }
}

/// The notification of a voter who has cast all their ballots, or one in an
/// election. It names the voter by their username, as the receiver knows
/// them, and nothing about the area, the ballots or their trackers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notification {
    pub id: Uuid,
    pub username: String,
    /// The election the vote was cast in, when each election is notified of
    /// on its own.
    pub election_id: Option<Uuid>,
    /// When the vote that is notified of was cast.
    pub voted_at: DateTime<Utc>,
}

/// The claim that names the election of a notification.
const ELECTION_ID_CLAIM: &str = "election_id";

/// `claims` with the election of `notification`, when it names one.
fn with_election(mut claims: Value, notification: &Notification) -> Value {
    if let (Some(election_id), Some(claims)) = (notification.election_id, claims.as_object_mut()) {
        claims.insert(ELECTION_ID_CLAIM.to_string(), json!(election_id));
    }
    claims
}

/// The endpoint's answer to an attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Response {
    pub status: u16,
    /// The `Retry-After` header.
    pub retry_after: Option<String>,
    pub body: Vec<u8>,
}

/// How a response is read. A code is what the endpoint called its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Delivered(Option<String>),
    /// Send again after this long, or after the backoff.
    Retry(Option<Duration>),
    Failed(Option<String>),
}

/// ISO 8601 in UTC with milliseconds and `Z`.
fn claim_timestamp(time: &DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The claims of a notification signed at `now`.
pub(super) fn notification_claims(
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    notification: &Notification,
    config: &WebhookConfig,
    now: DateTime<Utc>,
) -> Value {
    let claims = json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "exp": now.timestamp() + SIGNATURE_LIFETIME_SECS,
        "jti": notification.id,
        "notification_id": notification.id,
        "election_event_id": election_event_id,
        "realm": get_event_realm(&tenant_id.to_string(), &election_event_id.to_string()),
        "voter_id": notification.username,
        "voted_at": claim_timestamp(&notification.voted_at),
    });
    with_election(claims, notification)
}

/// Reads a response: 2xx is delivered; `429`, `5xx` and `401` are tried
/// again, since a later attempt is signed again and can get past a clock
/// difference or keys the receiver has not loaded yet; any other answer is
/// final. A `429` may ask for a wait with `Retry-After` in seconds. The
/// settings can name the codes of the `401` answers worth trying again, and
/// then the others are final too. The code is the `code` of a JSON body, or
/// the status of a refusal.
pub(super) fn classify(response: &Response, config: &WebhookConfig) -> Outcome {
    let code = serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|body| body.get("code")?.as_str().map(str::to_string));
    match response.status {
        200..=299 => Outcome::Delivered(code),
        429 => Outcome::Retry(
            response
                .retry_after
                .as_deref()
                .and_then(|seconds| seconds.trim().parse().ok())
                .map(Duration::from_secs),
        ),
        500..=599 => Outcome::Retry(None),
        401 if retries_unauthorized(config, code.as_deref()) => Outcome::Retry(None),
        status => Outcome::Failed(code.or_else(|| Some(status.to_string()))),
    }
}

fn retries_unauthorized(config: &WebhookConfig, code: Option<&str>) -> bool {
    match &config.retryable_unauthorized_codes {
        None => true,
        Some(codes) => code.is_some_and(|code| codes.iter().any(|listed| listed == code)),
    }
}

/// The claims of the reconciliation: every notification the votes give,
/// whether or not it was delivered.
pub(super) fn reconciliation_claims(
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    notifications: &[Notification],
    config: &WebhookConfig,
    reconciliation_id: &Uuid,
    now: DateTime<Utc>,
) -> Value {
    let votes: Vec<Value> = notifications
        .iter()
        .map(|notification| {
            let entry = json!({
                "notification_id": notification.id,
                "voter_id": notification.username,
                "voted_at": claim_timestamp(&notification.voted_at),
            });
            with_election(entry, notification)
        })
        .collect();
    let voters: HashSet<&str> = notifications
        .iter()
        .map(|notification| notification.username.as_str())
        .collect();
    json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "reconciliation_id": reconciliation_id,
        "election_event_id": election_event_id,
        "realm": get_event_realm(&tenant_id.to_string(), &election_event_id.to_string()),
        "generated_at": claim_timestamp(&now),
        "total_voters": voters.len(),
        "votes": votes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "11111111-1111-4111-8111-111111111111";
    const EVENT: &str = "22222222-2222-4222-8222-222222222222";
    const NOTIFICATION: &str = "33333333-3333-4333-8333-333333333333";

    fn config() -> WebhookConfig {
        serde_json::from_value(json!({
            "endpoint": "https://receiver.invalid/v1/vote-notifications",
            "issuer": "voting",
            "audience": "receiver",
        }))
        .unwrap()
    }

    fn ids() -> (Uuid, Uuid) {
        (TENANT.parse().unwrap(), EVENT.parse().unwrap())
    }

    fn notification(id: Uuid, username: &str) -> Notification {
        Notification {
            id,
            username: username.to_string(),
            election_id: None,
            voted_at: "2026-01-02T03:04:05.678901Z".parse().unwrap(),
        }
    }

    #[test]
    fn a_notification_of_an_election_names_it() {
        let election = Uuid::from_u128(7);
        let of_election = Notification {
            election_id: Some(election),
            ..notification(Uuid::from_u128(1), "voter-username-1")
        };
        let (tenant, election_event) = ids();
        let claims = notification_claims(&tenant, &election_event, &of_election, &config(), now());
        assert_eq!(claims["election_id"], json!(election));
        let whole = notification(Uuid::from_u128(1), "voter-username-1");
        let claims = notification_claims(&tenant, &election_event, &whole, &config(), now());
        assert!(claims.get("election_id").is_none());

        // The reconciliation names it too, and counts each voter once.
        let other = Notification {
            election_id: Some(Uuid::from_u128(8)),
            ..of_election.clone()
        };
        let claims = reconciliation_claims(
            &tenant,
            &election_event,
            &[of_election, other],
            &config(),
            &Uuid::from_u128(9),
            now(),
        );
        assert_eq!(claims["total_voters"], json!(1));
        assert_eq!(claims["votes"][0]["election_id"], json!(election));
        assert_eq!(claims["votes"][1]["election_id"], json!(Uuid::from_u128(8)));
    }

    fn now() -> DateTime<Utc> {
        "2026-01-02T03:04:10Z".parse().unwrap()
    }

    fn response(status: u16, retry_after: Option<&str>, body: &str) -> Response {
        Response {
            status,
            retry_after: retry_after.map(str::to_string),
            body: body.as_bytes().to_vec(),
        }
    }

    fn realm() -> String {
        format!("tenant-{TENANT}-event-{EVENT}")
    }

    #[test]
    fn the_claims_are_the_documented_ones_and_nothing_else() {
        let (tenant, election_event) = ids();
        let claims = notification_claims(
            &tenant,
            &election_event,
            &notification(NOTIFICATION.parse().unwrap(), "voter-username-1"),
            &config(),
            now(),
        );
        assert_eq!(
            claims,
            json!({
                "iss": "voting",
                "aud": "receiver",
                "iat": 1_767_323_050,
                "exp": 1_767_323_350,
                "jti": NOTIFICATION,
                "notification_id": NOTIFICATION,
                "election_event_id": EVENT,
                "realm": realm(),
                "voter_id": "voter-username-1",
                "voted_at": "2026-01-02T03:04:05.678Z",
            })
        );
    }

    #[test]
    fn retry_after_is_read_as_seconds() {
        let retry = |value: &str| classify(&response(429, Some(value), ""), &config());
        assert_eq!(
            retry(" 120 "),
            Outcome::Retry(Some(Duration::from_secs(120)))
        );
        // A date is not read: the backoff applies.
        assert_eq!(retry("Fri, 02 Jan 2026 03:05:10 GMT"), Outcome::Retry(None));
        assert_eq!(retry("soon"), Outcome::Retry(None));
    }

    #[test]
    fn responses_are_read_as_documented() {
        let read = |status: u16, body: &str| classify(&response(status, None, body), &config());
        let some = |code: &str| Some(code.to_string());
        assert_eq!(
            read(202, r#"{"code":"accepted"}"#),
            Outcome::Delivered(some("accepted"))
        );
        assert_eq!(read(204, ""), Outcome::Delivered(None));
        assert_eq!(read(429, ""), Outcome::Retry(None));
        assert_eq!(read(503, "<html>"), Outcome::Retry(None));
        assert_eq!(
            read(401, r#"{"code":"bad_signature"}"#),
            Outcome::Retry(None)
        );
        assert_eq!(read(401, ""), Outcome::Retry(None));
        assert_eq!(
            read(400, r#"{"code":"unknown_realm"}"#),
            Outcome::Failed(some("unknown_realm"))
        );
        assert_eq!(read(422, ""), Outcome::Failed(some("422")));
        // Redirects are not followed.
        assert_eq!(read(302, ""), Outcome::Failed(some("302")));
    }

    #[test]
    fn the_reconciliation_lists_every_voter_who_finished() {
        let notifications = [
            notification(Uuid::from_u128(1), "voter-username-1"),
            notification(Uuid::from_u128(2), "voter-username-2"),
        ];
        let (tenant, election_event) = ids();
        let claims = reconciliation_claims(
            &tenant,
            &election_event,
            &notifications,
            &config(),
            &Uuid::from_u128(9),
            now(),
        );
        assert_eq!(
            claims,
            json!({
                "iss": "voting",
                "aud": "receiver",
                "iat": 1_767_323_050,
                "reconciliation_id": Uuid::from_u128(9),
                "election_event_id": EVENT,
                "realm": realm(),
                "generated_at": "2026-01-02T03:04:10.000Z",
                "total_voters": 2,
                "votes": [
                    {"notification_id": Uuid::from_u128(1), "voter_id": "voter-username-1",
                     "voted_at": "2026-01-02T03:04:05.678Z"},
                    {"notification_id": Uuid::from_u128(2), "voter_id": "voter-username-2",
                     "voted_at": "2026-01-02T03:04:05.678Z"},
                ],
            })
        );
        let empty = reconciliation_claims(
            &tenant,
            &election_event,
            &[],
            &config(),
            &Uuid::nil(),
            now(),
        );
        assert_eq!(empty["total_voters"], json!(0));
    }

    #[test]
    fn the_settings_choose_which_unauthorized_answers_are_retried() {
        let read = |codes: Value, body: &str| {
            let mut settings = json!({"endpoint": "x", "issuer": "i", "audience": "a"});
            if !codes.is_null() {
                settings["retryable_unauthorized_codes"] = codes;
            }
            let config: WebhookConfig = serde_json::from_value(settings).unwrap();
            classify(&response(401, None, body), &config)
        };
        let failed = |code: &str| Outcome::Failed(Some(code.to_string()));
        let listed = || json!(["bad_signature", "signature_expired"]);
        const EXPIRED: &str = r#"{"code":"signature_expired"}"#;
        const UNKNOWN_KEY: &str = r#"{"code":"unknown_key"}"#;

        assert_eq!(read(Value::Null, UNKNOWN_KEY), Outcome::Retry(None));
        assert_eq!(read(Value::Null, ""), Outcome::Retry(None));

        assert_eq!(read(listed(), EXPIRED), Outcome::Retry(None));
        assert_eq!(read(listed(), UNKNOWN_KEY), failed("unknown_key"));
        assert_eq!(read(listed(), ""), failed("401"));
        assert_eq!(read(listed(), r#"{"code":7}"#), failed("401"));

        assert_eq!(read(json!([]), EXPIRED), failed("signature_expired"));
        assert_eq!(read(json!([]), ""), failed("401"));
    }

    #[test]
    fn the_list_of_codes_does_not_change_other_answers() {
        let config: WebhookConfig = serde_json::from_value(json!({
            "endpoint": "x", "issuer": "i", "audience": "a",
            "retryable_unauthorized_codes": [],
        }))
        .unwrap();
        let read = |status: u16| classify(&response(status, None, ""), &config);
        assert_eq!(read(204), Outcome::Delivered(None));
        assert_eq!(read(429), Outcome::Retry(None));
        assert_eq!(read(503), Outcome::Retry(None));
        assert_eq!(read(403), Outcome::Failed(Some("403".to_string())));
    }

    #[test]
    fn unknown_configuration_is_refused() {
        let parse = |value: Value| serde_json::from_value::<WebhookConfig>(value);
        assert!(parse(json!({"endpoint": "x", "issuer": "i"})).is_err());
        assert!(
            parse(json!({"endpoint": "x", "issuer": "i", "audience": "a", "receipt": true}))
                .is_err()
        );
        assert!(parse(json!({
            "endpoint": "x", "issuer": "i", "audience": "a",
            "retryable_unauthorized_codes": "bad_signature",
        }))
        .is_err());
        let plain = parse(json!({"endpoint": "x", "issuer": "i", "audience": "a"})).unwrap();
        assert_eq!(plain.retryable_unauthorized_codes, None);
    }
}
