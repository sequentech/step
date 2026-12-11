// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The example's contract, apart from the plugin interface so that it can be
//! tested natively: one notification per voter, when the voter has cast all
//! their ballots, posted as a signed JWT.

use chrono::{DateTime, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

pub const PLUGIN_NAME: &str = "vote-notification-example";
pub const VOTE_CAST: &str = "vote_cast";
/// Seconds a signed notification is valid for.
pub const SIGNATURE_LIFETIME_SECS: i64 = 300;
pub const REQUEST_TIMEOUT_MS: u64 = 10_000;
pub const JWS_CONTENT_TYPE: &str = "application/jose";
pub const JWT_TYPE: &str = "JWT";
const RETRY_AFTER: &str = "retry-after";

/// The `config` of the election event's settings.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where notifications are posted.
    pub endpoint: String,
    /// The `iss` claim: a name agreed with the receiver, not the realm's URL.
    pub issuer: String,
    /// The `aud` claim.
    pub audience: String,
}

/// What the plugin reads of a voter event.
#[derive(Debug, Clone, Deserialize)]
pub struct VoterEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub voter_id: String,
    pub username: Option<String>,
    pub cast_at: DateTime<Utc>,
    pub all_ballots_cast: bool,
}

/// A notification as a reconciliation lists it.
#[derive(Debug, Clone, Deserialize)]
pub struct Record {
    pub notification_id: String,
    pub event: VoterEvent,
}

/// How a response is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    Delivered(Option<String>),
    /// Send again after these seconds, or after the host's backoff.
    Retry(Option<u64>),
    Failed(Option<String>),
}

fn realm(tenant_id: &str, election_event_id: &str) -> String {
    format!("tenant-{tenant_id}-event-{election_event_id}")
}

/// ISO 8601 in UTC with milliseconds and `Z`.
fn timestamp(time: &DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The receiver knows the voter by their username, not by the platform's
/// user ID.
fn receiver_voter_id(event: &VoterEvent) -> Result<&str, String> {
    event
        .username
        .as_deref()
        .filter(|username| !username.is_empty())
        .ok_or_else(|| "The voter event has no username".to_string())
}

/// One notification per voter, when the voter has cast all their ballots. A
/// voter the receiver could not be told about (no username) is refused, so
/// neither a request nor a reconciliation ever meets one.
pub fn notification_key(event: &VoterEvent) -> Result<Option<String>, String> {
    if event.event_type != VOTE_CAST || !event.all_ballots_cast {
        return Ok(None);
    }
    receiver_voter_id(event)?;
    Ok(Some(event.voter_id.clone()))
}

/// The claims of a notification signed at `now`. Nothing about the area, the
/// elections, the ballots or their trackers is included.
pub fn notification_claims(
    notification_id: &str,
    event: &VoterEvent,
    config: &Config,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    Ok(json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "exp": now.timestamp() + SIGNATURE_LIFETIME_SECS,
        "jti": notification_id,
        "notification_id": notification_id,
        "election_event_id": event.election_event_id,
        "realm": realm(&event.tenant_id, &event.election_event_id),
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

/// `Retry-After` as seconds to wait from `now`: a number of seconds or an
/// HTTP date (RFC 9110). A date in the past is no wait, and part of a second
/// counts as a whole one, so the next attempt is never early.
fn retry_after(value: &str, now: DateTime<Utc>) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse() {
        return Some(seconds);
    }
    let wait = http_date(value)?.signed_duration_since(now);
    if wait <= TimeDelta::zero() {
        return Some(0);
    }
    let whole = wait.num_seconds();
    let seconds = whole + i64::from(wait > TimeDelta::seconds(whole));
    Some(seconds.unsigned_abs())
}

/// Reads a response: 2xx is delivered; `429`, `5xx` and `401` are tried
/// again, since a later attempt is signed again and can get past a clock
/// difference or keys the receiver has not loaded yet; any other answer is
/// final. The code is the `code` of a JSON body, or the status of a refusal.
pub fn classify(
    status: u16,
    headers: &[(String, String)],
    body: &str,
    now: DateTime<Utc>,
) -> Reading {
    let code = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|body| body.get("code")?.as_str().map(str::to_string));
    match status {
        200..=299 => Reading::Delivered(code),
        429 => Reading::Retry(
            headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(RETRY_AFTER))
                .and_then(|(_, value)| retry_after(value, now)),
        ),
        401 | 500..=599 => Reading::Retry(None),
        status => Reading::Failed(code.or_else(|| Some(status.to_string()))),
    }
}

