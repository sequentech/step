// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The seal of an election event's whole ballot database. Once every
//! election of the event is closed and every box seal is published, the
//! board gets one signed hash of every box seal and ballot count of the
//! event's electoral-log database, and its record is published next to the
//! box records.

use super::publish::{event_board, signing_key_of};
use super::record::event_name;
use super::seal::open_channel;
use super::{strict_presentation, with_timeout, SealEnvironment};
use crate::postgres::ballot_box_seal::{get_event_of, list_for_elections, BallotBoxSealStatus};
use crate::postgres::document::get_document;
use crate::postgres::election::get_elections;
use crate::postgres::election_event::get_election_event_by_id;
use anyhow::{anyhow, Context, Result};
use chrono::Utc;
use deadpool_postgres::{Client as DbClient, Transaction};
use electoral_log::adapters::ballot_box_seal::SealOutcome as StoredOutcome;
use electoral_log::adapters::postgres::{append_in, Delivered, PostgresStore};
use electoral_log::database_seal::{
    build, verify_database_record, BallotDatabaseSealManifest, DatabaseSealBox, DatabaseSealRecord,
    DATABASE_SEAL_FORMAT_V1,
};
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::seal::{BallotBoxSealManifest, SealRecordLogEntry};
use electoral_log::LogEntry;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use tokio_postgres::IsolationLevel;
use tracing::{info, instrument};
use uuid::Uuid;
use voting_crypto::RecordDeserialize;

/// The database record's document name; for a public record also its path
/// under the event's public folder.
pub const DATABASE_RECORD_NAME: &str = "ballot-box-seals/ballot-database.json";

/// The delivery ID of the event's database seal on the board, and the key
/// of the lock that serializes its runs.
pub fn database_seal_delivery_id(election_event_id: &Uuid) -> String {
    format!("ballot-database-seal:{election_event_id}")
}

