// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Compare authoritative event snapshots and record a successful readiness check.

use crate::domain::readiness::{
    self, election_activity, ConfigurationEvidence, ElectionActivity, ElectionEvidence,
    EventEvidence, EventRole, PublicationEvidence, ReadinessEvidence, ReadinessReport,
    RehearsalComparison,
};
use crate::domain::readiness_rehearsal::{evaluate_rehearsal, RehearsalReport};
use crate::domain::tally_creation::PublishedStyleSummary;
use crate::postgres::{
    area, ballot_box_seal, ballot_publication, ballot_style, configuration_packages, election,
    election_event, signing, voter_import,
};
use crate::services::audit_log::AuditActor;
use crate::services::audit_log_writer::delivery_id;
use crate::services::ballot_box_reads::{get_event_ballot_box, get_event_ballot_box_read_only};
use crate::services::ballot_box_seal::{deadline, expected_ballot_boxes};
use crate::services::ballot_styles::design_check::{
    check_active_publication_designs, coverage_problems,
};
use crate::services::database::get_keycloak_pool;
use crate::services::electoral_log::ElectoralLog;
use anyhow::{ensure, Context, Result};
use deadpool_postgres::Transaction;
use electoral_log::messages::message::Message;
use electoral_log::messages::newtypes::AuditStatementKind;
use electoral_log::messages::statement::StatementBody;
use sequent_core::ballot::{BallotBoxSealPolicy, BallotStyle, ElectionStatus, LockedDown};
use sequent_core::election_config::design::{BallotDesign, DesignDigest, DesignMismatch};
use sequent_core::election_config::package_verify::CertificateIdentity;
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::hasura::core::VotingChannels;
use sequent_core::types::voter_import::VotersImportedEvidence;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
use voting_crypto::RecordDeserialize;

/// Where a readiness check stopped without a verdict, as error context. It
/// names the step for the operator; the underlying error stays in the logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadinessStage {
    Locks,
    OfficialEvidence,
    TestedEvidence,
    SignedAppend,
    /// Rehearsal comparisons: the event in the first request position.
    ReferenceEvidence,
    /// Rehearsal comparisons: the event in the second request position.
    ComparedEvidence,
}

impl std::fmt::Display for ReadinessStage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ReadinessStage::Locks => "the events could not be locked for a consistent snapshot; a voter import, signing or publication may be running on one of them",
            ReadinessStage::OfficialEvidence => "the official event's evidence could not be read",
            ReadinessStage::TestedEvidence => "the tested event's evidence could not be read",
            ReadinessStage::SignedAppend => "every check passed but the signed entry could not be confirmed on the official event's log; check its Logs before running it again",
            ReadinessStage::ReferenceEvidence => "the first compared event's evidence could not be read",
            ReadinessStage::ComparedEvidence => "the second compared event's evidence could not be read",
        })
    }
}

/// Take the existing import/signing/publication locks in stable event order.
/// Every official state row stays locked through the final signed append.
pub async fn lock_events(
    tx: &Transaction<'_>,
    tenant: &str,
    official: &str,
    tested: &str,
) -> Result<()> {
    lock_both(tx, tenant, official, tested)
        .await
        .context(ReadinessStage::Locks)
}

async fn lock_both(tx: &Transaction<'_>, tenant: &str, official: &str, tested: &str) -> Result<()> {
    ensure!(
        official != tested,
        "The official and tested events must differ"
    );
    let tenant_uuid = Uuid::parse_str(tenant)?;
    let mut events = [Uuid::parse_str(official)?, Uuid::parse_str(tested)?];
    events.sort();
    for event in events {
        signing::lock_signing_event(tx, tenant_uuid, event).await?;
        voter_import::lock_voter_imports(tx, tenant, &event.to_string()).await?;
        ballot_publication::lock_publication_event(tx, tenant, &event.to_string()).await?;
        let row = tx.query_opt(
            "SELECT id FROM sequent_backend.election_event WHERE tenant_id = $1 AND id = $2 FOR SHARE",
            &[&tenant_uuid, &event],
        ).await?;
        ensure!(
            row.is_some(),
            "Election event not found in the authenticated tenant"
        );
        tx.query(
            "SELECT id FROM sequent_backend.election WHERE tenant_id = $1 AND election_event_id = $2 ORDER BY id FOR SHARE",
            &[&tenant_uuid, &event],
        ).await?;
    }
    Ok(())
}

fn status(value: Option<Value>) -> Result<Option<ElectionStatus>> {
    value
        .map(serde_json::from_value)
        .transpose()
        .context("Invalid voting status")
}

async fn configuration(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
) -> Result<Option<ConfigurationEvidence>> {
    let Some((manifest, manifest_sha256)) =
        configuration_packages::manifest_of_event(tx, tenant, event).await?
    else {
        return Ok(None);
    };
    let row = tx.query_one(
        "SELECT approvers, external_id FROM sequent_backend.configuration_package WHERE tenant_id = $1 AND election_event_id = $2 ORDER BY revision DESC LIMIT 1",
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event)?],
    ).await?;
    let approvers: Vec<CertificateIdentity> = serde_json::from_value(row.try_get(0)?)?;
    // The record's key says which member of its package the event is: the
    // configuration's own external id, or a companion's.
    let recorded: String = row.try_get(1)?;
    let companion_role = configuration_packages::companion_role(&manifest, &recorded);
    Ok(Some(ConfigurationEvidence {
        external_id: manifest.configuration.external_id,
        revision: manifest.configuration.revision,
        content_sha256: manifest.content_sha256,
        manifest_sha256,
        approvers: approvers
            .iter()
            .map(serde_json::to_string)
            .collect::<std::result::Result<_, _>>()?,
        areas: manifest
            .content
            .ballot_designs
            .iter()
            .map(|design| design.area.clone())
            .collect(),
        companion_role,
    }))
}

