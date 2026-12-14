// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The vote completion webhook, the built-in contract: one notification per
//! voter, when the voter has cast all their ballots, posted as a signed JWT.

use crate::services::vote_notifications::contract::{
    Contract, Outcome, Record, Refused, Request, Response, Signer,
};
use crate::services::vote_notifications::event::{VoterEvent, VoterEventType};
use anyhow::Result;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use sequent_core::services::keycloak::get_event_realm;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

pub const NAME: &str = "vote-completion-webhook";
/// Seconds a signed notification is valid for.
pub const SIGNATURE_LIFETIME_SECS: i64 = 300;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub const JWS_CONTENT_TYPE: &str = "application/jose";
pub const JWT_TYPE: &str = "JWT";
const RETRY_AFTER: &str = "retry-after";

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
}

pub struct Webhook {
    config: WebhookConfig,
}

impl Webhook {
    pub fn new(config: WebhookConfig) -> Self {
        Self { config }
    }
}

/// ISO 8601 in UTC with milliseconds and `Z`.
fn timestamp(time: &DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The receiver knows the voter by their username, not by the platform's
/// user ID.
fn receiver_voter_id(event: &VoterEvent) -> Result<&str, Refused> {
    event
        .username
        .as_deref()
        .filter(|username| !username.is_empty())
        .ok_or_else(|| Refused("The voter event has no username".to_string()))
}

/// One notification per voter, when the voter has cast all their ballots. A
/// voter the receiver could not be told about (no username) is refused, so
/// neither a request nor a reconciliation ever meets one.
pub fn notification_key(event: &VoterEvent) -> Result<Option<String>> {
    if event.event_type != VoterEventType::VoteCast || !event.all_ballots_cast {
        return Ok(None);
    }
    receiver_voter_id(event)?;
    Ok(Some(event.voter_id.clone()))
}

/// The claims of a notification signed at `now`. Nothing about the area, the
/// elections, the ballots or their trackers is included.
pub fn notification_claims(
    notification_id: &Uuid,
    event: &VoterEvent,
    config: &WebhookConfig,
    now: DateTime<Utc>,
) -> Result<Value> {
    Ok(json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "exp": now.timestamp() + SIGNATURE_LIFETIME_SECS,
        "jti": notification_id,
        "notification_id": notification_id,
        "election_event_id": event.election_event_id,
        "realm": get_event_realm(
            &event.tenant_id.to_string(),
            &event.election_event_id.to_string(),
        ),
        "voter_id": receiver_voter_id(event)?,
        "voted_at": timestamp(&event.cast_at),
    }))
}

/// The obsolete HTTP date formats a recipient must still accept (RFC 9110,
/// section 5.6.7): RFC 850 and `asctime`. Both are in UTC.
const OBSOLETE_HTTP_DATES: [&str; 2] = ["%A, %d-%b-%y %H:%M:%S GMT", "%a %b %e %H:%M:%S %Y"];

fn http_date(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(date) = DateTime::parse_from_rfc2822(value) {
        return Some(date.with_timezone(&Utc));
    }
    OBSOLETE_HTTP_DATES.iter().find_map(|format| {
        NaiveDateTime::parse_from_str(value, format)
            .ok()
            .map(|date| date.and_utc())
    })
}

/// `Retry-After` as a wait from `now`: a number of seconds or an HTTP date
/// (RFC 9110). A date in the past is no wait, and part of a second counts as
/// a whole one, so the next attempt is never early.
fn retry_after(value: &str, now: DateTime<Utc>) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse() {
        return Some(Duration::from_secs(seconds));
    }
    let wait = http_date(value)?.signed_duration_since(now);
    if wait <= TimeDelta::zero() {
        return Some(Duration::ZERO);
    }
    let whole = wait.num_seconds();
    let seconds = whole + i64::from(wait > TimeDelta::seconds(whole));
    Some(Duration::from_secs(seconds.unsigned_abs()))
}

