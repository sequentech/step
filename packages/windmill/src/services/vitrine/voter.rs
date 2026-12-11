// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What a voter's booth holds before it encrypts, and the voter routes of a
//! private event's `ballots` log, which Harvest forwards for the voter's own
//! ballots only (step-integration.md, section 2.6).

use super::client::{SidecarClient, SidecarError};
use super::statements::{config_key, portal_release, VOTING_OPENED_KEY};
use super::transparency::transparency_mode;
use super::{canonical_id, LogName};
use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::vitrine::{
    get_vitrine_event, get_vitrine_log, get_vitrine_statement, VitrineStatement,
};
use crate::services::electoral_log_board::get_event_store;
use crate::types::vitrine::{
    VitrineForwardOutput, VitrineVoterContext, VitrineVoterForwardInput, VoterRoute,
};
use anyhow::{anyhow, Result};
use deadpool_postgres::Client as DbClient;
use electoral_log::adapters::ballot_box_reads::BallotStage;
use electoral_log::vitrine::{ElectionEntryV2, Stage, Submitted};
use sequent_core::ballot::TransparencyMode;
use serde_json::{json, Value};
use std::str::FromStr;

/// `{statement, entry, chain}` of a receipted statement.
fn receipted(statement: Option<VitrineStatement>) -> Option<VitrineStatement> {
    statement.filter(|s| s.chain.is_some())
}

fn statement_json(statement: &VitrineStatement) -> Value {
    json!({
        "statement": statement.statement,
        "entry": statement.entry,
        "chain": statement.chain,
    })
}

/// `vitrine_voter_context`: the policy, the `ballots` log's acknowledgement
/// of it, and, once windmill has them receipted, the election's config
/// statement with its ballot-style digests and the event's `voting-opened`
/// milestone.
pub async fn voter_context(
    db: &mut DbClient,
    tenant_id: &str,
    election_event_id: &str,
    election_id: &str,
) -> Result<VitrineVoterContext> {
    let tx = db.transaction().await?;
    let event = get_election_event_by_id(&tx, tenant_id, election_event_id).await?;
    let mode = transparency_mode(&event)?;
    if !mode.is_enabled() {
        return Ok(VitrineVoterContext::default());
    }
    let vitrine = get_vitrine_event(&tx, tenant_id, election_event_id).await?;
    let ballots = get_vitrine_log(&tx, tenant_id, election_event_id, LogName::Ballots).await?;
    let config = receipted(
        get_vitrine_statement(&tx, tenant_id, election_event_id, &config_key(election_id)?).await?,
    );
    let opened = receipted(
        get_vitrine_statement(&tx, tenant_id, election_event_id, VOTING_OPENED_KEY).await?,
    );
    tx.commit().await?;
    Ok(VitrineVoterContext {
        mode,
        policy: vitrine.and_then(|v| v.policy),
        policy_ack: ballots.and_then(|l| l.policy_ack),
        style_hashes: config.as_ref().and_then(|c| c.style_hashes.clone()),
        release: config.as_ref().and_then(|c| portal_release(&c.statement)),
        config: config.as_ref().map(statement_json),
        opened: opened.as_ref().map(statement_json),
    })
}

/// The `vitrine/election/ballots/v2` entries of a voter's ballots, one per stage a
/// ballot reached, as the ballot box queued them: rebuilt from the stored Tracking ID
/// v3 and, for `received`, its proof. A ballot stored before v3 has none.
pub fn ballot_entries(election_event_id: &str, stages: &[BallotStage]) -> Result<Vec<Vec<u8>>> {
    let event_id = canonical_id(election_event_id)?;
    Ok(stages
        .iter()
        .filter_map(|reached| {
            let tracking = reached.tracking?;
            let stage = Stage::from_str(&reached.stage).ok()?;
            ElectionEntryV2 {
                event_id: event_id.clone(),
                election_id: canonical_id(&reached.election_id).ok()?,
                stage,
                ballot_id: tracking.tracking_id,
                accepted_at: u64::try_from(reached.accepted_at).ok()?,
                received: (stage == Stage::Received).then_some(tracking.proof),
            }
            .encode()
            .ok()
        })
        .collect())
}

