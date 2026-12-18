// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The public "Locate your ballot" check.
//!
//! Anyone who holds a Ballot ID can ask whether that ballot is recorded in
//! the ballot box of an election, without logging in. The answer is found or
//! not found and nothing else: no ballot content, voter, area, time or cast
//! order. An election event allows it with its `public_ballot_lookup_policy`.
//!
//! Browsers reach it through Hasura's `public_locate_ballot` action, which the
//! `unauthorized` role may call; harvest itself is not published. Errors are
//! answered in the shape Hasura passes on to the caller: a `4xx` status with
//! a `message` and an `extensions.code`.
//!
//! The route takes no credentials, so it bounds its own use of the database:
//! at most [`max_concurrent_lookups`] lookups run at once in a harvest
//! process, each gives up after [`LOOKUP_TIMEOUT`], and the rest are refused
//! without touching the database. Lookups therefore cannot take the
//! connections that casting a vote needs.

use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::response::{self, Responder, Response};
use rocket::serde::json::Json;
use rocket::Request;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::Semaphore;
use tracing::{error, info, instrument};
use uuid::Uuid;
use windmill::postgres::cast_vote::is_ballot_publicly_recorded;
use windmill::services::database::get_hasura_pool;
use windmill::services::electoral_log::BALLOT_ID_LENGTH_CHARS;

/// Sets how many lookups a harvest process runs at once. Each one holds a
/// database connection, so keep it well below the size of the pool.
pub const MAX_CONCURRENT_LOOKUPS_ENV: &str =
    "PUBLIC_BALLOT_LOOKUP_MAX_CONCURRENT";
const DEFAULT_MAX_CONCURRENT_LOOKUPS: usize = 4;
/// How long a lookup may wait for a connection, and how long its query may
/// run. An indexed lookup takes a few milliseconds.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);

fn parse_max_concurrent_lookups(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|max| *max > 0)
        .unwrap_or(DEFAULT_MAX_CONCURRENT_LOOKUPS)
}

fn max_concurrent_lookups() -> usize {
    parse_max_concurrent_lookups(
        std::env::var(MAX_CONCURRENT_LOOKUPS_ENV).ok().as_deref(),
    )
}

fn lookup_permits() -> &'static Semaphore {
    static PERMITS: OnceLock<Semaphore> = OnceLock::new();
    PERMITS.get_or_init(|| Semaphore::new(max_concurrent_lookups()))
}

#[derive(Deserialize)]
pub struct PublicBallotLookupInput {
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub ballot_id: String,
}

/// What the check knows about a ballot. New states, such as the ballot being
/// in the tally, can be added without changing the request.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicBallotStatus {
    #[serde(rename = "found")]
    Found,
    #[serde(rename = "not-found")]
    NotFound,
}

/// Why a lookup was refused. The code reaches the caller as the
/// `extensions.code` of the action's error.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicBallotLookupErrorCode {
    #[serde(rename = "invalid-request")]
    InvalidRequest,
    #[serde(rename = "busy")]
    Busy,
    #[serde(rename = "internal-error")]
    InternalError,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct PublicBallotLookupErrorExtensions {
    code: PublicBallotLookupErrorCode,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(untagged)]