/// The database record's document id, public or private: fixed per event,
/// so a retry can't add a second document. Version-4 shaped, as the
/// document table requires.
pub fn database_record_document_id(election_event_id: &Uuid) -> Uuid {
    let digest =
        Sha256::digest(format!("ballot-database-seal-record:{election_event_id}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Builder::from_random_bytes(bytes).into_uuid()
}

/// What [`seal_database`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatabaseSealOutcome {
    /// Not yet, and why: an election is open, a box isn't published, or the
    /// ballot database doesn't match the box seals.
    NotReady(String),
    /// Another run holds the event, or its electoral log isn't taking
    /// writes now; the next tick retries.
    Busy,
    /// Its record was published by an earlier run.
    AlreadyPublished,
    Published,
}

enum Signed {
    Done,
    Busy,
    NotReady(String),
}

/// Seals the ballot database of the event of the seal `seal_id`, if it is
/// ready (see [`seal_database`]).
pub async fn seal_database_of(
    client: &mut DbClient,
    environment: &dyn SealEnvironment,
    seal_id: &Uuid,
) -> Result<DatabaseSealOutcome> {
    let transaction = client.transaction().await?;
    let event = get_event_of(&transaction, seal_id).await?;
    transaction.commit().await?;
    let Some((tenant_id, election_event_id)) = event else {
        return Ok(DatabaseSealOutcome::NotReady(format!(
            "there is no ballot box seal {seal_id}"
        )));
    };
    seal_database(client, environment, &tenant_id, &election_event_id).await
}

/// Signs the event's ballot database seal onto its board, unless it is
/// there already, and publishes its record. Idempotent: a run that finds
/// the record published does nothing.
#[instrument(skip(client, environment), err)]
pub async fn seal_database(
    client: &mut DbClient,
    environment: &dyn SealEnvironment,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<DatabaseSealOutcome> {
    let tenant = tenant_id.to_string();
    let event = election_event_id.to_string();
    let delivery_id = database_seal_delivery_id(election_event_id);
    let transaction = client.transaction().await?;
    if !try_lock(&transaction, &delivery_id).await? {
        return Ok(DatabaseSealOutcome::Busy);
    }
    let document_id = database_record_document_id(election_event_id);
    if get_document(
        &transaction,
        &tenant,
        Some(event.clone()),
        &document_id.to_string(),
    )
    .await?
    .is_some()
    {
        return Ok(DatabaseSealOutcome::AlreadyPublished);
    }
    let boxes = match published_boxes(&transaction, tenant_id, election_event_id).await? {
        Ok(boxes) => boxes,
        Err(reason) => return Ok(DatabaseSealOutcome::NotReady(reason)),
    };
    let election_event = get_election_event_by_id(&transaction, &tenant, &event).await?;
    let board = event_board(&election_event)?;
    let store = environment.event_store(&event).await?;
    let delivered = match read_delivered(&store, &board, &delivery_id).await? {
        Some(delivered) => delivered,
        None => {
            match sign(
                &transaction,
                environment,
                &store,
                &board,
                (&tenant, &event),
                &delivery_id,
                &boxes,
            )
            .await?
            {
                Signed::Done => {}
                Signed::Busy => return Ok(DatabaseSealOutcome::Busy),
                Signed::NotReady(reason) => return Ok(DatabaseSealOutcome::NotReady(reason)),
            }
            read_delivered(&store, &board, &delivery_id)
                .await?
                .ok_or_else(|| {
                    anyhow!("The ballot database seal {delivery_id} is not on the bulletin board")
                })?
        }
    };

    // The record of what the board holds: the manifest is rebuilt at the
    // signed time from the box seals, which no longer change, and the record
    // is checked before it is published.
    let signed_message = delivered.message.message.clone();
    let message = Message::record_deserialize(&signed_message).map_err(|error| {
        anyhow!("The signed ballot database seal {delivery_id} does not decode: {error}")
    })?;
    let manifest = manifest_of(
        &store,
        (&tenant, &event),
        &boxes,
        Some(message.statement.head.timestamp),
    )
    .await?
    .map_err(|reason| anyhow!("The ballot database doesn't match its seal: {reason}"))?;
    let built = build(manifest)?;
    let system_pk = signing_key_of(&message)?;
    let record = DatabaseSealRecord::from_parts(
        &built.bytes,
        &signed_message,
        &system_pk,
        event_name(&election_event),
        SealRecordLogEntry::database_sealed(&delivered.record),
    )?;
    verify_database_record(&record, None).map_err(|error| {
        anyhow!("The ballot database seal record of event {event} does not verify: {error}")
    })?;
    let record_policy = strict_presentation(&election_event)?.ballot_box_seal_record_policy();
    let json = serde_json::to_vec_pretty(&record)?;
    let public_document_id = environment
        .upload_record(
            &transaction,
            &tenant,
            &event,
            DATABASE_RECORD_NAME,
            &json,
            document_id,
            record_policy,
        )
        .await?;
    transaction.commit().await?;
    info!(
        election_event_id = %event,
        log_delivery_id = %delivery_id,
        ballots_in_database = built.manifest.ballots_in_database,
        boxes = built.manifest.boxes.len(),
        database_hash = %hex::encode(built.hash),
        %record_policy,
        %public_document_id,
        "Sealed and published the ballot database"
    );
    Ok(DatabaseSealOutcome::Published)
}

/// Takes the event's database seal lock, without waiting, until the
/// transaction ends.
async fn try_lock(transaction: &Transaction<'_>, key: &str) -> Result<bool> {
    Ok(transaction
        .query_one(
            "SELECT pg_try_advisory_xact_lock(hashtextextended($1, 0))",
            &[&key],
        )
        .await
        .context("Error locking the ballot database seal")?
        .try_get(0)?)
}

/// The event's boxes, as `(election, area)`, once every election of the
/// event is closed and every box seal is published; otherwise why not.
async fn published_boxes(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<std::result::Result<BTreeSet<(String, String)>, String>> {
    let elections = get_elections(
        transaction,
        &tenant_id.to_string(),
        &election_event_id.to_string(),
    )
    .await?;
    let mut election_ids = Vec::with_capacity(elections.len());
    for election in &elections {
        if let Some(channel) = open_channel(election)? {
            return Ok(Err(format!(
                "election {} is not closed ({channel:?})",
                election.id
            )));
        }
        election_ids.push(Uuid::parse_str(&election.id)?);
    }
    let seals =
        list_for_elections(transaction, tenant_id, election_event_id, &election_ids).await?;
    if seals.is_empty() {
        return Ok(Err("the event has no ballot box seals".to_string()));
    }
    if let Some(seal) = seals
        .iter()
        .find(|seal| seal.status != BallotBoxSealStatus::Published)
    {
        return Ok(Err(format!(
            "the seal of the ballot box of election {} area {} is {}",
            seal.election_id, seal.area_id, seal.status
        )));
    }
    Ok(Ok(seals
        .iter()
        .map(|seal| (seal.election_id.to_string(), seal.area_id.to_string()))
        .collect()))
}

async fn read_delivered(
    store: &PostgresStore,
    board: &str,
    delivery_id: &str,
) -> Result<Option<Delivered>> {
    with_timeout(
        "Reading the electoral log",
        store.delivered(board, delivery_id),
    )
    .await
}

/// The manifest of the event's ballot database: one box per seal of the
/// event's electoral-log database, which must be exactly the published
/// `boxes`, each sealed and holding as many ballot rows as its seal says,
/// with no ballot row outside them. Sealed at `sealed_at`, or now but never
/// before the latest box seal.
async fn manifest_of(
    store: &PostgresStore,
    (tenant, event): (&str, &str),
    boxes: &BTreeSet<(String, String)>,
    sealed_at: Option<u64>,
) -> Result<std::result::Result<BallotDatabaseSealManifest, String>> {
    let seals = with_timeout(
        "Reading the ballot box seals",
        store.ballot_box_seals(event),
    )
    .await?;
    let counts: BTreeMap<(String, String), i64> = with_timeout(
        "Counting the ballots of the boxes",
        store.ballot_counts(event),
    )
    .await?
    .into_iter()
    .map(|(election_id, area_id, ballots)| ((election_id, area_id), ballots))
    .collect();
    let mut database_boxes = Vec::with_capacity(seals.len());
    let mut latest_seal = 0u64;
    for seal in &seals {
        let key = (seal.election_id.clone(), seal.area_id.clone());
        let name = format!(
            "the ballot box of election {} area {}",
            seal.election_id, seal.area_id
        );
        if !boxes.contains(&key) {
            return Ok(Err(format!("{name} has no published seal")));
        }
        let StoredOutcome::Sealed {
            seal_hash,
            manifest,
            ballots_in_box,
            ballots_counted,
        } = &seal.outcome
        else {
            return Ok(Err(format!("the seal of {name} failed")));
        };
        let ballots = counts.get(&key).copied().unwrap_or(0);
        if ballots != *ballots_in_box {
            return Ok(Err(format!(
                "{name} holds {ballots} ballots, its seal {ballots_in_box}"
            )));
        }
        latest_seal = latest_seal.max(BallotBoxSealManifest::from_bytes(manifest)?.sealed_at);
        database_boxes.push(DatabaseSealBox {
            election_id: seal.election_id.clone(),
            area_id: seal.area_id.clone(),
            seal_hash: seal_hash
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("The seal hash of {name} is not 64 bytes"))?,
            ballots_in_box: u64::try_from(*ballots_in_box)?,
            ballots_counted: u64::try_from(*ballots_counted)?,
        });
    }
    if database_boxes.len() != boxes.len() {
        return Ok(Err(format!(
            "{} of the event's {} ballot boxes have a seal in its ballot database",
            database_boxes.len(),
            boxes.len()
        )));
    }
    let ballots_in_database = counts.values().sum::<i64>();
    let ballots_in_boxes = database_boxes
        .iter()
        .map(|item| item.ballots_in_box)
        .sum::<u64>();
    if u64::try_from(ballots_in_database)? != ballots_in_boxes {
        return Ok(Err(format!(
            "{} of the {ballots_in_database} ballots of the database are in no sealed box",
            u64::try_from(ballots_in_database)?.saturating_sub(ballots_in_boxes)
        )));
    }
    let sealed_at = match sealed_at {
        Some(sealed_at) => sealed_at,
        None => {
            // Whole seconds, rounded up, as for the box seals.
            let now = Utc::now();
            let seconds = now.timestamp() + i64::from(now.timestamp_subsec_nanos() > 0);
            u64::try_from(seconds)?.max(latest_seal)
        }
    };
    Ok(Ok(BallotDatabaseSealManifest {
        format: DATABASE_SEAL_FORMAT_V1.to_string(),
        tenant_id: tenant.to_string(),
        election_event_id: event.to_string(),
        sealed_at,
        ballots_in_database: u64::try_from(ballots_in_database)?,
        boxes: database_boxes,
    }))
}

/// Why the ballot database isn't sealed when cast-vote records on the board
/// have no ballot in the database.
pub fn orphaned_reason(orphaned: i64) -> String {
    format!(
        "{orphaned} cast-vote record(s) on the bulletin board have no ballot in the ballot \
         database"
    )
}

/// Builds the manifest now and appends its signed statement to the board,
/// admitted for the electoral log's order like a box seal.
async fn sign(
    transaction: &Transaction<'_>,
    environment: &dyn SealEnvironment,
    store: &PostgresStore,
    board: &str,
    (tenant, event): (&str, &str),
    delivery_id: &str,
    boxes: &BTreeSet<(String, String)>,
) -> Result<Signed> {
    // Each box seal matched every ballot of its box with its cast-vote record;
    // a record whose ballot isn't in the database is a ballot that went missing.
    let orphaned = with_timeout(
        "Checking the cast-vote records' ballots",
        store.orphaned_records_count(board, event),
    )
    .await?;
    if orphaned > 0 {
        return Ok(Signed::NotReady(orphaned_reason(orphaned)));
    }
    let manifest = match manifest_of(store, (tenant, event), boxes, None).await? {
        Ok(manifest) => manifest,
        Err(reason) => return Ok(Signed::NotReady(reason)),
    };
    let built = build(manifest)?;
    let signing_key = environment
        .signing_key(transaction, tenant, event, board)
        .await?;
    let signing_data = SigningData::with_signers(signing_key.clone(), "", signing_key);
    let message =
        Message::ballot_database_sealed_message(&built.manifest, built.hash, &signing_data)?;
    let entry = LogEntry {
        delivery_id: delivery_id.to_string(),
        message: (&message).try_into()?,
    };
    let scope = crate::services::electoral_log_deferral::scope_key(tenant, event);
    let admission = match crate::services::electoral_log::ScopeAdmission::admit(&scope).await {
        Ok(admission) => admission,
        Err(error) if crate::services::electoral_log_deferral::is_scope_gated(&error) => {
            info!(
                scope,
                "The ballot database seal waits for its electoral log's order: {error:#}"
            );
            return Ok(Signed::Busy);
        }
        Err(error) => return Err(error),
    };
    let mut event_client = store.client().await?;
    let tx = event_client
        .build_transaction()
        .isolation_level(IsolationLevel::ReadCommitted)
        .start()
        .await?;
    append_in(&tx, board, &[entry]).await?;
    tx.commit().await?;
    admission.end().await;
    Ok(Signed::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_delivery_id_and_document_id_are_fixed_per_event() {
        let event = Uuid::new_v4();
        assert_eq!(
            database_seal_delivery_id(&event),
            format!("ballot-database-seal:{event}")
        );
        assert_eq!(
            database_record_document_id(&event),
            database_record_document_id(&event)
        );
        assert_ne!(
            database_record_document_id(&event),
            database_record_document_id(&Uuid::new_v4())
        );
        assert_eq!(database_record_document_id(&event).get_version_num(), 4);
    }
}
