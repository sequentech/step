// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id;
use crate::services::ballot_box_reads::{
    ballot_box_time, get_event_ballot_box, get_voter_cast_votes, VoterCastVotes, VoterScope,
};
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use electoral_log::adapters::ballot_box_reads;
use electoral_log::adapters::ballot_box_received::{AuditedMatch, AuditedPublic};
use electoral_log::adapters::postgres::PostgresStore;
use sequent_core::ballot::{checks_period_from_presentation, ChecksPeriod};
use sequent_core::ballot_receipt::{
    format_tracking_id, normalize_tracking_id, tracking_id_starts_with, voter_key_der,
};
use serde_json::{json, Value};
use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumString};
use tracing::instrument;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone, Display, EnumString)]
pub enum LocateBallotStatus {
    #[strum(serialize = "found")]
    #[serde(rename = "found")]
    Found,
    #[strum(serialize = "not-found")]
    #[serde(rename = "not-found")]
    NotFound,
    #[strum(serialize = "ambiguous")]
    #[serde(rename = "ambiguous")]
    Ambiguous,
    #[strum(serialize = "checks-ended")]
    #[serde(rename = "checks-ended")]
    ChecksEnded,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
pub struct LocateBallotOutput {
    pub status: LocateBallotStatus,
    pub ballot_id: Option<String>,
    /// The voter's own cast ballot, as stored.
    pub content: Option<String>,
    /// An audited ballot's public part, for anyone: its hashable ballot with
    /// no voter signature, its ballot style, the voter's key and its Tracking
    /// ID v3 with the proof. Never a plaintext or randomness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_part: Option<Value>,
    pub cast_at: Option<String>,
    pub checks_available_until: Option<String>,
    /// The Tracking IDs of every ballot that matches, when several do and there
    /// are few enough to list; empty otherwise (more of the ID is asked for).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<String>,
}

/// How many matches of the start of a Tracking ID are listed before more is asked.
pub const MAX_LISTED_MATCHES: usize = 10;

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum BallotIdMatch {
    /// The Tracking ID, or the start of one, as `normalize_tracking_id` writes it.
    Tracking(String),
    /// The hexadecimal hash of the ballot.
    Exact(String),
}

/// A lookup is a Tracking ID (from the 8 characters of the short form to all 52), or the hexadecimal hash of the ballot. Anything else,
/// a voter pseudonym (`FTBE:MHRX`) among it, matches no ballot and never reaches the
/// ballot box.
pub fn ballot_id_match(ballot_id: &str) -> Option<BallotIdMatch> {
    if let Some(tracking_id) = normalize_tracking_id(ballot_id) {
        return Some(BallotIdMatch::Tracking(tracking_id));
    }
    let normalized = ballot_id.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || !normalized
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }
    Some(BallotIdMatch::Exact(normalized))
}

fn checks_available_until(period: &ChecksPeriod) -> Option<String> {
    match period {
        ChecksPeriod::Unlimited => None,
        ChecksPeriod::OpenUntil(until) | ChecksPeriod::Ended(until) => Some(until.to_rfc3339()),
    }
}

/// A cast ballot of the voter whose Ballot ID matches the lookup.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct LocatedBallot {
    pub ballot_id: String,
    /// A cast ballot's content: the voter's own.
    pub content: Option<String>,
    /// An audited ballot's public part.
    pub public_part: Option<Value>,
    pub cast_at: DateTime<Utc>,
}

pub fn locate_ballot_output(
    period: &ChecksPeriod,
    matches: &[LocatedBallot],
) -> LocateBallotOutput {
    let checks_available_until = checks_available_until(period);
    let without_ballot = |status| LocateBallotOutput {
        status,
        ballot_id: None,
        content: None,
        public_part: None,
        cast_at: None,
        checks_available_until: checks_available_until.clone(),
        matches: Vec::new(),
    };
    if matches!(period, ChecksPeriod::Ended(_)) {
        return without_ballot(LocateBallotStatus::ChecksEnded);
    }
    match matches {
        [] => without_ballot(LocateBallotStatus::NotFound),
        [ballot] => LocateBallotOutput {
            status: LocateBallotStatus::Found,
            ballot_id: Some(ballot.ballot_id.clone()),
            content: ballot.content.clone(),
            public_part: ballot.public_part.clone(),
            cast_at: Some(ballot.cast_at.to_rfc3339()),
            checks_available_until,
            matches: Vec::new(),
        },
        _ => LocateBallotOutput {
            matches: if matches.len() <= MAX_LISTED_MATCHES {
                matches
                    .iter()
                    .map(|ballot| ballot.ballot_id.clone())
                    .collect()
            } else {
                Vec::new()
            },
            ..without_ballot(LocateBallotStatus::Ambiguous)
        },
    }
}