/// File counts must describe the whole current registry, not just the last
/// additive CSV. Stable area names are the manifest's existing design keys.
async fn current_registry_counts(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
) -> Result<BTreeMap<String, u64>> {
    let names: BTreeMap<String, String> = area::get_event_areas(tx, tenant, event)
        .await?
        .into_iter()
        .filter_map(|area| area.name.map(|name| (area.id, name.trim().to_string())))
        .collect();
    let keycloak = get_keycloak_pool().await;
    let client = keycloak.get().await?;
    let realm = get_event_realm(tenant, event);
    registry_counts(&client, &realm, &names).await
}

/// The authoritative event census, one record per nonsystem identity. Missing,
/// unknown and ambiguous area assignments are retained under an empty key,
/// which a certified voter receipt can never accept.
pub async fn registry_counts(
    client: &deadpool_postgres::Client,
    realm: &str,
    names: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, u64>> {
    let rows = client
        .query(
            "SELECT area_id, count(*) FROM (
             SELECT u.id,
                    CASE WHEN count(DISTINCT a.value) = 1 THEN min(a.value) ELSE NULL END AS area_id
             FROM user_entity u
             JOIN realm r ON r.id = u.realm_id
             LEFT JOIN user_attribute a ON a.user_id = u.id AND a.name = $2
             WHERE r.name = $1 AND u.service_account_client_link IS NULL
             GROUP BY u.id
         ) AS census GROUP BY area_id",
            &[&realm, &sequent_core::types::keycloak::AREA_ID_ATTR_NAME],
        )
        .await
        .context("Could not count the current event registry")?;
    let mut counts = BTreeMap::new();
    for row in rows {
        let id: Option<String> = row.try_get(0)?;
        let name = id
            .as_ref()
            .and_then(|id| names.get(id))
            .map(|name| name.trim().to_string())
            .unwrap_or_default();
        *counts.entry(name).or_default() += u64::try_from(row.try_get::<_, i64>(1)?)?;
    }
    Ok(counts)
}

/// Every accepted ordinary ballot counts against an untouched official event,
/// including pending/rejected ballots and records awaiting log sequencing.
pub async fn ordinary_ballot_count(
    store: &electoral_log::adapters::postgres::PostgresStore,
    event: &str,
) -> Result<u64> {
    let count: i64 = store
        .client()
        .await?
        .query_one(
            "SELECT count(*) FROM ballot_box_ballot WHERE election_event_id = $1",
            &[&Uuid::parse_str(event)?],
        )
        .await?
        .try_get(0)?;
    Ok(u64::try_from(count)?)
}

/// The signed statement's details of a delivered voter-import receipt, when
/// its electoral-log signature verifies, it is this event's `VotersImported`
/// entry, and the evidence it signs is `evidence`; `None` otherwise. What
/// readiness judges a receipt by: never the mutable outbox copy alone.
async fn signed_receipt_details(
    tx: &Transaction<'_>,
    tenant: &str,
    store: &electoral_log::adapters::postgres::PostgresStore,
    board: &str,
    event: &str,
    evidence: &VotersImportedEvidence,
) -> Result<Option<serde_json::Value>> {
    let id = Uuid::parse_str(&evidence.import_id)?;
    let Some(delivered) = store.delivered(board, &delivery_id(id)).await? else {
        return Ok(None);
    };
    let message = Message::record_deserialize(&delivered.message.message)?;
    let key =
        crate::services::electoral_log_board::get_board_public_key(tx, tenant, Some(event), board)
            .await?;
    message
        .verify(&key)
        .context("Voter-import evidence has an invalid electoral-log signature")?;
    if message.statement.head.event.0 != event {
        return Ok(None);
    }
    match message.statement.body {
        StatementBody::Audit(entry)
            if entry.kind == AuditStatementKind::VotersImported
                && entry.entry_id == evidence.import_id =>
        {
            let details: serde_json::Value = serde_json::from_str(&entry.details_json)?;
            let signed: VotersImportedEvidence = serde_json::from_value(details.clone())?;
            Ok((signed == *evidence).then_some(details))
        }
        _ => Ok(None),
    }
}

/// Strict production accepts a receipt only when its signed statement carries
/// no rehearsal scope, whatever its outbox copy says.
pub fn strict_receipt_accepted(signed_details: Option<&serde_json::Value>) -> bool {
    signed_details.is_some_and(|details| details.get("rehearsal").is_none())
}

/// Why the ballots of every active publication together are not exactly the
/// signed designs of the Posts they publish; empty when they are. Posts that
/// publish nothing are not required: a test may publish only some Posts.
///
/// The same matcher as publication admission: `mismatches` are the
/// admission comparison of each published digest (after the runtime values
/// signed designs allow are put back), and [`coverage_problems`] refuses a
/// ballot outside the signed designs, an approved ballot of a published Post
/// that is missing, two ballots or two approved designs for one area and
/// Post, a style without EML, and an empty publication or approval.
pub fn published_design_problems(
    approved: &[BallotDesign],
    published: &[DesignDigest],
    mismatches: &[DesignMismatch],
    unreadable_styles: usize,
) -> Vec<String> {
    let posts: BTreeSet<&str> = published
        .iter()
        .map(|digest| digest.election.as_str())
        .collect();
    let expected: Vec<BallotDesign> = approved
        .iter()
        .filter(|design| posts.contains(design.election.as_str()))
        .cloned()
        .collect();
    mismatches
        .iter()
        .map(ToString::to_string)
        .chain(coverage_problems(
            &expected,
            published,
            unreadable_styles,
            &[],
        ))
        .collect()
}