/// The claims of the reconciliation: every voter who cast all their ballots,
/// whether or not their notification was delivered.
pub fn reconciliation_claims(
    tenant_id: &str,
    election_event_id: &str,
    records: &[Record],
    config: &Config,
    reconciliation_id: &str,
    now: DateTime<Utc>,
) -> Result<Value, String> {
    let votes = records
        .iter()
        .map(|record| {
            Ok(json!({
                "notification_id": record.notification_id,
                "voter_id": receiver_voter_id(&record.event)?,
                "voted_at": timestamp(&record.event.cast_at),
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({
        "iss": config.issuer,
        "aud": config.audience,
        "iat": now.timestamp(),
        "reconciliation_id": reconciliation_id,
        "election_event_id": election_event_id,
        "realm": realm(tenant_id, election_event_id),
        "generated_at": timestamp(&now),
        "total_voters": votes.len(),
        "votes": votes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TENANT: &str = "11111111-1111-4111-8111-111111111111";
    const EVENT: &str = "22222222-2222-4222-8222-222222222222";
    const NOTIFICATION: &str = "33333333-3333-4333-8333-333333333333";

    fn config() -> Config {
        serde_json::from_value(json!({
            "endpoint": "https://receiver.invalid/v1/vote-notifications",
            "issuer": "voting",
            "audience": "receiver",
        }))
        .unwrap()
    }

    fn event(all_ballots_cast: bool) -> Value {
        json!({
            "event_id": "00000000-0000-0000-0000-000000000000",
            "type": "vote_cast",
            "tenant_id": TENANT,
            "election_event_id": EVENT,
            "election_id": "00000000-0000-0000-0000-000000000000",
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

    fn headers(headers: &[(&str, &str)]) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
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
        let claims =
            notification_claims(NOTIFICATION, &voter_event(event(true)), &config(), now()).unwrap();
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
            assert!(notification_key(&completed).is_err());
            assert!(notification_claims(NOTIFICATION, &completed, &config(), now()).is_err());
            // Until the voter has finished, the username does not matter.
            let mut unfinished = event(false);
            unfinished["username"] = username;
            assert_eq!(notification_key(&voter_event(unfinished)).unwrap(), None);
        }
    }

    #[test]
    fn retry_after_is_read_as_seconds_or_as_a_date() {
        let retry = |value: &str| classify(429, &headers(&[("Retry-After", value)]), "", now());
        let wait = |secs| Reading::Retry(Some(secs));
        assert_eq!(retry(" 120 "), wait(120));
        // `now()` is 2026-01-02T03:04:10Z.
        assert_eq!(retry("Fri, 02 Jan 2026 03:05:10 GMT"), wait(60));
        assert_eq!(retry("Fri, 02 Jan 2026 03:00:00 GMT"), wait(0));
        assert_eq!(retry("soon"), Reading::Retry(None));
        // The two obsolete formats, one minute after `now()`.
        assert_eq!(retry("Friday, 02-Jan-26 03:05:10 GMT"), wait(60));
        assert_eq!(retry("Fri Jan  2 03:05:10 2026"), wait(60));
    }

    #[test]
    fn part_of_a_second_until_the_retry_date_counts_as_a_whole_one() {
        let date = headers(&[("Retry-After", "Fri, 02 Jan 2026 03:04:12 GMT")]);
        let wait = |now: &str| classify(429, &date, "", now.parse().unwrap());
        let secs = |secs| Reading::Retry(Some(secs));
        assert_eq!(wait("2026-01-02T03:04:10.400Z"), secs(2));
        // Less than a millisecond is still a wait.
        assert_eq!(wait("2026-01-02T03:04:11.9999995Z"), secs(1));
        assert_eq!(wait("2026-01-02T03:04:12Z"), secs(0));
    }

    #[test]
    fn responses_are_read_as_documented() {
        let read = |status: u16, body: &str| classify(status, &[], body, now());
        let some = |code: &str| Some(code.to_string());
        assert_eq!(
            read(202, r#"{"code":"accepted"}"#),
            Reading::Delivered(some("accepted"))
        );
        assert_eq!(read(204, ""), Reading::Delivered(None));
        assert_eq!(read(429, ""), Reading::Retry(None));
        assert_eq!(read(503, "<html>"), Reading::Retry(None));
        assert_eq!(
            read(401, r#"{"code":"bad_signature"}"#),
            Reading::Retry(None)
        );
        assert_eq!(read(401, ""), Reading::Retry(None));
        assert_eq!(
            read(400, r#"{"code":"unknown_realm"}"#),
            Reading::Failed(some("unknown_realm"))
        );
        assert_eq!(read(422, ""), Reading::Failed(some("422")));
        // Redirects are not followed.
        assert_eq!(read(302, ""), Reading::Failed(some("302")));
    }

    #[test]
    fn the_reconciliation_lists_every_voter_who_finished() {
        let mut second = event(true);
        second["username"] = json!("voter-username-2");
        let records: Vec<Record> = serde_json::from_value(json!([
            {"notification_id": "n-1", "key": "user-1", "event": event(true),
             "status": "delivered", "delivered_at": "2026-01-02T03:04:06Z"},
            {"notification_id": "n-2", "key": "user-2", "event": second,
             "status": "expired", "delivered_at": null},
        ]))
        .unwrap();
        let claims =
            reconciliation_claims(TENANT, EVENT, &records, &config(), "r-9", now()).unwrap();
        assert_eq!(
            claims,
            json!({
                "iss": "voting",
                "aud": "receiver",
                "iat": 1_767_323_050,
                "reconciliation_id": "r-9",
                "election_event_id": EVENT,
                "realm": realm(),
                "generated_at": "2026-01-02T03:04:10.000Z",
                "total_voters": 2,
                "votes": [
                    {"notification_id": "n-1", "voter_id": "voter-username-1",
                     "voted_at": "2026-01-02T03:04:05.678Z"},
                    {"notification_id": "n-2", "voter_id": "voter-username-2",
                     "voted_at": "2026-01-02T03:04:05.678Z"},
                ],
            })
        );
        let empty = reconciliation_claims(TENANT, EVENT, &[], &config(), "r-0", now()).unwrap();
        assert_eq!(empty["total_voters"], json!(0));
    }

    #[test]
    fn unknown_configuration_is_refused() {
        let parse = |value: Value| serde_json::from_value::<Config>(value);
        assert!(parse(json!({"endpoint": "x", "issuer": "i"})).is_err());
        assert!(
            parse(json!({"endpoint": "x", "issuer": "i", "audience": "a", "receipt": true}))
                .is_err()
        );
    }
}