/// The answer to a lookup with no voter's token: as `locate_ballot_output`,
/// but never a ballot's content (the voter's own cast ballot is for the token
/// route only), whatever the matches carry. Only public parts go out.
pub fn tokenless_locate_output(
    period: &ChecksPeriod,
    matches: &[LocatedBallot],
) -> LocateBallotOutput {
    let public: Vec<LocatedBallot> = matches
        .iter()
        .map(|ballot| LocatedBallot {
            content: None,
            ..ballot.clone()
        })
        .collect();
    LocateBallotOutput {
        content: None,
        ..locate_ballot_output(period, &public)
    }
}

/// The period in which voters can view their cast ballots, read from the
/// stored event at this instant. A period that cannot be read is an error.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_checks_period(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    now: DateTime<Utc>,
) -> Result<ChecksPeriod> {
    let election_event =
        get_election_event_by_id(hasura_transaction, tenant_id, election_event_id).await?;
    checks_period_from_presentation(election_event.presentation.as_ref(), now)
}

/// The range of Tracking IDs v3 that start with what was typed (as
/// `normalize_tracking_id` writes it): the typed bits followed by all zeros,
/// then by all ones.
pub fn tracking_id_range(typed: &str) -> Option<([u8; 32], [u8; 32])> {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
    let mut first = [0u8; 32];
    let mut last = [0xffu8; 32];
    let mut bit = 0usize;
    for character in typed.bytes().filter(|character| *character != b'-') {
        let value = ALPHABET.iter().position(|a| *a == character)?;
        for shift in (0..5).rev() {
            if bit >= 256 {
                break;
            }
            let (byte, mask) = (bit / 8, 0x80u8 >> (bit % 8));
            if (value >> shift) & 1 == 1 {
                first[byte] |= mask;
            } else {
                last[byte] &= !mask;
            }
            bit += 1;
        }
    }
    Some((first, last))
}

/// The hashable ballot of a stored signed ballot, single or multi-contest,
/// as JSON with the voter's key and signature removed.
fn hashable_ballot(content: &str) -> Result<String> {
    use sequent_core::ballot::{HashableBallot, SignedHashableBallot};
    use sequent_core::multi_ballot::{HashableMultiBallot, SignedHashableMultiBallot};
    if let Ok(signed) = serde_json::from_str::<SignedHashableBallot>(content) {
        let hashable = HashableBallot::try_from(&signed).map_err(|e| anyhow!("{e}"))?;
        return Ok(serde_json::to_string(&hashable)?);
    }
    let signed: SignedHashableMultiBallot =
        serde_json::from_str(content).context("An audited ballot isn't a signed ballot")?;
    let hashable = HashableMultiBallot::try_from(&signed).map_err(|e| anyhow!("{e}"))?;
    Ok(serde_json::to_string(&hashable)?)
}

/// The ballot style id and the hashable ballot of a stored signed ballot.
fn ballot_style_id(hashable: &str) -> Result<String> {
    #[derive(Deserialize)]
    struct Config {
        config: String,
    }
    Ok(serde_json::from_str::<Config>(hashable)?.config)
}

/// An audited ballot's public part (PLAN 3.8): what a device needs to open
/// it with the seed it kept, and nothing about the voter but their key.
pub fn public_part(audited: &AuditedPublic, ballot_style: Value) -> Result<Value> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let voter_key = voter_key_der(Some(&audited.voter_signing_pk)).map_err(|e| anyhow!("{e}"))?;
    Ok(json!({
        "version": 1,
        "suite": audited.tracking.proof.suite,
        "ballot_hash": audited.ballot_hash,
        "hashable_ballot": hashable_ballot(&audited.content)?,
        "ballot_style": ballot_style,
        "voter_signing_pk": STANDARD.encode(voter_key),
        "tracking": crate::services::insert_cast_vote::tracking_answer(&audited.tracking),
    }))
}