/// What one active publication publishes outside its own stored scope.
/// Digests are matched against the whole signed configuration, so a signed
/// design of another Post would pass that comparison: each active ballot must
/// also be one of the approved (area, Post) ballots of the publication's own
/// Posts (`expected`, all of them for an event-wide publication), and each of
/// its Posts must have an approved design. Only the active ballots count: a
/// Post republished separately may leave tombstoned rows behind in an older
/// event-wide publication, which coverage across publications then checks.
pub fn publication_scope_problems(
    publication_id: &str,
    expected: &[BallotDesign],
    published: &[DesignDigest],
    posts_without_design: &[String],
) -> Vec<String> {
    let scope: BTreeSet<(&str, &str)> = expected
        .iter()
        .map(|design| (design.area.as_str(), design.election.as_str()))
        .collect();
    let outside: BTreeSet<(&str, &str)> = published
        .iter()
        .map(|digest| (digest.area.as_str(), digest.election.as_str()))
        .filter(|pair| !scope.contains(pair))
        .collect();
    posts_without_design
        .iter()
        .map(|post| {
            format!(
                "the signed configuration approves no ballot for the Post {post} \
                 of publication {publication_id}"
            )
        })
        .chain(outside.into_iter().map(|(area, election)| {
            format!(
                "the ballot of {area} in {election} is outside the Posts of publication \
                 {publication_id}"
            )
        }))
        .collect()
}

/// Whether an election that took voting has finished, under the seal's own
/// close rule: every counted channel CLOSED with a stop date, and the grace
/// deadline passed by `now`. Ballots without a status never prove a close.
/// `None` for an untouched or indeterminate election: it is neither closed
/// nor counted, and readiness reports an indeterminate one instead.
pub fn voting_closed(
    activity: ElectionActivity,
    status: Option<&ElectionStatus>,
    channels: &VotingChannels,
    presentation: &sequent_core::ballot::ElectionPresentation,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<bool> {
    (activity == ElectionActivity::Exercised).then(|| {
        status.is_some_and(|status| {
            deadline::seal_deadline(status, channels, presentation)
                .is_some_and(|(_, deadline)| deadline <= now)
        })
    })
}

/// The (election, area) ballot boxes of the event holding a cast or a
/// received ballot, whatever its status.
async fn boxes_with_ballots(
    store: &electoral_log::adapters::postgres::PostgresStore,
    event: &str,
) -> Result<BTreeSet<(String, String)>> {
    let rows = store
        .client()
        .await?
        .query(
            "SELECT election_id::text, area_id::text FROM ballot_box_ballot WHERE election_event_id = $1
             UNION
             SELECT election_id::text, area_id::text FROM ballot_box_received WHERE election_event_id = $1",
            &[&Uuid::parse_str(event)?],
        )
        .await?;
    let mut boxes = BTreeSet::new();
    for row in rows {
        boxes.insert((row.try_get(0)?, row.try_get(1)?));
    }
    Ok(boxes)
}

/// Inspect the active publication and seals of an event in its tested role.
pub async fn snapshot(tx: &Transaction<'_>, tenant: &str, event_id: &str) -> Result<EventEvidence> {
    snapshot_for(tx, tenant, event_id, SnapshotScope::Tested, false, false).await
}

#[derive(Clone, Copy)]
enum SnapshotScope {
    Official,
    Tested,
}

async fn tested_publication_evidence(
    tx: &Transaction<'_>,
    tenant: &str,
    event_id: &str,
) -> Result<(Option<PublicationEvidence>, BTreeSet<(String, String)>)> {
    let mut expected_boxes = BTreeSet::new();
    let mut publication_ids = Vec::new();
    let mut digests = Vec::new();
    let mut mismatches = Vec::new();
    let mut unreadable_styles = 0;
    let mut scope_problems = Vec::new();
    let mut all_styles_available = true;
    // Different elections may be published separately. Combine active styles
    // from every actual publication, excluding drafts and retired styles.
    let publication_rows = tx.query(
        "SELECT id::text FROM sequent_backend.ballot_publication WHERE tenant_id = $1 AND election_event_id = $2 AND deleted_at IS NULL AND published_at IS NOT NULL ORDER BY published_at DESC, id DESC",
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event_id)?],
    ).await?;
    for row in publication_rows {
        let id: String = row.try_get(0)?;
        let rows: Vec<_> =
            ballot_style::get_publication_ballot_styles(tx, tenant, event_id, &id, None)
                .await?
                .into_iter()
                .filter(|row| row.deleted_at.is_none())
                .collect();
        if rows.is_empty() {
            continue;
        }
        let checked = check_active_publication_designs(tx, tenant, event_id, &id).await?;
        all_styles_available &= rows.iter().all(|row| row.ballot_eml.is_some());
        match checked {
            Some(check) => {
                scope_problems.extend(publication_scope_problems(
                    &id,
                    &check.expected,
                    &check.digests,
                    &check.posts_without_design,
                ));
                digests.extend(check.digests);
                mismatches.extend(check.mismatches);
                unreadable_styles += check.unreadable_styles;
            }
            None => all_styles_available = false,
        }
        let styles: Vec<PublishedStyleSummary> = rows
            .iter()
            .filter_map(|row| row.ballot_eml.as_deref())
            .map(|ballot_eml| {
                serde_json::from_str::<BallotStyle>(ballot_eml).map(|style| (&style).into())
            })
            .collect::<std::result::Result<_, _>>()?;
        expected_boxes.extend(expected_ballot_boxes(&styles));
        publication_ids.push(id);
    }
    // No signed configuration, or a publication it can't check, is never a
    // match: there is nothing trustworthy to compare with.
    let manifest = configuration_packages::manifest_of_event(tx, tenant, event_id).await?;
    let design_problems = match &manifest {
        Some((manifest, _)) => scope_problems
            .into_iter()
            .chain(published_design_problems(
                &manifest.content.ballot_designs,
                &digests,
                &mismatches,
                unreadable_styles,
            ))
            .collect(),
        None => vec!["the event has no signed configuration to check its ballots against".into()],
    };
    let publication = publication_ids.first().map(|id| PublicationEvidence {
        publication_id: id.clone(),
        publication_ids: publication_ids.clone(),
        matches_manifest: all_styles_available && manifest.is_some() && design_problems.is_empty(),
        design_count: digests.len(),
        design_problems,
    });
    Ok((publication, expected_boxes))
}