pub enum PublicBallotLookupBody {
    Status {
        status: PublicBallotStatus,
    },
    Error {
        message: &'static str,
        extensions: PublicBallotLookupErrorExtensions,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct PublicBallotLookupResponse(Status, PublicBallotLookupBody);

impl PublicBallotLookupResponse {
    fn status(status: PublicBallotStatus) -> Self {
        Self(Status::Ok, PublicBallotLookupBody::Status { status })
    }

    /// Hasura passes an action's error on only when the status is `4xx`.
    fn error(
        status: Status,
        code: PublicBallotLookupErrorCode,
        message: &'static str,
    ) -> Self {
        Self(
            status,
            PublicBallotLookupBody::Error {
                message,
                extensions: PublicBallotLookupErrorExtensions { code },
            },
        )
    }

    fn invalid() -> Self {
        Self::error(
            Status::BadRequest,
            PublicBallotLookupErrorCode::InvalidRequest,
            "Invalid request",
        )
    }

    fn busy() -> Self {
        Self::error(
            Status::TooManyRequests,
            PublicBallotLookupErrorCode::Busy,
            "Busy, try again later",
        )
    }

    fn internal_error() -> Self {
        Self::error(
            Status::InternalServerError,
            PublicBallotLookupErrorCode::InternalError,
            "Internal error",
        )
    }
}

impl<'r> Responder<'r, 'static> for PublicBallotLookupResponse {
    fn respond_to(self, request: &'r Request<'_>) -> response::Result<'static> {
        Response::build_from(Json(self.1).respond_to(request)?)
            .status(self.0)
            .ok()
    }
}

struct PublicBallotLookup {
    tenant_id: Uuid,
    election_event_id: Uuid,
    election_id: Uuid,
    ballot_id: String,
}

/// Accepts only a whole Ballot ID. The logged-in locator also takes a prefix,
/// for the voter's own ballots; a public prefix search would let anyone walk
/// through the ballot box.
fn parse_ballot_id(ballot_id: &str) -> Option<String> {
    let ballot_id = ballot_id.trim().to_ascii_lowercase();
    (ballot_id.len() == BALLOT_ID_LENGTH_CHARS
        && ballot_id.chars().all(|c| c.is_ascii_hexdigit()))
    .then_some(ballot_id)
}

fn parse_input(input: &PublicBallotLookupInput) -> Option<PublicBallotLookup> {
    Some(PublicBallotLookup {
        tenant_id: Uuid::parse_str(input.tenant_id.trim()).ok()?,
        election_event_id: Uuid::parse_str(input.election_event_id.trim())
            .ok()?,
        election_id: Uuid::parse_str(input.election_id.trim()).ok()?,
        ballot_id: parse_ballot_id(&input.ballot_id)?,
    })
}

async fn lookup(lookup: &PublicBallotLookup) -> anyhow::Result<bool> {
    let pool = get_hasura_pool().await;
    let mut hasura_db_client: DbClient =
        tokio::time::timeout(LOOKUP_TIMEOUT, pool.get())
            .await
            .map_err(|_| anyhow::anyhow!("no database connection in time"))??;
    let hasura_transaction = hasura_db_client.transaction().await?;
    // Ends with the transaction, so the pooled connection keeps its setting.
    hasura_transaction
        .batch_execute(&format!(
            "SET LOCAL statement_timeout = {}",
            LOOKUP_TIMEOUT.as_millis()
        ))
        .await?;
    is_ballot_publicly_recorded(
        &hasura_transaction,
        &lookup.tenant_id,
        &lookup.election_event_id,
        &lookup.election_id,
        &lookup.ballot_id,
    )
    .await
}