/// Reads a response: 2xx is delivered; `429`, `5xx` and `401` are tried
/// again, since a later attempt is signed again and can get past a clock
/// difference or keys the receiver has not loaded yet; any other answer is
/// final. The settings can name the codes of the `401` answers worth trying
/// again, and then the others are final too. The code is the `code` of a
/// JSON body, or the status of a refusal.
pub fn classify(response: &Response, config: &WebhookConfig, now: DateTime<Utc>) -> Outcome {
    let code = serde_json::from_slice::<Value>(&response.body)
        .ok()
        .and_then(|body| body.get("code")?.as_str().map(str::to_string));
    match response.status {
        200..=299 => Outcome::Delivered(code),
        429 => Outcome::Retry(
            response
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(RETRY_AFTER))
                .and_then(|(_, value)| retry_after(value, now)),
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

/// The claims of the reconciliation: every voter who cast all their ballots,
/// whether or not their notification was delivered.
pub fn reconciliation_claims(
    tenant_id: &Uuid,
    election_event_id: &Uuid,
    records: &[Record],
    config: &WebhookConfig,
    reconciliation_id: &Uuid,
    now: DateTime<Utc>,
) -> Result<Value> {
    let votes = records
        .iter()
        .map(|record| {
            Ok(json!({
                "notification_id": record.notification_id,
                "voter_id": receiver_voter_id(&record.event)?,
                "voted_at": timestamp(&record.event.cast_at),
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "reconciliation_id": reconciliation_id,
        "election_event_id": election_event_id,
        "realm": get_event_realm(&tenant_id.to_string(), &election_event_id.to_string()),
        "generated_at": timestamp(&now),
        "total_voters": votes.len(),
        "votes": votes,
    }))
}

#[async_trait]
impl Contract for Webhook {
    fn name(&self) -> &str {
        NAME
    }

    async fn notification_key(&self, event: &VoterEvent) -> Result<Option<String>> {
        notification_key(event)
    }

    async fn build_request(
        &self,
        notification_id: &Uuid,
        event: &VoterEvent,
        signer: &Arc<dyn Signer>,
    ) -> Result<Request> {
        let claims = notification_claims(notification_id, event, &self.config, Utc::now())?;
        Ok(Request {
            method: "POST".to_string(),
            url: self.config.endpoint.clone(),
            headers: vec![("Content-Type".to_string(), JWS_CONTENT_TYPE.to_string())],
            body: signer
                .jws_sign(&claims.to_string(), Some(JWT_TYPE))?
                .into_bytes(),
            timeout: REQUEST_TIMEOUT,
        })
    }

    async fn classify_response(&self, response: &Response) -> Result<Outcome> {
        Ok(classify(response, &self.config, Utc::now()))
    }

    async fn build_reconciliation(
        &self,
        tenant_id: &Uuid,
        election_event_id: &Uuid,
        records: &[Record],
        signer: &Arc<dyn Signer>,
    ) -> Result<Vec<u8>> {
        let claims = reconciliation_claims(
            tenant_id,
            election_event_id,
            records,
            &self.config,
            &Uuid::new_v4(),
            Utc::now(),
        )?;
        Ok(signer
            .jws_sign(&claims.to_string(), Some(JWT_TYPE))?
            .into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::vote_notifications::marker::Status;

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

    fn event(all_ballots_cast: bool) -> Value {
        json!({
            "event_id": Uuid::nil(),
            "type": "vote_cast",
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "election_id": Uuid::nil(),
            "voter_id": "user-1",
            "username": "voter-username-1",
            "cast_at": "2026-01-02T03:04:05.678901Z",
            "all_ballots_cast": all_ballots_cast,
        })
    }

    fn voter_event(value: Value) -> VoterEvent {
        serde_json::from_value(value).unwrap()
    }

    fn now() -> DateTime<Utc> {
        "2026-01-02T03:04:10Z".parse().unwrap()
    }

    fn response(status: u16, headers: &[(&str, &str)], body: &str) -> Response {
        Response {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn realm() -> String {
        format!("tenant-{TENANT}-event-{EVENT}")
    }

    #[test]
    fn notifies_once_per_voter_when_all_ballots_are_cast() {
        assert_eq!(notification_key(&voter_event(event(false))).unwrap(), None);
        assert_eq!(
            notification_key(&voter_event(event(true))).unwrap(),
            Some("user-1".to_string())
        );
    }

    #[test]
    fn the_claims_are_the_documented_ones_and_nothing_else() {
        let id: Uuid = NOTIFICATION.parse().unwrap();
        let claims = notification_claims(&id, &voter_event(event(true)), &config(), now()).unwrap();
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
    fn a_completed_voter_without_a_username_gets_no_notification() {
        for username in [Value::Null, json!("")] {
            let mut completed = event(true);
            completed["username"] = username.clone();
            let completed = voter_event(completed);
            let refusal = notification_key(&completed).unwrap_err();
            assert!(refusal.is::<Refused>());
            assert!(notification_claims(&Uuid::nil(), &completed, &config(), now()).is_err());
            // Until the voter has finished, the username does not matter.
            let mut unfinished = event(false);
            unfinished["username"] = username;
            assert_eq!(notification_key(&voter_event(unfinished)).unwrap(), None);
        }
    }

    #[test]
    fn retry_after_is_read_as_seconds_or_as_a_date() {
        let retry = |value: &str| {
            classify(
                &response(429, &[("Retry-After", value)], ""),
                &config(),
                now(),
            )
        };
        let wait = |secs| Outcome::Retry(Some(Duration::from_secs(secs)));
        assert_eq!(retry(" 120 "), wait(120));
        // `now()` is 2026-01-02T03:04:10Z.
        assert_eq!(retry("Fri, 02 Jan 2026 03:05:10 GMT"), wait(60));
        assert_eq!(retry("Fri, 02 Jan 2026 03:00:00 GMT"), wait(0));
        assert_eq!(retry("soon"), Outcome::Retry(None));
        // The two obsolete formats, one minute after `now()`.
        assert_eq!(retry("Friday, 02-Jan-26 03:05:10 GMT"), wait(60));
        assert_eq!(retry("Fri Jan  2 03:05:10 2026"), wait(60));
    }

    #[test]
    fn part_of_a_second_until_the_retry_date_counts_as_a_whole_one() {
        let date = response(429, &[("Retry-After", "Fri, 02 Jan 2026 03:04:12 GMT")], "");
        let wait = |now: &str| classify(&date, &config(), now.parse().unwrap());
        let secs = |secs| Outcome::Retry(Some(Duration::from_secs(secs)));
        assert_eq!(wait("2026-01-02T03:04:10.400Z"), secs(2));
        // Less than a millisecond is still a wait.
        assert_eq!(wait("2026-01-02T03:04:11.9999995Z"), secs(1));
        assert_eq!(wait("2026-01-02T03:04:12Z"), secs(0));
    }

    #[test]
    fn responses_are_read_as_documented() {
        let read =
            |status: u16, body: &str| classify(&response(status, &[], body), &config(), now());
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
        let mut second = event(true);
        second["username"] = json!("voter-username-2");
        let record = |id: u128, status: Status, event: Value| Record {
            notification_id: Uuid::from_u128(id),
            key: String::new(),
            event: voter_event(event),
            status: Some(status),
            delivered_at: None,
        };
        let records = [
            record(1, Status::Delivered, event(true)),
            record(2, Status::Expired, second),
        ];
        let (tenant, election_event): (Uuid, Uuid) =
            (TENANT.parse().unwrap(), EVENT.parse().unwrap());
        let claims = reconciliation_claims(
            &tenant,
            &election_event,
            &records,
            &config(),
            &Uuid::from_u128(9),
            now(),
        )
        .unwrap();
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
        )
        .unwrap();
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
            classify(&response(401, &[], body), &config, now())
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
        let read = |status: u16| classify(&response(status, &[], ""), &config, now());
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