/// `rehearsal_census`: whether the event's census evidence may be its bound
/// rehearsal-only receipt. Only the ERT side of a read-only rehearsal passes
/// it; strict production readiness never does, so the signed pair's receipt
/// never stands in for an official or final-test event's independent
/// certification.
async fn snapshot_for(
    tx: &Transaction<'_>,
    tenant: &str,
    event_id: &str,
    scope: SnapshotScope,
    read_only: bool,
    rehearsal_census: bool,
) -> Result<EventEvidence> {
    let event = election_event::get_election_event_by_id(tx, tenant, event_id).await?;
    let presentation = event.get_presentation()?.unwrap_or_default();
    let elections = election::get_elections(tx, tenant, event_id).await?;
    let ids: Vec<String> = elections
        .iter()
        .map(|election| election.id.clone())
        .collect();
    let ballot_box = if read_only {
        get_event_ballot_box_read_only(tx, tenant, event_id).await?
    } else {
        get_event_ballot_box(tx, tenant, event_id).await?
    };
    // Counts every stored status, including ballots not yet sequenced. All
    // current elections of this event are official; practice uses isolated
    // events until EMS-TEST-VOTING supplies an explicit designation contract.
    let ballot_count = ordinary_ballot_count(&ballot_box.store, event_id).await?;
    // Review-stage receipts are already stored ballots even before the voter
    // confirms casting. They cannot be evidence of an untouched official event.
    let received_ballot_count: i64 = ballot_box
        .store
        .client()
        .await?
        .query_one(
            "SELECT count(*) FROM ballot_box_received WHERE election_event_id = $1",
            &[&Uuid::parse_str(event_id)?],
        )
        .await?
        .try_get(0)?;
    let tally_count: i64 = tx.query_one(
        "SELECT count(*) FROM sequent_backend.tally_session WHERE tenant_id = $1 AND election_event_id = $2",
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event_id)?],
    ).await?.try_get(0)?;
    // Strict evidence first: an independent receipt whose signed statement
    // carries no rehearsal scope. Only the ERT side of the signed Official vs
    // ERT rehearsal may fall back to its rehearsal-only receipt, accepted only
    // when its signed statement binds to the event's own records.
    let strict = voter_import::latest_voter_import(tx, tenant, event_id).await?;
    let (voters, rehearsal_candidate) = match strict {
        Some(receipt) => (Some(receipt), false),
        None if rehearsal_census => (
            voter_import::latest_rehearsal_voter_import(tx, tenant, event_id)
                .await?
                .map(|(receipt, _outbox_scope)| receipt),
            true,
        ),
        None => (None, false),
    };
    let pending_import: bool = tx.query_one(
        "SELECT EXISTS (SELECT 1 FROM sequent_backend.tasks_execution WHERE tenant_id = $1 AND election_event_id = $2 AND type = 'IMPORT_USERS' AND execution_status = 'IN_PROGRESS')",
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event_id)?],
    ).await?.try_get(0)?;
    let voter_log_delivered = match &voters {
        Some(receipt) => {
            let signed = signed_receipt_details(
                tx,
                tenant,
                &ballot_box.store,
                &ballot_box.board,
                event_id,
                receipt,
            )
            .await?;
            match (&signed, rehearsal_candidate) {
                (Some(details), true) => {
                    signed_rehearsal_binds(tx, tenant, event_id, details).await?
                }
                (_, true) => false,
                (_, false) => strict_receipt_accepted(signed.as_ref()),
            }
        }
        None => false,
    };
    let current_voter_counts = current_registry_counts(tx, tenant, event_id).await?;
    let (publication, published_boxes) = match scope {
        SnapshotScope::Official => (None, BTreeSet::new()),
        SnapshotScope::Tested => tested_publication_evidence(tx, tenant, event_id).await?,
    };
    let seal_at_close = presentation.ballot_box_seal_policy() == BallotBoxSealPolicy::SEAL_AT_CLOSE;
    // Ballots are evidence an election took voting even when its status
    // says otherwise, and each box holding one must be sealed.
    let ballot_boxes = boxes_with_ballots(&ballot_box.store, event_id).await?;
    let uuids: Vec<Uuid> = ids
        .iter()
        .map(|id| Uuid::parse_str(id))
        .collect::<std::result::Result<_, _>>()?;
    let seals = ballot_box_seal::list_for_elections(
        tx,
        &Uuid::parse_str(tenant)?,
        &Uuid::parse_str(event_id)?,
        &uuids,
    )
    .await?;
    let sealed_boxes = seals
        .into_iter()
        .filter(|seal| {
            matches!(
                seal.status,
                ballot_box_seal::BallotBoxSealStatus::Sealed
                    | ballot_box_seal::BallotBoxSealStatus::Published
            ) && seal.seal_hash.as_ref().is_some_and(|hash| !hash.is_empty())
                && seal.sealed_at.is_some()
                && seal.log_record.is_some()
        })
        .map(|seal| (seal.election_id.to_string(), seal.area_id.to_string()))
        .collect();
    // Only elections that took voting must be closed and sealed; an untouched
    // one (published or not) is neither, and is never vacuous proof either:
    // with none exercised, nothing is closed.
    let mut any_exercised = false;
    let mut all_channels_closed = true;
    let mut exercised_ids = BTreeSet::new();
    let mut election_evidence = Vec::new();
    for election in elections {
        let election_presentation = election
            .presentation
            .clone()
            .map(serde_json::from_value::<sequent_core::ballot::ElectionPresentation>)
            .transpose()
            .context("Invalid election presentation")?
            .unwrap_or_default();
        let status = status(election.status)?;
        let channels: VotingChannels = election
            .voting_channels
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let has_ballots = ballot_boxes
            .iter()
            .any(|(election_id, _)| *election_id == election.id);
        let activity = election_activity(status.as_ref(), &channels, has_ballots, seal_at_close);
        let voting_closed = voting_closed(
            activity,
            status.as_ref(),
            &channels,
            &election_presentation,
            chrono::Utc::now(),
        );
        if let Some(closed) = voting_closed {
            any_exercised = true;
            all_channels_closed &= closed;
            exercised_ids.insert(election.id.clone());
        }
        election_evidence.push(ElectionEvidence {
            election_id: election.id,
            status,
            activity: Some(activity),
            voting_closed,
        });
    }
    let all_channels_closed = any_exercised && all_channels_closed;
    // The boxes to seal: the published ones of the elections that took
    // voting, and every box holding a ballot, even of an election no longer
    // listed. The official scope seals nothing.
    let expected_boxes = match scope {
        SnapshotScope::Official => BTreeSet::new(),
        SnapshotScope::Tested => published_boxes
            .into_iter()
            .filter(|(election_id, _)| exercised_ids.contains(election_id))
            .chain(ballot_boxes)
            .collect(),
    };
    Ok(EventEvidence {
        event_id: event_id.into(),
        configuration: configuration(tx, tenant, event_id).await?,
        voters,
        voter_log_delivered,
        current_voter_counts,
        voter_import_in_progress: pending_import,
        status: status(event.status)?,
        elections: election_evidence,
        ballot_count,
        received_ballot_count: u64::try_from(received_ballot_count)?,
        tally_session_count: u64::try_from(tally_count)?,
        publication,
        seal_at_close,
        expected_boxes,
        sealed_boxes,
        all_channels_closed,
        locked_down: presentation.locked_down == Some(LockedDown::LOCKED_DOWN),
    })
}