#[derive(Debug, thiserror::Error)]
pub enum ForwardError {
    /// Not a request Harvest forwards.
    #[error("{0}")]
    BadRequest(String),
    /// Not this voter's to make.
    #[error("{0}")]
    Refused(String),
    #[error(transparent)]
    Sidecar(#[from] SidecarError),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

/// The route of a forward, if its body is a receipt or a promise for one of
/// the voter's own entries (IT-40).
pub fn check_forward(
    route: &str,
    body: &str,
    own_entries: &[Vec<u8>],
) -> Result<VoterRoute, ForwardError> {
    let route = VoterRoute::from_str(route)
        .map_err(|_| ForwardError::BadRequest(format!("Unknown voter route {route:?}")))?;
    if route == VoterRoute::Policies {
        if !body.is_empty() {
            return Err(ForwardError::BadRequest(
                "Policy discovery takes no body".into(),
            ));
        }
        return Ok(route);
    }
    let submitted = Submitted::parse(body)
        .map_err(|e| ForwardError::BadRequest(format!("Not a receipt or a promise: {e}")))?;
    if !submitted.is_for_one_of(own_entries) {
        return Err(ForwardError::Refused(
            "This isn't a receipt for one of your ballots".into(),
        ));
    }
    Ok(route)
}

/// `vitrine_voter_forward`: carries a private event's voter request to the
/// sidecar's internal listener and its answer back, as the sidecar gave it.
pub async fn voter_forward(
    db: &mut DbClient,
    sidecar: Option<&SidecarClient>,
    tenant_id: &str,
    voter_id: &str,
    input: &VitrineVoterForwardInput,
) -> Result<VitrineForwardOutput, ForwardError> {
    let election_event_id = input.election_event_id.as_str();
    let tx = db.transaction().await.map_err(anyhow::Error::from)?;
    let event = get_election_event_by_id(&tx, tenant_id, election_event_id).await?;
    if transparency_mode(&event)? != TransparencyMode::PRIVATE {
        return Err(ForwardError::Refused(
            "Only the voters of a private event ask Harvest for their receipts".into(),
        ));
    }
    let log = get_vitrine_log(&tx, tenant_id, election_event_id, LogName::Ballots)
        .await?
        .ok_or_else(|| ForwardError::Refused("The event has no ballots log".into()))?;
    tx.commit().await.map_err(anyhow::Error::from)?;

    let ballots = if input.route == "policies" {
        if input.hub.is_some() {
            return Err(ForwardError::BadRequest(
                "Policy discovery takes no hub".into(),
            ));
        }
        Vec::new()
    } else {
        get_event_store(election_event_id)
            .await?
            .voter_ballot_stages(election_event_id, voter_id)
            .await?
    };
    let route = check_forward(
        &input.route,
        &input.body,
        &ballot_entries(election_event_id, &ballots)?,
    )?;
    let sidecar = sidecar.ok_or_else(|| anyhow!("HARVEST_VITRINE_INTERNAL_URL isn't set"))?;
    let answer = sidecar
        .voter(
            &log.sidecar_name,
            route.as_ref(),
            &input.body,
            input.hub.as_deref(),
            &format!("{tenant_id}/{voter_id}"),
        )
        .await?;
    Ok(VitrineForwardOutput {
        status: answer.status,
        body: Some(answer.body),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use electoral_log::adapters::ballot_box_received::StoredTracking;
    use electoral_log::vitrine::{leaf_hash, HeadZero, ReceivedProof};

    const EVENT: &str = "e7a2b3c4-0000-4000-8000-000000000001";
    const MAYOR: &str = "E7A2B3C4-0000-4000-8000-000000000002";

    /// The pk of a ballot signed by a voter whose key is 32 bytes of 2.
    const VOTER_PK: &str = "gTl3Dqh9F19Wo1Rmw0x+zMuNipG07jeiXfYPW4/Js5Q=";

    fn proof() -> ReceivedProof {
        ReceivedProof {
            suite: 1,
            commit: [7; 32],
            head: HeadZero {
                size: 9,
                root: [8; 32],
                time: 1_793_520_000,
                sig: [6; 64],
                log_sig: [4; 64],
            },
            vrf_proof: [5; 96],
        }
    }

    /// A stored ballot whose Tracking ID is its hash's bytes.
    fn reached(ballot_hash: &str, stage: &str, accepted_at: i64, stored: bool) -> BallotStage {
        let mut tracking_id = [0; 32];
        tracking_id[..ballot_hash.len().min(32)]
            .copy_from_slice(&ballot_hash.as_bytes()[..ballot_hash.len().min(32)]);
        BallotStage {
            election_id: MAYOR.into(),
            ballot_hash: ballot_hash.into(),
            content: format!("{{\"voter_signing_pk\":\"{VOTER_PK}\"}}"),
            stage: stage.into(),
            accepted_at,
            tracking: stored.then_some(StoredTracking {
                tracking_id,
                proof: proof(),
            }),
        }
    }

    fn ballot(ballot_hash: &str, accepted_at: i64) -> BallotStage {
        reached(ballot_hash, "cast", accepted_at / 1_000_000, true)
    }

    fn receipt(entry: &[u8]) -> String {
        format!(
            "c2sp.org/tlog-proof@v1\nextra {}\nindex 3\n",
            STANDARD.encode(entry)
        )
    }

    fn promise(entry: &[u8]) -> String {
        format!(
            "vitrine/promise/v1\nleaf {}\n",
            STANDARD.encode(leaf_hash(entry))
        )
    }

    #[test]
    fn authenticated_policy_discovery_needs_no_ballot_and_refuses_a_body() {
        assert_eq!(
            check_forward("policies", "", &[]).unwrap(),
            VoterRoute::Policies
        );
        assert!(matches!(
            check_forward("policies", "payload", &[]),
            Err(ForwardError::BadRequest(_))
        ));
        assert!(check_forward("../policies", "", &[]).is_err());
        assert!(check_forward("upgrade", "", &[]).is_err());
    }

    #[test]
    fn a_voters_entries_are_those_the_ballot_box_queued_one_per_stage() {
        let mine = "ab".repeat(32);
        let entries = ballot_entries(
            EVENT,
            &[
                reached(&mine, "received", 1_793_520_100, true),
                reached(&mine, "cast", 1_793_520_123, true),
                reached("not-a-stage", "someday", 1, true),
            ],
        )
        .unwrap();
        let mut id = [0; 32];
        id.copy_from_slice(&mine.as_bytes()[..32]);
        let expected = |stage, accepted_at, received| {
            ElectionEntryV2 {
                event_id: EVENT.into(),
                election_id: MAYOR.to_lowercase(),
                stage,
                ballot_id: id,
                accepted_at,
                received,
            }
            .encode()
            .unwrap()
        };
        assert_eq!(
            entries,
            [
                expected(Stage::Received, 1_793_520_100, Some(proof())),
                expected(Stage::Cast, 1_793_520_123, None)
            ]
        );
    }

    #[test]
    fn a_ballot_stored_before_tracking_id_v3_has_no_entry() {
        let mine = "ab".repeat(32);
        assert!(ballot_entries(EVENT, &[reached(&mine, "cast", 5, false)])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn harvest_forwards_receipts_and_promises_for_the_voters_own_ballots() {
        let own = ballot_entries(EVENT, &[ballot(&"ab".repeat(32), 10_000_000)]).unwrap();
        let other = ballot_entries(EVENT, &[ballot(&"cd".repeat(32), 10_000_000)]).unwrap();
        assert_eq!(
            check_forward("upgrade", &receipt(&own[0]), &own).unwrap(),
            VoterRoute::Upgrade
        );
        assert_eq!(
            check_forward("opening", &promise(&own[0]), &own).unwrap(),
            VoterRoute::Opening
        );
        assert!(matches!(
            check_forward("upgrade", &receipt(&other[0]), &own),
            Err(ForwardError::Refused(_))
        ));
        assert!(matches!(
            check_forward("upgrade", &promise(&other[0]), &own),
            Err(ForwardError::Refused(_))
        ));
        assert!(matches!(
            check_forward("upgrade", &receipt(&own[0]), &[]),
            Err(ForwardError::Refused(_))
        ));
    }

    #[test]
    fn harvest_forwards_nothing_else() {
        let own = ballot_entries(EVENT, &[ballot(&"ab".repeat(32), 10_000_000)]).unwrap();
        for (route, body) in [
            ("policies", receipt(&own[0])),
            ("../admin/logs", receipt(&own[0])),
            ("upgrade", "garbage".to_string()),
            ("upgrade", "c2sp.org/tlog-proof@v1\nextra !!\n".to_string()),
            ("upgrade", String::new()),
        ] {
            assert!(
                matches!(
                    check_forward(route, &body, &own),
                    Err(ForwardError::BadRequest(_))
                ),
                "{route} {body:?}"
            );
        }
    }
}