/// The audited ballots of an election that a lookup names, with their public
/// parts: anyone may read them. Their time is when they were audited.
async fn audited_ballots(
    hasura_transaction: &Transaction<'_>,
    store: &PostgresStore,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    lookup: &BallotIdMatch,
) -> Result<Vec<LocatedBallot>> {
    let lookup = match lookup {
        BallotIdMatch::Tracking(start) => {
            let Some((first, last)) = tracking_id_range(start) else {
                return Ok(Vec::new());
            };
            AuditedMatch::Tracking { first, last }
        }
        BallotIdMatch::Exact(hash) => AuditedMatch::BallotHash(hash),
    };
    // One more than are listed, to tell a short list from a longer one.
    let limit = i64::try_from(MAX_LISTED_MATCHES + 1)?;
    let audited = store
        .audited_public_parts(election_event_id, election_id, lookup, limit)
        .await?;
    let one = audited.len() == 1;
    let mut located = Vec::with_capacity(audited.len());
    for ballot in audited {
        // Only a single match shows its public part; a list names the IDs.
        let public_part = if one {
            let hashable = hashable_ballot(&ballot.content)?;
            let style_id = uuid::Uuid::parse_str(&ballot_style_id(&hashable)?)?;
            let style = crate::postgres::ballot_style::get_published_ballot_eml(
                hasura_transaction,
                &uuid::Uuid::parse_str(tenant_id)?,
                &uuid::Uuid::parse_str(election_event_id)?,
                &uuid::Uuid::parse_str(election_id)?,
                &uuid::Uuid::parse_str(&ballot.area_id)?,
                &style_id,
                true,
            )
            .await?
            .flatten()
            .context("The audited ballot's ballot style isn't published")?;
            Some(public_part(&ballot, serde_json::from_str(&style)?)?)
        } else {
            None
        };
        located.push(LocatedBallot {
            ballot_id: format_tracking_id(&ballot.tracking.tracking_id),
            content: None,
            public_part,
            cast_at: ballot.audited_at,
        });
    }
    Ok(located)
}

/// Looks up the audited ballots of an election, for anyone, with no voter's
/// token, while checks are open: a hub's ballot verifier opens one by its
/// Tracking ID from its public part. Never a cast ballot, nor anything about
/// the voter but their key.
#[instrument(skip_all, err)]
pub async fn locate_audited_public_part(
    hasura_transaction: &Transaction<'_>,
    store: &PostgresStore,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    ballot_id: &str,
    now: DateTime<Utc>,
) -> Result<LocateBallotOutput> {
    let period = get_checks_period(hasura_transaction, tenant_id, election_event_id, now).await?;
    if matches!(period, ChecksPeriod::Ended(_)) {
        return Ok(tokenless_locate_output(&period, &[]));
    }
    let Some(lookup) = ballot_id_match(ballot_id) else {
        return Ok(tokenless_locate_output(&period, &[]));
    };
    let matches = audited_ballots(
        hasura_transaction,
        store,
        tenant_id,
        election_event_id,
        election_id,
        &lookup,
    )
    .await?;
    Ok(tokenless_locate_output(&period, &matches))
}