/// The only write is the signed entry after the pure evaluator passes.
pub async fn verify(
    tx: &Transaction<'_>,
    tenant: &str,
    official: &str,
    tested: &str,
    actor: &AuditActor,
) -> Result<ReadinessReport> {
    let evidence = ReadinessEvidence {
        official: snapshot_for(tx, tenant, official, SnapshotScope::Official, false, false)
            .await
            .context(ReadinessStage::OfficialEvidence)?,
        tested: snapshot(tx, tenant, tested)
            .await
            .context(ReadinessStage::TestedEvidence)?,
    };
    let report = readiness::evaluate(evidence, chrono::Utc::now().to_rfc3339());
    record_if_passed(
        report,
        &EventRecorder {
            tx,
            tenant,
            official,
            actor,
        },
    )
    .await
    .context(ReadinessStage::SignedAppend)
}

/// Advisory locks only. A rehearsal runs in a read-only transaction, which
/// refuses row locks as well as every write; imports and signing still wait.
pub async fn lock_events_read_only(
    tx: &Transaction<'_>,
    tenant: &str,
    reference: &str,
    compared: &str,
) -> Result<()> {
    lock_read_only(tx, tenant, reference, compared)
        .await
        .context(ReadinessStage::Locks)
}

async fn lock_read_only(
    tx: &Transaction<'_>,
    tenant: &str,
    reference: &str,
    compared: &str,
) -> Result<()> {
    ensure!(reference != compared, "The compared events must differ");
    let tenant_uuid = Uuid::parse_str(tenant)?;
    let mut events = [Uuid::parse_str(reference)?, Uuid::parse_str(compared)?];
    events.sort();
    for event in events {
        signing::lock_signing_event(tx, tenant_uuid, event).await?;
        voter_import::lock_voter_imports(tx, tenant, &event.to_string()).await?;
        let row = tx
            .query_opt(
                "SELECT id FROM sequent_backend.election_event WHERE tenant_id = $1 AND id = $2",
                &[&tenant_uuid, &event],
            )
            .await?;
        ensure!(
            row.is_some(),
            "Election event not found in the authenticated tenant"
        );
    }
    Ok(())
}

/// What a rehearsal-only census receipt signs: its purpose, the event and its
/// class, the exact package and the roster it imported.
pub fn rehearsal_receipt_scope(
    event_id: &str,
    manifest_sha256: &str,
    census_member: &str,
    census_sha256: &str,
) -> serde_json::Value {
    serde_json::json!({
        "purpose": "rehearsal",
        "event_id": event_id,
        "event_class": "ert",
        "manifest_sha256": manifest_sha256,
        "census_member": census_member,
        "census_sha256": census_sha256,
    })
}

/// Whether a rehearsal-only receipt's signed statement is this event's: its
/// signed scope is exactly the scope expected from the event's own records
/// (this event, recorded as its signed package's ERT companion, that
/// manifest, the census member that package binds and its signed digest), and
/// the evidence it signs is that roster: the member, the signed digest
/// declared, and the digest of the bytes read.
pub fn rehearsal_receipt_binds(
    signed_details: &serde_json::Value,
    event_id: &str,
    manifest_sha256: &str,
    role: Option<sequent_core::election_config::companion::CompanionRole>,
    declared: Option<&sequent_core::election_config::companion::CompanionCensus>,
) -> bool {
    let Some(declared) = declared else {
        return false;
    };
    if role != Some(sequent_core::election_config::companion::CompanionRole::Rehearsal)
        || manifest_sha256.len() != 64
    {
        return false;
    }
    let expected = rehearsal_receipt_scope(
        event_id,
        manifest_sha256,
        &declared.member,
        &declared.sha256,
    );
    let Ok(signed) = serde_json::from_value::<VotersImportedEvidence>(signed_details.clone())
    else {
        return false;
    };
    signed_details.get("rehearsal") == Some(&expected)
        && signed.file_name == declared.member
        && signed.declared_sha256.as_deref() == Some(declared.sha256.as_str())
        && signed.sha256.eq_ignore_ascii_case(&declared.sha256)
}