/// Looks a Ballot ID up for anyone. The Ballot ID stays out of the logs and
/// the traces, so they cannot tie it to the caller's address.
#[instrument(skip_all)]
#[post("/locate-ballot", data = "<body>")]
pub async fn public_locate_ballot(
    body: Result<Json<PublicBallotLookupInput>, rocket::serde::json::Error<'_>>,
) -> PublicBallotLookupResponse {
    let Some(input) = body.ok().and_then(|body| parse_input(&body)) else {
        info!("public_locate_ballot result=invalid");
        return PublicBallotLookupResponse::invalid();
    };

    // Refused before the database is touched: a flood of lookups must not
    // queue for the connections that casting a vote needs.
    let Ok(_permit) = lookup_permits().try_acquire() else {
        info!("public_locate_ballot result=busy");
        return PublicBallotLookupResponse::busy();
    };

    match lookup(&input).await {
        Ok(found) => {
            let status = if found {
                PublicBallotStatus::Found
            } else {
                PublicBallotStatus::NotFound
            };
            info!(
                "public_locate_ballot tenant_id={} event_id={} election_id={} result={}",
                input.tenant_id,
                input.election_event_id,
                input.election_id,
                if found { "found" } else { "not-found" }
            );
            PublicBallotLookupResponse::status(status)
        }
        Err(err) => {
            error!("public_locate_ballot result=error: {err:?}");
            PublicBallotLookupResponse::internal_error()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BALLOT_ID: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const ID: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";

    fn input(ballot_id: &str) -> PublicBallotLookupInput {
        PublicBallotLookupInput {
            tenant_id: ID.to_string(),
            election_event_id: ID.to_string(),
            election_id: ID.to_string(),
            ballot_id: ballot_id.to_string(),
        }
    }

    #[test]
    fn a_whole_ballot_id_is_accepted_in_any_case() {
        assert_eq!(parse_ballot_id(BALLOT_ID).as_deref(), Some(BALLOT_ID));
        assert_eq!(
            parse_ballot_id(&format!("  {}\n", BALLOT_ID.to_uppercase()))
                .as_deref(),
            Some(BALLOT_ID)
        );
    }

    #[test]
    fn prefixes_and_patterns_are_rejected() {
        for ballot_id in [
            "",
            "0123",
            &BALLOT_ID[..62],
            &format!("{BALLOT_ID}00"),
            &format!("{}%", &BALLOT_ID[..63]),
            &format!("{}_", &BALLOT_ID[..63]),
            &format!("{}g", &BALLOT_ID[..63]),
            "%",
        ] {
            assert_eq!(
                parse_ballot_id(ballot_id),
                None,
                "accepted {ballot_id}"
            );
        }
    }

    #[test]
    fn every_identifier_must_be_a_uuid() {
        assert!(parse_input(&input(BALLOT_ID)).is_some());
        for field in 0..3 {
            let mut bad = input(BALLOT_ID);
            match field {
                0 => bad.tenant_id = "tenant".to_string(),
                1 => bad.election_event_id = "' OR 1=1".to_string(),
                _ => bad.election_id = String::new(),
            }
            assert!(parse_input(&bad).is_none());
        }
        assert!(parse_input(&input("0123")).is_none());
    }

    #[test]
    fn the_lookup_limit_is_a_positive_number_or_the_default() {
        assert_eq!(parse_max_concurrent_lookups(Some(" 12 ")), 12);
        for value in [None, Some(""), Some("0"), Some("-3"), Some("many")] {
            assert_eq!(
                parse_max_concurrent_lookups(value),
                DEFAULT_MAX_CONCURRENT_LOOKUPS,
                "accepted {value:?}"
            );
        }
    }

    #[test]
    fn errors_have_the_shape_hasura_passes_on() {
        for (response, status, body) in [
            (
                PublicBallotLookupResponse::invalid(),
                Status::BadRequest,
                json!({
                    "message": "Invalid request",
                    "extensions": {"code": "invalid-request"},
                }),
            ),
            (
                PublicBallotLookupResponse::busy(),
                Status::TooManyRequests,
                json!({
                    "message": "Busy, try again later",
                    "extensions": {"code": "busy"},
                }),
            ),
            (
                PublicBallotLookupResponse::internal_error(),
                Status::InternalServerError,
                json!({
                    "message": "Internal error",
                    "extensions": {"code": "internal-error"},
                }),
            ),
        ] {
            assert_eq!(response.0, status);
            assert_eq!(serde_json::to_value(&response.1).unwrap(), body);
        }
    }

    #[test]
    fn the_answer_carries_only_a_status() {
        assert_eq!(
            serde_json::to_value(PublicBallotLookupBody::Status {
                status: PublicBallotStatus::Found
            })
            .unwrap(),
            json!({"status": "found"})
        );
        assert_eq!(
            serde_json::to_value(PublicBallotLookupBody::Status {
                status: PublicBallotStatus::NotFound
            })
            .unwrap(),
            json!({"status": "not-found"})
        );
    }
}
