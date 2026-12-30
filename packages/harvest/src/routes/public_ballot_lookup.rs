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
//! `unauthorized` role may call; harvest itself is not published. Refusals and
//! failures alike are answered with a `4xx` status, a `message` and an
//! `extensions.code`. Hasura passes those on to the caller. For any other
//! status it hides them and logs the whole request, which would put the Ballot
//! ID next to the caller's address.
//!
//! The route takes no credentials, so it bounds its own use of the database.
//! Lookups have a few connections of their own, and cannot take the ones that
//! casting a vote needs. A lookup is one statement, given up after a few
//! seconds. The others wait for their turn, and are refused if it doesn't come
//! soon.

use anyhow::anyhow;
use deadpool_postgres::{
    Client as DbClient, Pool, PoolConfig, PoolError, TimeoutType, Timeouts,
};
use rocket::http::Status;
use rocket::response::{self, Responder, Response};
use rocket::serde::json::Json;
use rocket::Request;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;
use tokio::time::timeout;
use tracing::{error, info, instrument};
use uuid::Uuid;
use windmill::postgres::cast_vote::{
    get_public_ballot_record, PublicBallotRecord,
};
use windmill::services::database::generate_separate_hasura_pool;
use windmill::services::electoral_log::BALLOT_ID_LENGTH_CHARS;

/// Sets how many lookups a harvest process runs at once, each on a connection
/// of its own. `0` turns the check off, whatever the election events allow.
pub const MAX_CONCURRENT_LOOKUPS_ENV: &str =
    "PUBLIC_BALLOT_LOOKUP_MAX_CONCURRENT";
const DEFAULT_MAX_CONCURRENT_LOOKUPS: usize = 4;
/// How long a lookup may wait for its turn.
const TURN_TIMEOUT: Duration = Duration::from_secs(1);
/// How long connecting to the database may take, and how long the lookup's
/// statement may run. An indexed lookup takes about a millisecond.
const DATABASE_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the database may take to answer. The server ends a slow statement
/// first, so only a dead connection takes this long.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(3);

fn parse_max_concurrent_lookups(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_MAX_CONCURRENT_LOOKUPS)
}

/// The lookups' connections, opened when they are first needed, or `None` when
/// the check is off.
fn lookup_pool_config(max_concurrent_lookups: usize) -> Option<PoolConfig> {
    (max_concurrent_lookups > 0).then(|| PoolConfig {
        max_size: max_concurrent_lookups,
        timeouts: Timeouts {
            wait: Some(TURN_TIMEOUT),
            create: Some(DATABASE_TIMEOUT),
            recycle: Some(DATABASE_TIMEOUT),
        },
        ..Default::default()
    })
}