/// Whether the signed statement of the event's rehearsal-only receipt binds
/// to the event's own records.
async fn signed_rehearsal_binds(
    tx: &Transaction<'_>,
    tenant: &str,
    event_id: &str,
    signed_details: &serde_json::Value,
) -> Result<bool> {
    use sequent_core::election_config::companion::{companion_of, CompanionRole};
    let Some((manifest, manifest_sha256)) =
        configuration_packages::manifest_of_event(tx, tenant, event_id).await?
    else {
        return Ok(false);
    };
    let role = configuration_packages::companion_role_of_event(tx, tenant, event_id).await?;
    let declared = companion_of(&manifest.content.companion_events, CompanionRole::Rehearsal)
        .and_then(|companion| companion.census.as_ref());
    Ok(rehearsal_receipt_binds(
        signed_details,
        event_id,
        &manifest_sha256,
        role,
        declared,
    ))
}

/// Whether `role`'s side of `comparison` may read its rehearsal-only census
/// receipt: only the ERT side of the signed Official vs ERT pair. ERT vs STL,
/// Official vs STL and strict production never do.
pub fn rehearsal_census_side(comparison: RehearsalComparison, role: EventRole) -> bool {
    comparison == RehearsalComparison::OfficialErt && role == EventRole::Ert
}

fn rehearsal_scope(role: EventRole) -> SnapshotScope {
    match role {
        EventRole::Official => SnapshotScope::Official,
        _ => SnapshotScope::Tested,
    }
}

/// A read-only rehearsal comparison. It refuses to run unless the database
/// itself enforces read-only, and it has no recorder: its report type cannot
/// reach `record_if_passed` or the signed `ReadinessVerified` writer.
pub async fn compare_rehearsal(
    tx: &Transaction<'_>,
    tenant: &str,
    comparison: RehearsalComparison,
    reference: &str,
    compared: &str,
) -> Result<RehearsalReport> {
    let transaction = tx
        .query_one(
            "SELECT current_setting('transaction_read_only'), current_setting('transaction_isolation')",
            &[],
        )
        .await?;
    let read_only: String = transaction.try_get(0)?;
    let isolation: String = transaction.try_get(1)?;
    ensure!(
        read_only == "on" && isolation == "repeatable read",
        "A rehearsal comparison requires one read-only repeatable-read evidence snapshot"
    );
    let (left, right) = comparison.roles();
    let reference_evidence = snapshot_for(
        tx,
        tenant,
        reference,
        rehearsal_scope(left),
        true,
        rehearsal_census_side(comparison, left),
    )
    .await
    .context(ReadinessStage::ReferenceEvidence)?;
    let compared_evidence = snapshot_for(
        tx,
        tenant,
        compared,
        rehearsal_scope(right),
        true,
        rehearsal_census_side(comparison, right),
    )
    .await
    .context(ReadinessStage::ComparedEvidence)?;
    Ok(evaluate_rehearsal(
        comparison,
        reference_evidence,
        compared_evidence,
        chrono::Utc::now().to_rfc3339(),
    ))
}

struct EventRecorder<'a, 'tx> {
    tx: &'a Transaction<'tx>,
    tenant: &'a str,
    official: &'a str,
    actor: &'a AuditActor,
}

impl crate::ports::readiness::ReadinessRecorder for EventRecorder<'_, '_> {
    async fn record(&self, report: &ReadinessReport) -> Result<()> {
        let event =
            election_event::get_election_event_by_id(self.tx, self.tenant, self.official).await?;
        let board = crate::services::election_event_board::get_election_event_board(
            event.bulletin_board_reference,
        )
        .context("Official event has no log")?;
        let log = ElectoralLog::new(self.tx, self.tenant, Some(self.official), &board).await?;
        log.post_readiness_verified(self.official, report, self.actor)
            .await
    }
}

