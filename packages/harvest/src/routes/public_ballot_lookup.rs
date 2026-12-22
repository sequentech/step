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
//! A harvest process runs only a few lookups at once, on a fraction of its
//! connections, and gives each up after a few seconds. The others wait for
//! their turn without a connection, and are refused if it doesn't come soon.
//! Lookups therefore cannot take the connections that casting a vote needs.

use anyhow::anyhow;
use deadpool_postgres::{Client as DbClient, Pool};
use rocket::http::Status;
use rocket::response::{self, Responder, Response};
use rocket::serde::json::Json;
use rocket::Request;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::timeout;
use tracing::{error, info, instrument};
use uuid::Uuid;
use windmill::postgres::cast_vote::{
    get_public_ballot_record, PublicBallotRecord,
};
use windmill::services::database::get_hasura_pool;
use windmill::services::electoral_log::BALLOT_ID_LENGTH_CHARS;

/// Sets how many lookups a harvest process runs at once. `0` turns the check
/// off, whatever the election events allow.
pub const MAX_CONCURRENT_LOOKUPS_ENV: &str =
    "PUBLIC_BALLOT_LOOKUP_MAX_CONCURRENT";
const DEFAULT_MAX_CONCURRENT_LOOKUPS: usize = 4;
/// Each running lookup holds a database connection. Together they may hold one
/// in this many of the pool's, whose default size depends on the machine.
const POOL_CONNECTIONS_PER_LOOKUP: usize = 4;
/// How long a lookup may wait for its turn.
const TURN_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a lookup may wait for a connection, and how long each of its
/// statements may run. An indexed lookup takes a few milliseconds.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the database may take to answer in all. The server ends a slow
/// statement first, so only a dead connection takes this long.
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(4);

fn parse_max_concurrent_lookups(value: Option<&str>) -> usize {
    value
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(DEFAULT_MAX_CONCURRENT_LOOKUPS)
}

fn max_concurrent_lookups() -> usize {
    parse_max_concurrent_lookups(
        std::env::var(MAX_CONCURRENT_LOOKUPS_ENV).ok().as_deref(),
    )
}

/// How many lookups may run at once, or `None` when the check is off.
fn concurrent_lookups(limit: usize, pool_size: usize) -> Option<usize> {
    let pool_share = (pool_size / POOL_CONNECTIONS_PER_LOOKUP).max(1);
    (limit > 0).then_some(limit.min(pool_share))
}

fn lookup_permits(pool: &Pool) -> Option<&'static Semaphore> {
    static PERMITS: OnceLock<Option<Semaphore>> = OnceLock::new();
    PERMITS
        .get_or_init(|| {
            concurrent_lookups(max_concurrent_lookups(), pool.status().max_size)
                .map(Semaphore::new)
        })
        .as_ref()
}

/// Waits for a turn, or returns `None` when it doesn't come in time.
async fn take_turn(permits: &Semaphore) -> Option<SemaphorePermit<'_>> {
    timeout(TURN_TIMEOUT, permits.acquire()).await.ok()?.ok()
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

async fn read_ballot_record(
    hasura_db_client: &mut DbClient,
    lookup: &PublicBallotLookup,
) -> anyhow::Result<PublicBallotRecord> {
    let hasura_transaction = hasura_db_client.transaction().await?;
    // Ends with the transaction, so the pooled connection keeps its setting.
    hasura_transaction
        .batch_execute(&format!(
            "SET LOCAL statement_timeout = {}",
            LOOKUP_TIMEOUT.as_millis()
        ))
        .await?;
    get_public_ballot_record(
        &hasura_transaction,
        &lookup.tenant_id,
        &lookup.election_event_id,
        &lookup.election_id,
        &lookup.ballot_id,
    )
    .await
}

async fn lookup(
    pool: &Pool,
    lookup: &PublicBallotLookup,
) -> anyhow::Result<PublicBallotRecord> {
    let mut hasura_db_client = timeout(LOOKUP_TIMEOUT, pool.get())
        .await
        .map_err(|_| anyhow!("no database connection in time"))??;
    let answer = timeout(
        CONNECTION_TIMEOUT,
        read_ballot_record(&mut hasura_db_client, lookup),
    )
    .await;
    match answer {
        Ok(record) => record,
        Err(_) => {
            // Back in the pool, a dead connection would hang the next request.
            drop(DbClient::take(hasura_db_client));
            Err(anyhow!("no answer from the database in time"))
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

    let pool = get_hasura_pool().await;
    let Some(permits) = lookup_permits(&pool) else {
        info!("public_locate_ballot result=off");
        return PublicBallotLookupResponse::not_offered();
    };
    // Waits without a connection: a flood of lookups must not queue for the
    // connections that casting a vote needs.
    let Some(_permit) = take_turn(permits).await else {
        info!("public_locate_ballot result=busy");
        return PublicBallotLookupResponse::busy();
    };

    let (result, response) = match lookup(&pool, &input).await {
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
        Err(err) => {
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
    fn lookups_leave_most_of_the_pool_to_other_requests() {
        for (limit, pool_size, expected) in [
            (4, 200, Some(4)),
            (4, 16, Some(4)),
            (12, 16, Some(4)),
            (4, 4, Some(1)),
            (4, 1, Some(1)),
        ] {
            assert_eq!(
                concurrent_lookups(limit, pool_size),
                expected,
                "limit {limit} with a pool of {pool_size}"
            );
        }
    }

    #[test]
    fn a_limit_of_zero_turns_lookups_off() {
        assert_eq!(concurrent_lookups(0, 200), None);
    }

    #[tokio::test]
    async fn a_lookup_waits_for_its_turn_and_is_then_refused() {
        let permits = Semaphore::new(1);
        let first = take_turn(&permits).await.expect("a free turn");
        let (second, ()) = tokio::join!(take_turn(&permits), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(first);
        });
        assert!(second.is_some());
        assert!(take_turn(&permits).await.is_none());
    }

    /// A pool for a database that accepts connections and then stops
    /// answering, like a host that disappeared.
    async fn silent_database_pool() -> Pool {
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
            ..Default::default()
        }
        .create_pool(Some(Runtime::Tokio1), tokio_postgres::NoTls)
        .unwrap()
    }

    #[tokio::test]
    async fn a_connection_that_stops_answering_is_given_up_and_dropped() {
        let pool = silent_database_pool().await;
        let input = parse_input(&input(BALLOT_ID)).unwrap();
        let result = timeout(Duration::from_secs(10), lookup(&pool, &input))
            .await
            .expect("the lookup gives up by itself");
        assert!(result.is_err());
        assert_eq!(pool.status().size, 0);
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