async fn lookup_pool() -> anyhow::Result<Option<&'static Arc<Pool>>> {
    static POOL: OnceCell<Option<Arc<Pool>>> = OnceCell::const_new();
    let pool = POOL
        .get_or_try_init(|| async {
            let limit = std::env::var(MAX_CONCURRENT_LOOKUPS_ENV).ok();
            match lookup_pool_config(parse_max_concurrent_lookups(
                limit.as_deref(),
            )) {
                Some(config) => {
                    generate_separate_hasura_pool(config, DATABASE_TIMEOUT)
                        .await
                        .map(Some)
                }
                None => Ok(None),
            }
        })
        .await?;
    Ok(pool.as_ref())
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
    #[serde(rename = "not-offered")]
    NotOffered,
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

    /// The status must be a `4xx`, also for a failure of harvest's own: for
    /// any other, Hasura logs the Ballot ID with the caller's address.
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

    fn not_offered() -> Self {
        Self::error(
            Status::Forbidden,
            PublicBallotLookupErrorCode::NotOffered,
            "This check is not offered",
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
            Status::FailedDependency,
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

#[derive(Debug)]
enum LookupError {
    /// Every connection stayed in use for as long as a lookup may wait.
    Busy,
    Failed(anyhow::Error),
}

async fn lookup(
    pool: &Pool,
    lookup: &PublicBallotLookup,
) -> Result<PublicBallotRecord, LookupError> {
    let hasura_db_client = pool.get().await.map_err(|err| match err {
        PoolError::Timeout(TimeoutType::Wait) => LookupError::Busy,
        err => LookupError::Failed(anyhow!("no database connection: {err}")),
    })?;
    let answer = timeout(
        ANSWER_TIMEOUT,
        get_public_ballot_record(
            &hasura_db_client,
            &lookup.tenant_id,
            &lookup.election_event_id,
            &lookup.election_id,
            &lookup.ballot_id,
        ),
    )
    .await;
    match answer {
        Ok(record) => record.map_err(LookupError::Failed),
        Err(_) => {
            // Back in the pool, a dead connection would hang the next lookup.
            drop(DbClient::take(hasura_db_client));
            Err(LookupError::Failed(anyhow!(
                "no answer from the database in time"
            )))
        }
    }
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

    let pool = match lookup_pool().await {
        Ok(Some(pool)) => pool,
        Ok(None) => {
            info!("public_locate_ballot result=off");
            return PublicBallotLookupResponse::not_offered();
        }
        Err(err) => {
            error!("public_locate_ballot result=error: {err:?}");
            return PublicBallotLookupResponse::internal_error();
        }
    };

    let (result, response) = match lookup(pool, &input).await {
        Ok(PublicBallotRecord::Recorded) => (
            "found",
            PublicBallotLookupResponse::status(PublicBallotStatus::Found),
        ),
        Ok(PublicBallotRecord::NotRecorded) => (
            "not-found",
            PublicBallotLookupResponse::status(PublicBallotStatus::NotFound),
        ),
        Ok(PublicBallotRecord::NotOffered) => {
            ("not-offered", PublicBallotLookupResponse::not_offered())
        }
        Err(LookupError::Busy) => {
            info!("public_locate_ballot result=busy");
            return PublicBallotLookupResponse::busy();
        }
        Err(LookupError::Failed(err)) => {
            error!("public_locate_ballot result=error: {err:?}");
            return PublicBallotLookupResponse::internal_error();
        }
    };
    info!(
        "public_locate_ballot tenant_id={} event_id={} election_id={} result={result}",
        input.tenant_id, input.election_event_id, input.election_id
    );
    response
}

/// Answers for a lookup that panicked.
#[instrument(skip_all)]
#[catch(500)]
pub fn public_lookup_crashed() -> PublicBallotLookupResponse {
    PublicBallotLookupResponse::internal_error()
}

#[cfg(test)]
mod tests {
    use super::*;
    use deadpool_postgres::{Config, Runtime};
    use rocket::local::asynchronous::Client;
    use serde_json::json;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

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
    fn the_lookup_limit_is_a_number_or_the_default() {
        assert_eq!(parse_max_concurrent_lookups(Some(" 12 ")), 12);
        assert_eq!(parse_max_concurrent_lookups(Some("0")), 0);
        for value in [None, Some(""), Some("-3"), Some("many")] {
            assert_eq!(
                parse_max_concurrent_lookups(value),
                DEFAULT_MAX_CONCURRENT_LOOKUPS,
                "accepted {value:?}"
            );
        }
    }

    #[test]
    fn a_limit_of_zero_turns_lookups_off() {
        assert!(lookup_pool_config(0).is_none());
        assert_eq!(lookup_pool_config(3).unwrap().max_size, 3);
    }

    /// A pool for a database that accepts connections and then stops
    /// answering, like a host that disappeared.
    async fn silent_database_pool(max_size: usize) -> Pool {
        const AUTHENTICATED_AND_READY: &[u8] =
            b"R\0\0\0\x08\0\0\0\0Z\0\0\0\x05I";
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut connections = vec![];
            while let Ok((mut connection, _)) = listener.accept().await {
                connection.write_all(AUTHENTICATED_AND_READY).await.unwrap();
                connections.push(connection);
            }
        });
        Config {
            host: Some("127.0.0.1".to_string()),
            port: Some(port),
            user: Some("test".to_string()),
            dbname: Some("test".to_string()),
            pool: lookup_pool_config(max_size),
            ..Default::default()
        }
        .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
        .unwrap()
    }

    #[tokio::test]
    async fn a_connection_that_stops_answering_is_given_up_and_dropped() {
        let pool = silent_database_pool(1).await;
        let input = parse_input(&input(BALLOT_ID)).unwrap();
        let result = timeout(Duration::from_secs(10), lookup(&pool, &input))
            .await
            .expect("the lookup gives up by itself");
        assert!(matches!(result, Err(LookupError::Failed(_))));
        assert_eq!(pool.status().size, 0);
    }

    #[tokio::test]
    async fn a_lookup_waits_for_its_turn_and_is_then_refused() {
        let pool = silent_database_pool(1).await;
        let first = pool.get().await.expect("a free connection");
        let (second, ()) = tokio::join!(pool.get(), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(first);
        });
        let _in_use = second.expect("a turn");
        let input = parse_input(&input(BALLOT_ID)).unwrap();
        assert!(matches!(
            lookup(&pool, &input).await,
            Err(LookupError::Busy)
        ));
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
                PublicBallotLookupResponse::not_offered(),
                Status::Forbidden,
                json!({
                    "message": "This check is not offered",
                    "extensions": {"code": "not-offered"},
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
                Status::FailedDependency,
                json!({
                    "message": "Internal error",
                    "extensions": {"code": "internal-error"},
                }),
            ),
        ] {
            assert_eq!(response.0, status);
            assert!(status.class().is_client_error());
            assert_eq!(serde_json::to_value(&response.1).unwrap(), body);
        }
    }

    #[get("/crash")]
    fn crash() {
        panic!("a lookup that crashes")
    }

    #[rocket::async_test]
    async fn a_crash_is_answered_like_any_other_failure() {
        let client = Client::untracked(
            rocket::build()
                .mount("/api/public", routes![crash])
                .register("/api/public", catchers![public_lookup_crashed]),
        )
        .await
        .unwrap();
        let response = client.get("/api/public/crash").dispatch().await;
        let expected = PublicBallotLookupResponse::internal_error();
        assert_eq!(response.status(), expected.0);
        assert_eq!(
            response.into_json::<serde_json::Value>().await,
            serde_json::to_value(&expected.1).ok()
        );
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