pub async fn record_if_passed(
    mut report: ReadinessReport,
    recorder: &impl crate::ports::readiness::ReadinessRecorder,
) -> Result<ReadinessReport> {
    if report.passed {
        report.log_entry_id = Some(Uuid::new_v4().to_string());
        recorder.record(&report).await?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// An election's activity and close as the snapshot computes them.
    fn lifecycle(
        status: Option<serde_json::Value>,
        has_ballots: bool,
    ) -> (ElectionActivity, Option<bool>) {
        let status: Option<ElectionStatus> =
            status.map(|value| serde_json::from_value(value).unwrap());
        let channels = VotingChannels::default();
        let activity = election_activity(status.as_ref(), &channels, has_ballots, true);
        let closed = voting_closed(
            activity,
            status.as_ref(),
            &channels,
            &Default::default(),
            chrono::Utc::now(),
        );
        (activity, closed)
    }

    #[test]
    fn only_a_counted_close_proves_an_election_that_took_voting_finished() {
        let at = "2026-10-13T10:00:00Z";
        // Opened and closed under the seal's rule.
        let closed = serde_json::json!({"voting_status": "CLOSED", "voting_period_dates": {
            "first_started_at": at, "last_stopped_at": at
        }});
        assert_eq!(
            lifecycle(Some(closed), false),
            (ElectionActivity::Exercised, Some(true))
        );
        // Ballots without a status took voting and can't be shown closed.
        assert_eq!(
            lifecycle(None, true),
            (ElectionActivity::Exercised, Some(false))
        );
        // No status and no ballot is unknown: neither closed nor counted.
        assert_eq!(
            lifecycle(None, false),
            (ElectionActivity::Indeterminate, None)
        );
        // An invalid state (started, stopped, yet still NOT_STARTED) with
        // ballots took voting, but it doesn't prove the close.
        let invalid = serde_json::json!({"voting_period_dates": {
            "first_started_at": at, "last_stopped_at": at
        }});
        assert_eq!(
            lifecycle(Some(invalid.clone()), true),
            (ElectionActivity::Exercised, Some(false))
        );
        // Without ballots it proves nothing either way.
        assert_eq!(
            lifecycle(Some(invalid), false),
            (ElectionActivity::Indeterminate, None)
        );
        // A known NOT_STARTED election is untouched and needs no close.
        assert_eq!(
            lifecycle(Some(serde_json::json!({})), false),
            (ElectionActivity::Untouched, None)
        );
    }

    fn approved(area: &str, election: &str, byte: &str) -> BallotDesign {
        BallotDesign {
            area: area.into(),
            election: election.into(),
            sha256: byte.repeat(32),
            version: 1,
        }
    }

    fn digest(area: &str, election: &str, byte: &str) -> DesignDigest {
        DesignDigest {
            area: area.into(),
            election: election.into(),
            sha256: byte.repeat(32),
        }
    }

    /// The admission comparison of the digests, as the design check makes it.
    fn problems(approved: &[BallotDesign], published: &[DesignDigest]) -> Vec<String> {
        let mismatches = sequent_core::election_config::design::mismatches(approved, published);
        published_design_problems(approved, published, &mismatches, 0)
    }

    #[test]
    fn a_partial_publication_of_signed_designs_is_valid_without_its_untouched_siblings() {
        let signed = [
            approved("Area A", "president", "ab"),
            approved("Area B", "president", "cd"),
            approved("Area A", "senate", "ef"),
            approved("Area B", "senate", "12"),
        ];
        // Only the president Post is published, every one of its areas once.
        let president = [
            digest("Area B", "president", "cd"),
            digest("Area A", "president", "ab"),
        ];
        assert_eq!(problems(&signed, &president), Vec::<String>::new());
        // Both Posts, in two publications.
        let both = [
            digest("Area A", "president", "ab"),
            digest("Area B", "president", "cd"),
            digest("Area A", "senate", "ef"),
            digest("Area B", "senate", "12"),
        ];
        assert_eq!(problems(&signed, &both), Vec::<String>::new());
    }

    /// The four signed designs of two Posts, president and senate.
    fn two_posts() -> Vec<BallotDesign> {
        vec![
            approved("Area A", "president", "ab"),
            approved("Area B", "president", "cd"),
            approved("Area A", "senate", "ef"),
            approved("Area B", "senate", "12"),
        ]
    }

    /// A publication's scope: the signed designs of its Posts.
    fn scoped(signed: &[BallotDesign], posts: &[&str]) -> Vec<BallotDesign> {
        signed
            .iter()
            .filter(|design| posts.contains(&design.election.as_str()))
            .cloned()
            .collect()
    }

    /// Readiness' problems for active publications given as (id, scope,
    /// active ballots).
    fn active_problems(
        signed: &[BallotDesign],
        publications: &[(&str, Vec<BallotDesign>, Vec<DesignDigest>)],
    ) -> Vec<String> {
        let mut found = Vec::new();
        let mut union = Vec::new();
        for (id, expected, active) in publications {
            found.extend(publication_scope_problems(id, expected, active, &[]));
            union.extend(active.iter().cloned());
        }
        found.extend(problems(signed, &union));
        found
    }

    #[test]
    fn a_valid_signed_design_published_outside_its_publication_scope_is_refused() {
        let signed = two_posts();
        // The senate publication carries the signed president ballots: each
        // digest matches the manifest, and together they cover president.
        let found = active_problems(
            &signed,
            &[(
                "senate-publication",
                scoped(&signed, &["senate"]),
                vec![
                    digest("Area A", "president", "ab"),
                    digest("Area B", "president", "cd"),
                ],
            )],
        );
        assert!(
            found.iter().any(|problem| problem.contains(
                "Area A in president is outside the Posts of publication senate-publication"
            )),
            "{found:?}"
        );
        // A Post of the publication with no approved design.
        let found = publication_scope_problems(
            "mayor-publication",
            &[],
            &[digest("Area A", "president", "ab")],
            &["mayor".to_string()],
        );
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("no ballot for the Post mayor")),
            "{found:?}"
        );
    }

    #[test]
    fn a_tombstoned_event_wide_publication_and_its_post_replacement_are_valid() {
        let signed = two_posts();
        // The event-wide publication keeps only senate active: president was
        // republished on its own, tombstoning the older president rows.
        let found = active_problems(
            &signed,
            &[
                (
                    "event-wide",
                    signed.clone(),
                    vec![
                        digest("Area A", "senate", "ef"),
                        digest("Area B", "senate", "12"),
                    ],
                ),
                (
                    "president-republish",
                    scoped(&signed, &["president"]),
                    vec![
                        digest("Area A", "president", "ab"),
                        digest("Area B", "president", "cd"),
                    ],
                ),
            ],
        );
        assert_eq!(found, Vec::<String>::new());
        // Coverage across publications still holds: a Post published with
        // one of its areas missing is refused.
        let found = active_problems(
            &signed,
            &[(
                "president-republish",
                scoped(&signed, &["president"]),
                vec![digest("Area A", "president", "ab")],
            )],
        );
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("Area B in president is not in this publication")),
            "{found:?}"
        );
    }

    #[test]
    fn a_post_published_alone_leaves_its_unused_sibling_unrequired() {
        let signed = two_posts();
        let found = active_problems(
            &signed,
            &[(
                "president-only",
                scoped(&signed, &["president"]),
                vec![
                    digest("Area A", "president", "ab"),
                    digest("Area B", "president", "cd"),
                ],
            )],
        );
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn a_published_ballot_outside_the_signed_designs_is_refused() {
        let signed = [
            approved("Area A", "president", "ab"),
            approved("Area B", "president", "cd"),
        ];
        let refused = |published: &[DesignDigest], needle: &str| {
            let found = problems(&signed, published);
            assert!(
                found.iter().any(|problem| problem.contains(needle)),
                "{needle}: {found:?}"
            );
        };
        // A changed (tampered) design.
        refused(
            &[
                digest("Area A", "president", "ab"),
                digest("Area B", "president", "99"),
            ],
            "Area B",
        );
        // An area the signed configuration has no design for.
        refused(
            &[
                digest("Area A", "president", "ab"),
                digest("Area B", "president", "cd"),
                digest("Area C", "president", "ab"),
            ],
            "Area C in president is not an approved ballot",
        );
        // A Post the signed configuration approves nothing for.
        refused(
            &[digest("Area A", "mayor", "ab")],
            "approves no ballot for this publication's Posts",
        );
        // One design used twice.
        refused(
            &[
                digest("Area A", "president", "ab"),
                digest("Area A", "president", "ab"),
                digest("Area B", "president", "cd"),
            ],
            "more than one ballot for Area A in president",
        );
        // A published Post missing one of its approved ballots.
        refused(
            &[digest("Area A", "president", "ab")],
            "Area B in president is not in this publication",
        );
        // Nothing published.
        refused(&[], "has no ballots");
        // A style without EML has no digest to compare.
        let published = [
            digest("Area A", "president", "ab"),
            digest("Area B", "president", "cd"),
        ];
        let found = published_design_problems(&signed, &published, &[], 1);
        assert!(found.iter().any(|problem| problem.contains("no EML")));
    }

    #[test]
    fn ambiguous_signed_evidence_is_never_a_match() {
        // Two approved designs for one ballot: which one is signed is not
        // for readiness to choose, even when the published one is either.
        let signed = [
            approved("Area A", "president", "ab"),
            approved("Area A", "president", "cd"),
        ];
        let found = problems(&signed, &[digest("Area A", "president", "ab")]);
        assert!(
            found
                .iter()
                .any(|problem| problem.contains("more than one design for Area A in president")),
            "{found:?}"
        );
        // No signed design at all.
        let unsigned = problems(&[], &[digest("Area A", "president", "ab")]);
        assert!(!unsigned.is_empty());
    }

    struct Recorder {
        entries: Mutex<Vec<Value>>,
        fail: bool,
    }

    impl crate::ports::readiness::ReadinessRecorder for Recorder {
        async fn record(&self, report: &ReadinessReport) -> Result<()> {
            ensure!(!self.fail, "The signed append failed");
            self.entries
                .lock()
                .unwrap()
                .push(serde_json::to_value(report)?);
            Ok(())
        }
    }

    fn report() -> ReadinessReport {
        readiness::evaluate(
            serde_json::from_value(readiness::tests::evidence()).unwrap(),
            "2026-10-14T10:00:00Z".into(),
        )
    }

    #[tokio::test]
    async fn failed_checks_write_nothing_and_passes_record_the_returned_evidence() {
        let recorder = Recorder {
            entries: Mutex::new(Vec::new()),
            fail: false,
        };
        let mut failed = report();
        failed.evidence.official.ballot_count = 1;
        let failed = readiness::evaluate(failed.evidence, failed.checked_at);
        assert!(!record_if_passed(failed, &recorder).await.unwrap().passed);
        assert!(recorder.entries.lock().unwrap().is_empty());
        let passed = record_if_passed(report(), &recorder).await.unwrap();
        assert!(passed.passed);
        assert!(passed.log_entry_id.is_some());
        assert_eq!(
            *recorder.entries.lock().unwrap(),
            [serde_json::to_value(&passed).unwrap()]
        );
    }

    #[tokio::test]
    async fn no_failed_check_of_any_kind_is_recorded_however_it_is_explained() {
        let recorder = Recorder {
            entries: Mutex::new(Vec::new()),
            fail: false,
        };
        let breakages: [fn(&mut ReadinessEvidence); 4] = [
            |evidence| evidence.tested.configuration = None,
            |evidence| evidence.tested.voter_log_delivered = false,
            |evidence| evidence.official.tally_session_count = 1,
            |evidence| evidence.tested.sealed_boxes.clear(),
        ];
        for (index, breakage) in breakages.into_iter().enumerate() {
            let mut evidence = report().evidence;
            breakage(&mut evidence);
            let failed = readiness::evaluate(evidence, "2026-10-14T10:00:00Z".into());
            assert!(!failed.checks[index].passed, "{index}");
            assert!(!failed.checks[index].findings.is_empty(), "{index}");
            let returned = record_if_passed(failed, &recorder).await.unwrap();
            assert!(!returned.passed);
            assert!(returned.log_entry_id.is_none());
        }
        assert!(recorder.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn each_stage_names_where_an_incomplete_check_stopped() {
        let stages = [
            ReadinessStage::Locks,
            ReadinessStage::OfficialEvidence,
            ReadinessStage::TestedEvidence,
            ReadinessStage::SignedAppend,
            ReadinessStage::ReferenceEvidence,
            ReadinessStage::ComparedEvidence,
        ];
        let texts: BTreeSet<String> = stages.iter().map(ToString::to_string).collect();
        assert_eq!(texts.len(), stages.len());
        let error = anyhow::anyhow!("internal detail").context(ReadinessStage::SignedAppend);
        assert_eq!(
            error.downcast_ref::<ReadinessStage>(),
            Some(&ReadinessStage::SignedAppend)
        );
        assert!(!error.to_string().contains("internal detail"));
    }

    #[tokio::test]
    async fn a_retried_pass_is_a_new_entry_never_a_replay_of_a_lost_response() {
        let recorder = Recorder {
            entries: Mutex::new(Vec::new()),
            fail: false,
        };
        let first = record_if_passed(report(), &recorder).await.unwrap();
        let retried = record_if_passed(report(), &recorder).await.unwrap();
        assert_ne!(first.log_entry_id, retried.log_entry_id);
        assert_eq!(recorder.entries.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn append_failure_is_never_a_successful_readiness_response() {
        let recorder = Recorder {
            entries: Mutex::new(Vec::new()),
            fail: true,
        };
        assert_eq!(
            record_if_passed(report(), &recorder)
                .await
                .unwrap_err()
                .to_string(),
            "The signed append failed"
        );
        assert!(recorder.entries.lock().unwrap().is_empty());
    }
}