/// Looks up one of the voter's own cast ballots, or a published audited
/// ballot, while checks are open.
#[instrument(skip_all, err)]
pub async fn locate_ballot(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
    area_id: &str,
    voter_id: &str,
    ballot_id: &str,
    now: DateTime<Utc>,
) -> Result<LocateBallotOutput> {
    let period = get_checks_period(hasura_transaction, tenant_id, election_event_id, now).await?;
    if matches!(period, ChecksPeriod::Ended(_)) {
        return Ok(locate_ballot_output(&period, &[]));
    }

    let Some(ballot_id_match) = ballot_id_match(ballot_id) else {
        return Ok(locate_ballot_output(&period, &[]));
    };
    let election_ids = [election_id.to_string()];
    let scope = VoterScope {
        tenant_id,
        election_event_id,
        voter_id,
        area_id,
        election_ids: &election_ids,
    };
    // The voter's ballots are few, so a Tracking ID is matched against each one's own,
    // which the ballot box computes from the stored ballot.
    let ballot_box_match = match &ballot_id_match {
        BallotIdMatch::Tracking(_) => ballot_box_reads::BallotIdMatch::Any,
        BallotIdMatch::Exact(hash) => ballot_box_reads::BallotIdMatch::Exact(hash),
    };
    let votes = get_voter_cast_votes(
        hasura_transaction,
        &scope,
        VoterCastVotes::Matching {
            election_id,
            ballot_id: ballot_box_match,
        },
    )
    .await?
    .into_iter()
    .map(|vote| {
        let hash = vote.ballot_id.context("A cast ballot has no ballot hash")?;
        let content = vote.content.context("A cast ballot has no content")?;
        let cast_at = vote
            .created_at
            .as_deref()
            .map(DateTime::parse_from_rfc3339)
            .transpose()?
            .context("A cast ballot has no cast time")?
            .with_timezone(&Utc);
        Ok((hash, content, cast_at))
    })
    .collect::<Result<Vec<_>>>()?;
    // A ballot's stored Tracking ID v3; a ballot stored before v3 has its v2
    // one, unless the policy proves Tracking IDs (then it has none).
    let v3_only = crate::services::reports::ballot_receipt::vitrine_policy_has_vrf(
        crate::postgres::vitrine::get_vitrine_event(hasura_transaction, tenant_id, election_event_id)
            .await?
            .as_ref(),
    );
    let store = crate::services::electoral_log_board::get_event_store(election_event_id).await?;
    let hashes: Vec<String> = votes.iter().map(|(hash, _, _)| hash.clone()).collect();
    let stored = store.stored_tracking_ids(election_event_id, &hashes).await?;
    let mut matches = votes
    .into_iter()
    .map(|(hash, content, cast_at)| {
        let tracking_id = match stored.get(&hash) {
            Some(digest) => Some(format_tracking_id(digest)),
            None if v3_only => None,
            None => crate::services::receive_ballot::tracking_id_of_content(&hash, &content),
        };
        (hash, content, cast_at, tracking_id)
    })
    .filter_map(|(hash, content, cast_at, tracking_id)| {
        let ballot_id = match (&ballot_id_match, tracking_id) {
            (BallotIdMatch::Tracking(typed), Some(tracking_id))
                if tracking_id_starts_with(&tracking_id, typed) =>
            {
                tracking_id
            }
            (BallotIdMatch::Exact(_), Some(tracking_id)) => tracking_id,
            (BallotIdMatch::Exact(_), None) => hash,
            _ => return None,
        };
        Some(LocatedBallot {
            ballot_id,
            content: Some(content),
            public_part: None,
            cast_at,
        })
    })
    .collect::<Vec<_>>();
    // Audited ballots are anyone's to read, the voter's own among them.
    matches.extend(
        audited_ballots(
            hasura_transaction,
            &store,
            tenant_id,
            election_event_id,
            election_id,
            &ballot_id_match,
        )
        .await?,
    );

    Ok(locate_ballot_output(&period, &matches))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn cast_vote(ballot_id: &str) -> LocatedBallot {
        LocatedBallot {
            ballot_id: ballot_id.to_string(),
            content: Some("encrypted".to_string()),
            public_part: None,
            cast_at: at("2028-05-08T10:00:00Z"),
        }
    }

    #[test]
    fn a_hash_matches_exactly_in_any_case() {
        assert_eq!(
            ballot_id_match(" 0AbC12 "),
            Some(BallotIdMatch::Exact("0abc12".to_string()))
        );
    }

    #[test]
    fn a_tracking_id_matches_however_it_was_typed() {
        for typed in ["FTBE-MHRX", "ftbe-mhrx", " ftbemhrx ", "FTBE MHRX", "ftb3mhrx"] {
            assert!(
                matches!(ballot_id_match(typed), Some(BallotIdMatch::Tracking(_))),
                "{typed}"
            );
        }
        assert_eq!(
            ballot_id_match("ftbe mhrx"),
            Some(BallotIdMatch::Tracking("FTBE-MHRX".to_string()))
        );
        assert_eq!(
            ballot_id_match("0abc12345"),
            Some(BallotIdMatch::Tracking("0ABC-1234-5".to_string()))
        );
        assert_eq!(ballot_id_match("0abc"), Some(BallotIdMatch::Exact("0abc".to_string())));
    }

    #[test]
    fn a_voter_pseudonym_is_not_a_tracking_id() {
        for typed in ["FTBE:MHRX", "ftbe:mhrx", "FTBE: MHRX"] {
            assert_eq!(ballot_id_match(typed), None, "{typed}");
        }
    }

    #[test]
    fn text_that_is_not_a_ballot_id_matches_nothing() {
        for ballot_id in ["", "  ", "%", "0ab%", "0ab_", "uuuu", "0abc' OR ''='"] {
            assert_eq!(ballot_id_match(ballot_id), None, "{ballot_id}");
        }
    }

    #[test]
    fn a_tokenless_lookup_never_answers_a_ballots_content() {
        let until = at("2028-06-07T15:59:00Z");
        let period = ChecksPeriod::OpenUntil(until);
        let public = serde_json::json!({"version": 1, "ballot_hash": "0abc12"});
        // Even if a match carried the content of a cast ballot, it is dropped.
        let mut audited = cast_vote("0abc12");
        audited.public_part = Some(public.clone());
        let output = tokenless_locate_output(&period, &[audited.clone()]);
        assert_eq!(output.status, LocateBallotStatus::Found);
        assert_eq!(output.content, None);
        assert_eq!(output.public_part, Some(public));
        let json = serde_json::to_value(&output).unwrap();
        assert_eq!(json["content"], serde_json::Value::Null);
        assert!(!json.to_string().contains("encrypted"));
        for matches in [vec![], vec![cast_vote("0abc12")], vec![audited.clone(), cast_vote("0abc13")]] {
            let output = tokenless_locate_output(&period, &matches);
            assert_eq!(output.content, None);
            assert!(!serde_json::to_string(&output).unwrap().contains("encrypted"));
        }
        assert_eq!(
            tokenless_locate_output(&ChecksPeriod::Ended(until), &[audited]).content,
            None
        );
    }

    #[test]
    fn an_open_period_answers_with_the_ballot_and_nothing_about_the_voter() {
        let until = at("2028-06-07T15:59:00Z");
        let output = locate_ballot_output(&ChecksPeriod::OpenUntil(until), &[cast_vote("0abc12")]);
        assert_eq!(
            serde_json::to_value(&output).unwrap(),
            serde_json::json!({
                "status": "found",
                "ballot_id": "0abc12",
                "content": "encrypted",
                "cast_at": output.cast_at,
                "checks_available_until": "2028-06-07T15:59:00+00:00",
            })
        );
        assert_eq!(
            at(output.cast_at.as_deref().unwrap()),
            at("2028-05-08T10:00:00Z")
        );
    }

    #[test]
    fn unlimited_checks_have_no_date() {
        let output = locate_ballot_output(&ChecksPeriod::Unlimited, &[cast_vote("0abc12")]);
        assert_eq!(output.status, LocateBallotStatus::Found);
        assert_eq!(output.checks_available_until, None);
    }

    #[test]
    fn no_match_and_several_matches_return_no_ballot() {
        let none = locate_ballot_output(&ChecksPeriod::Unlimited, &[]);
        assert_eq!(none.status, LocateBallotStatus::NotFound);
        assert_eq!(none.content, None);

        let several = locate_ballot_output(
            &ChecksPeriod::Unlimited,
            &[cast_vote("0abc12"), cast_vote("0abc34")],
        );
        assert_eq!(several.status, LocateBallotStatus::Ambiguous);
        assert_eq!(several.ballot_id, None);
        assert_eq!(several.content, None);
        assert_eq!(several.matches, vec!["0abc12", "0abc34"]);

        let many: Vec<_> = (0..11).map(|n| cast_vote(&format!("0abc{n:02}"))).collect();
        let many = locate_ballot_output(&ChecksPeriod::Unlimited, &many);
        assert_eq!(many.status, LocateBallotStatus::Ambiguous);
        assert!(many.matches.is_empty());
    }

    #[test]
    fn an_ended_period_returns_no_ballot_even_when_one_matches() {
        let until = at("2028-06-07T15:59:00Z");
        let output = locate_ballot_output(&ChecksPeriod::Ended(until), &[cast_vote("0abc12")]);
        assert_eq!(
            output,
            LocateBallotOutput {
                status: LocateBallotStatus::ChecksEnded,
                ballot_id: None,
                content: None,
                public_part: None,
                cast_at: None,
                checks_available_until: Some("2028-06-07T15:59:00+00:00".to_string()),
                matches: Vec::new(),
            }
        );
    }
}
