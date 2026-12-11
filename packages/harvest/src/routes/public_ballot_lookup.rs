// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The public "Locate your ballot" check.
//!
//! Anyone who holds a Ballot ID can ask whether that ballot is recorded in
//! the ballot box of an election, without logging in. The answer is found or
//! not found and nothing else: no ballot content, voter, area, time or cast
//! order. An election event allows it with its `public_ballot_lookup_policy`.

use deadpool_postgres::Client as DbClient;
use rocket::http::{Header, Status};
use rocket::response::{self, Responder, Response};
use rocket::serde::json::Json;
use rocket::Request;
use serde::{Deserialize, Serialize};
use tracing::{error, info, instrument};
use uuid::Uuid;
use windmill::postgres::cast_vote::is_ballot_publicly_recorded;
use windmill::services::database::get_hasura_pool;
use windmill::services::electoral_log::BALLOT_ID_LENGTH_CHARS;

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

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(untagged)]
pub enum PublicBallotLookupBody {
    Status { status: PublicBallotStatus },
    Error { message: &'static str },
}

/// A JSON answer any web page may read: the route takes no credentials and
/// gives the same answer to everyone. It must not be cached, because a ballot
/// that is not found now may be recorded a moment later.
#[derive(Debug, PartialEq, Eq)]
pub struct PublicBallotLookupResponse(Status, PublicBallotLookupBody);

impl PublicBallotLookupResponse {
    fn status(status: PublicBallotStatus) -> Self {
        Self(Status::Ok, PublicBallotLookupBody::Status { status })
    }

    fn error(status: Status, message: &'static str) -> Self {
        Self(status, PublicBallotLookupBody::Error { message })
    }
}

impl<'r> Responder<'r, 'static> for PublicBallotLookupResponse {
    fn respond_to(self, request: &'r Request<'_>) -> response::Result<'static> {
        Response::build_from(Json(self.1).respond_to(request)?)
            .status(self.0)
            .header(Header::new("Access-Control-Allow-Origin", "*"))
            .header(Header::new("Cache-Control", "no-store"))
            .ok()
    }
}

/// The answer to a browser's preflight request for the lookup.
pub struct PublicBallotLookupPreflight;

impl<'r> Responder<'r, 'static> for PublicBallotLookupPreflight {
    fn respond_to(
        self,
        _request: &'r Request<'_>,
    ) -> response::Result<'static> {
        Response::build()
            .status(Status::NoContent)
            .header(Header::new("Access-Control-Allow-Origin", "*"))
            .header(Header::new(
                "Access-Control-Allow-Methods",
                "POST, OPTIONS",
            ))
            .header(Header::new("Access-Control-Allow-Headers", "Content-Type"))
            .header(Header::new("Access-Control-Max-Age", "86400"))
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
    let mut hasura_db_client: DbClient = get_hasura_pool().await.get().await?;
    let hasura_transaction = hasura_db_client.transaction().await?;
    is_ballot_publicly_recorded(
        &hasura_transaction,
        &lookup.tenant_id,
        &lookup.election_event_id,
        &lookup.election_id,
        &lookup.ballot_id,
    )
    .await
}

#[options("/locate-ballot")]
pub fn public_locate_ballot_preflight() -> PublicBallotLookupPreflight {
    PublicBallotLookupPreflight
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
        return PublicBallotLookupResponse::error(
            Status::BadRequest,
            "Invalid request",
        );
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
            PublicBallotLookupResponse::error(
                Status::InternalServerError,
                "Internal error",
            )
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
        assert_eq!(
            serde_json::to_value(PublicBallotLookupBody::Error {
                message: "Invalid request"
            })
            .unwrap(),
            json!({"message": "Invalid request"})
        );
    }
}
