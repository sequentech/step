// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only
//! Election event databases against a real server: `ELECTORAL_LOG_PG_*` name the base
//! database, with a role that may create databases.

use anyhow::Result;
use electoral_log::{
    adapters::{
        events::{ActivityMark, EventDatabases, RetiredEventDatabase},
        postgres::{LogScope, PostgresStore},
        transfer::{
            ExportManifest, ExportedRecord, SignedCheckpoint, EXPORT_FORMAT_V1, EXPORT_FORMAT_V2,
        },
    },
    messages::{
        message::{Message, SigningData},
        newtypes::{
            ElectoralLogCheckpointReason, ElectoralLogCheckpointV2, ElectoralLogContinuation,
            EventIdString,
        },
    },
    ports::ElectoralLogStore,
    proofs::LogState,
    service::BoardClient,
    ElectoralLogMessage, LogEntry, LogQuery,
};
use std::sync::Arc;
use uuid::Uuid;
use voting_crypto::signing::{SigningKey, VerificationKey};

/// A signer for the ballot box's records.
fn test_signer() -> electoral_log::signer::SharedSigner {
    electoral_log::signer::software(
        voting_crypto::signing::SigningKey::generate().expect("a signing key"),
    )
}

fn databases() -> Result<EventDatabases> {
    EventDatabases::from_env()
}

/// The board name of an event, as Windmill names it.
fn board(tenant: &Uuid, event: &Uuid) -> String {
    format!(
        "testtenant{}event{}",
        &tenant.simple().to_string()[..17],
        event.simple()
    )
}

fn entry(delivery: &str, created: i64) -> LogEntry {
    LogEntry {
        delivery_id: delivery.into(),
        message: ElectoralLogMessage {
            id: 0,
            created,
            sender_pk: "sender".into(),
            statement_timestamp: created,
            statement_kind: "KeycloakUserEvent".into(),
            message: vec![1, 2, 3, created as u8],
            version: "2".into(),
            user_id: Some(format!("user-{created}")),
            username: Some("O'Brien".into()),
            election_id: None,
            area_id: None,
            ballot_id: None,
            ballot: None,
        },
    }
}

fn entries(range: std::ops::Range<i64>) -> Vec<LogEntry> {
    range.map(|n| entry(&format!("delivery-{n}"), n)).collect()
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_tenant_log_has_a_database_of_its_own() -> Result<()> {
    let databases = databases()?;
    let (tenant, other_tenant) = (Uuid::new_v4(), Uuid::new_v4());
    let board = format!("testtenant{}", tenant.simple());
    let tenant_id = tenant.to_string();
    assert!(databases.tenant(&tenant_id).await?.is_none());
    let client = BoardClient::new(Arc::new(databases.clone()));
    // Without its database a tenant's board reads nothing and takes nothing.
    assert!(!client.has_board(&board).await?);
    assert_eq!(client.count(&board, &LogQuery::default()).await?, 0);
    assert!(client.create_board(&board).await.is_err());

    databases.create_tenant(&tenant_id).await?;
    databases.create_tenant(&tenant_id).await?;
    let entry = databases.tenant(&tenant_id).await?.unwrap();
    assert_eq!(
        entry.database_name,
        databases.tenant_database_name(&tenant_id)?
    );
    assert!(databases.is_tenant_database(&entry.database_name));
    assert!(!databases.is_event_database(&entry.database_name));
    assert!(databases.tenants().await?.contains(&entry));

    client.create_board(&board).await?;
    client.append(&board, &entries(0..3)).await?;
    assert_eq!(client.count(&board, &LogQuery::default()).await?, 3);
    assert_eq!(client.query(&board, &LogQuery::default()).await?.len(), 3);
    // Another tenant's board is in another database.
    let foreign = format!("testtenant{}", other_tenant.simple());
    assert!(!client.has_board(&foreign).await?);
    assert!(client.append(&foreign, &entries(3..4)).await.is_err());

    let catalog = databases.catalog().client().await?;
    catalog
        .batch_execute(&format!(
            "DROP DATABASE \"{}\" WITH (FORCE)",
            entry.database_name
        ))
        .await?;
    catalog
        .batch_execute(&format!(
            "DELETE FROM electoral_log_tenants WHERE tenant_id = '{tenant}'"
        ))
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_deleted_events_database_is_retired_with_its_records() -> Result<()> {
    let databases = databases()?;
    let (tenant, other_tenant, event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let board = board(&tenant, &event);
    let event_id = event.to_string();
    assert!(databases
        .retire_event(&tenant.to_string(), &event_id, 1_791_000_000)
        .await?
        .is_none());
    databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    let client = BoardClient::new(Arc::new(databases.clone()));
    client.create_board(&board).await?;
    client.append(&board, &entries(0..4)).await?;

    assert!(databases
        .retire_event(&other_tenant.to_string(), &event_id, 1_791_000_000)
        .await
        .is_err());
    let retired = databases
        .retire_event(&tenant.to_string(), &event_id, 1_791_000_000)
        .await?
        .unwrap();
    assert_eq!(
        retired.database_name,
        format!(
            "{}_r1791000000_{}",
            databases.connection().database(),
            event.simple()
        )
    );
    assert!(!databases.has_event(&event_id).await?);
    assert!(!client.has_board(&board).await?);
    assert_eq!(
        databases.retired_events(&tenant.to_string()).await?,
        vec![retired.clone()]
    );

    // The records are still there, in a database that takes no connections.
    let catalog = databases.catalog().client().await?;
    let allows: bool = catalog
        .query_one(
            "SELECT datallowconn FROM pg_database WHERE datname = $1",
            &[&retired.database_name],
        )
        .await?
        .get(0);
    assert!(!allows);
    catalog
        .batch_execute(&format!(
            "ALTER DATABASE \"{}\" WITH ALLOW_CONNECTIONS true",
            retired.database_name
        ))
        .await?;
    let kept = databases.connection().store_of(&retired.database_name, 1)?;
    assert_eq!(kept.count(&board, &LogQuery::default()).await?, 4);
    kept.close();

    // The same event ID can be created again, with an empty log.
    databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    client.create_board(&board).await?;
    assert_eq!(client.count(&board, &LogQuery::default()).await?, 0);
    databases.drop_event(&tenant.to_string(), &event_id).await?;
    catalog
        .batch_execute(&format!(
            "DROP DATABASE \"{}\" WITH (FORCE)",
            retired.database_name
        ))
        .await?;
    catalog
        .batch_execute(&format!(
            "DELETE FROM electoral_log_retired_events WHERE database_name = '{}'",
            retired.database_name
        ))
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_reset_drops_its_tenants_retired_databases_only() -> Result<()> {
    let databases = databases()?;
    let (tenant, other_tenant, event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let event_id = event.to_string();
    databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    let retired = databases
        .retire_event(&tenant.to_string(), &event_id, 1_791_000_001)
        .await?
        .unwrap();

    let claimed = RetiredEventDatabase {
        tenant_id: other_tenant.to_string(),
        ..retired.clone()
    };
    assert!(databases.drop_retired(&claimed).await.is_err());
    // The refused drop leaves the database and its catalog entry.
    assert!(database_exists(&databases, &retired.database_name).await?);
    assert_eq!(
        databases.retired_events(&tenant.to_string()).await?.len(),
        1
    );
    for malformed in [
        RetiredEventDatabase {
            tenant_id: "not-a-tenant".into(),
            ..retired.clone()
        },
        RetiredEventDatabase {
            election_event_id: "not-an-event".into(),
            ..retired.clone()
        },
    ] {
        assert!(databases.drop_retired(&malformed).await.is_err());
    }

    databases.drop_retired(&retired).await?;
    assert!(!database_exists(&databases, &retired.database_name).await?);
    assert!(databases
        .retired_events(&tenant.to_string())
        .await?
        .is_empty());
    // A retry finds nothing left to do.
    databases.drop_retired(&retired).await?;
    Ok(())
}

async fn database_exists(databases: &EventDatabases, database: &str) -> Result<bool> {
    Ok(databases
        .catalog()
        .client()
        .await?
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)",
            &[&database],
        )
        .await?
        .get(0))
}

async fn allows_connections(databases: &EventDatabases, database: &str) -> Result<bool> {
    Ok(databases
        .catalog()
        .client()
        .await?
        .query_one(
            "SELECT datallowconn FROM pg_database WHERE datname = $1",
            &[&database],
        )
        .await?
        .get(0))
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_retired_events_database_is_read_and_closed_again() -> Result<()> {
    let databases = databases()?;
    let (tenant, event, live_event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let board = board(&tenant, &event);
    databases
        .create_event(&tenant.to_string(), &event.to_string())
        .await?;
    let client = BoardClient::new(Arc::new(databases.clone()));
    client.create_board(&board).await?;
    client.append(&board, &entries(0..4)).await?;
    let retired = databases
        .retire_event(&tenant.to_string(), &event.to_string(), 1_791_000_001)
        .await?
        .unwrap();

    let read = databases
        .read_retired_event(&retired, |store| async move {
            let records = store
                .query_scope(LogScope::Database, &LogQuery::default())
                .await?;
            // The read can't change what the database keeps.
            let written = store
                .append(&board, &mut entries(4..5).into_iter().map(Ok))
                .await;
            Ok((records, written.is_err()))
        })
        .await?;
    assert_eq!(read.0.len(), 4);
    assert!(read.1, "a retired database was written to");
    assert!(!allows_connections(&databases, &retired.database_name).await?);

    // A read that fails closes the database too.
    let failed = databases
        .read_retired_event(&retired, |_| async {
            anyhow::bail!("the read failed") as Result<()>
        })
        .await;
    assert!(failed.is_err());
    assert!(!allows_connections(&databases, &retired.database_name).await?);

    // A database left open, as by a process that stopped while reading, is
    // closed by the next read of any retired database of the server.
    let catalog = databases.catalog().client().await?;
    catalog
        .batch_execute(&format!(
            "ALTER DATABASE \"{}\" WITH ALLOW_CONNECTIONS true",
            retired.database_name
        ))
        .await?;
    databases
        .read_retired_event(&retired, |_| async { Ok(()) })
        .await?;
    assert!(!allows_connections(&databases, &retired.database_name).await?);

    // Only a database the catalog lists as the tenant's retired one is opened.
    databases
        .create_event(&tenant.to_string(), &live_event.to_string())
        .await?;
    let live = databases.event(&live_event.to_string()).await?.unwrap();
    let posing = RetiredEventDatabase {
        election_event_id: live_event.to_string(),
        tenant_id: tenant.to_string(),
        database_name: live.database_name.clone(),
    };
    assert!(databases
        .read_retired_event(&posing, |_| async { Ok(()) })
        .await
        .is_err());
    assert!(allows_connections(&databases, &live.database_name).await?);
    let foreign = RetiredEventDatabase {
        tenant_id: Uuid::new_v4().to_string(),
        ..retired.clone()
    };
    assert!(databases
        .read_retired_event(&foreign, |_| async { Ok(()) })
        .await
        .is_err());

    databases
        .drop_event(&tenant.to_string(), &live_event.to_string())
        .await?;
    catalog
        .batch_execute(&format!(
            "DROP DATABASE \"{}\" WITH (FORCE)",
            retired.database_name
        ))
        .await?;
    catalog
        .batch_execute(&format!(
            "DELETE FROM electoral_log_retired_events WHERE database_name = '{}'",
            retired.database_name
        ))
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn event_databases_are_created_routed_and_dropped() -> Result<()> {
    let databases = databases()?;
    let (tenant, other_tenant, event) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let board = board(&tenant, &event);
    let event_id = event.to_string();
    assert!(!databases.has_event(&event_id).await?);
    databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    // Creating it again is harmless; another tenant cannot claim it.
    databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    assert!(databases
        .create_event(&other_tenant.to_string(), &event_id)
        .await
        .is_err());
    let entry = databases.event(&event_id).await?.unwrap();
    assert_eq!(entry.tenant_id, tenant.to_string());
    assert_eq!(entry.database_name, databases.database_name(&event_id)?);

    let client = BoardClient::new(Arc::new(databases.clone()));
    client.create_board(&board).await?;
    client.append(&board, &entries(0..5)).await?;
    assert_eq!(client.count(&board, &LogQuery::default()).await?, 5);
    assert_eq!(client.query(&board, &LogQuery::default()).await?.len(), 5);
    // Another tenant's board name for the same event reads nothing.
    let foreign = self::board(&other_tenant, &event);
    assert!(!client.has_board(&foreign).await?);
    assert_eq!(client.count(&foreign, &LogQuery::default()).await?, 0);
    assert!(client
        .query(&foreign, &LogQuery::default())
        .await?
        .is_empty());
    assert!(client.append(&foreign, &entries(5..6)).await.is_err());
    // Nor can it be created in the event's database.
    assert!(client.create_board(&foreign).await.is_err());
    assert!(!client.has_board(&foreign).await?);
    // A board of an event without a database neither.
    let unknown = self::board(&tenant, &Uuid::new_v4());
    assert!(!client.has_board(&unknown).await?);
    assert_eq!(client.count(&unknown, &LogQuery::default()).await?, 0);

    // Another tenant cannot drop it.
    assert!(databases
        .drop_event(&other_tenant.to_string(), &event_id)
        .await
        .is_err());
    assert!(databases.has_event(&event_id).await?);
    databases.apply_schema(&event_id).await?;
    assert!(client.has_board(&board).await?);

    databases.drop_event(&tenant.to_string(), &event_id).await?;
    assert!(!databases.has_event(&event_id).await?);
    assert!(!client.has_board(&board).await?);
    databases.drop_event(&tenant.to_string(), &event_id).await?;

    // A database a failed creation left unregistered is dropped too.
    let unregistered = Uuid::new_v4().to_string();
    let name = databases.database_name(&unregistered)?;
    let catalog = databases.catalog().client().await?;
    catalog
        .batch_execute(&format!("CREATE DATABASE \"{name}\""))
        .await?;
    databases
        .drop_event(&tenant.to_string(), &unregistered)
        .await?;
    assert!(catalog
        .query_opt("SELECT 1 FROM pg_database WHERE datname = $1", &[&name])
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn ballot_activity_marks_clear_only_when_older_than_the_margin() -> Result<()> {
    let databases = databases()?;
    let (tenant, event) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    databases.create_event(&tenant, &event).await?;
    let marked = |activity: &[electoral_log::adapters::events::BallotActivity]| {
        activity
            .iter()
            .find(|activity| activity.election_event_id == event)
            .cloned()
    };
    assert!(marked(&databases.events_with_ballot_activity().await?).is_none());
    databases
        .mark_ballot_activity(&event, ActivityMark::Immediate)
        .await?;
    let activity = marked(&databases.events_with_ballot_activity().await?).unwrap();
    assert_eq!(activity.tenant_id, tenant);
    // Too young: a vote accepted while the event was checked may not be marked yet.
    assert!(!databases.clear_ballot_activity(&activity).await?);
    databases
        .catalog()
        .client()
        .await?
        .execute(
            "UPDATE electoral_log_events SET ballots_accepted_at = now() - interval '2 minutes' \
             WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?;
    let old = marked(&databases.events_with_ballot_activity().await?).unwrap();
    // A mark renewed since it was read stays.
    databases
        .mark_ballot_activity(&event, ActivityMark::Immediate)
        .await?;
    assert!(!databases.clear_ballot_activity(&old).await?);
    databases
        .catalog()
        .client()
        .await?
        .execute(
            "UPDATE electoral_log_events SET ballots_accepted_at = now() - interval '2 minutes' \
             WHERE election_event_id = $1::text::uuid",
            &[&event],
        )
        .await?;
    let old = marked(&databases.events_with_ballot_activity().await?).unwrap();
    // A mark young when it was read stays, however late the check ends.
    let young = electoral_log::adapters::events::BallotActivity {
        listed_at: old.marked_at + std::time::Duration::from_secs(30),
        ..old.clone()
    };
    assert!(!databases.clear_ballot_activity(&young).await?);
    assert!(databases.clear_ballot_activity(&old).await?);
    assert!(marked(&databases.events_with_ballot_activity().await?).is_none());
    databases.drop_event(&tenant, &event).await?;
    Ok(())
}

/// Export the logs of `store` with their records.
async fn export(store: &PostgresStore) -> Result<(Vec<ExportedRecord>, ExportManifest)> {
    let mut records = Vec::new();
    let logs = store
        .export_logs(|record| {
            records.push(record);
            Ok(())
        })
        .await?;
    Ok((
        records,
        ExportManifest {
            format: EXPORT_FORMAT_V1.into(),
            election_event_id: "source".into(),
            board_log_uid: None,
            ballot_verification_keys: vec![],
            logs,
        },
    ))
}

fn sign(
    key: &SigningKey,
    checkpoint: &electoral_log::proofs::Checkpoint,
) -> Result<SignedCheckpoint> {
    let reason = ElectoralLogCheckpointReason::Periodic;
    Ok(SignedCheckpoint {
        checkpoint: checkpoint.clone(),
        reason,
        signer_pk: VerificationKey::from_sk(key)?.to_b64_string()?,
        signature: key
            .sign(&electoral_log::proofs::checkpoint_signed_message(
                checkpoint, reason,
            )?)?
            .to_b64_string()?,
    })
}

async fn import(
    store: &PostgresStore,
    manifest: &ExportManifest,
    records: &[ExportedRecord],
    anchors: &[electoral_log::proofs::Checkpoint],
) -> Result<Vec<electoral_log::adapters::transfer::ImportedLog>> {
    store
        .import_logs(
            manifest,
            &mut records.iter().cloned().map(anyhow::Ok),
            anchors,
        )
        .await
}

/// A signed record, as Windmill appends it.
fn signed_entry(delivery: &str, message: &Message) -> Result<LogEntry> {
    Ok(LogEntry {
        delivery_id: delivery.into(),
        message: ElectoralLogMessage::try_from(message)?,
    })
}

/// The record of a checkpoint published of the log, as Windmill appends it.
fn checkpoint_entry(
    sd: &SigningData,
    checkpoint: &electoral_log::proofs::Checkpoint,
) -> Result<LogEntry> {
    let message = Message::electoral_log_checkpoint_message(
        EventIdString("event".into()),
        ElectoralLogCheckpointV2 {
            log_uid: checkpoint.log_uid.hyphenated().to_string(),
            tree_size: checkpoint.tree_size,
            root: hex::encode(&checkpoint.root),
            reason: ElectoralLogCheckpointReason::Periodic,
        },
        sd,
    )?;
    signed_entry(&format!("checkpoint-{}", checkpoint.tree_size), &message)
}

/// The record that a board continues the log whose last checkpoint is `previous`.
fn continuation_entry(
    sd: &SigningData,
    previous: &electoral_log::proofs::Checkpoint,
) -> Result<LogEntry> {
    let message = Message::electoral_log_continuation_message(
        EventIdString("event".into()),
        ElectoralLogContinuation {
            previous_log_name: previous.log_name.clone(),
            previous_log_uid: previous.log_uid.hyphenated().to_string(),
            tree_size: previous.tree_size,
            root: hex::encode(&previous.root),
        },
        sd,
    )?;
    signed_entry(&format!("continuation-{}", previous.log_uid), &message)
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn exported_logs_import_with_their_roots_and_tampering_is_refused() -> Result<()> {
    let databases = databases()?;
    let tenant = Uuid::new_v4();
    let [source_event, target_event, tampered_event, chained_event, unlinked_event] =
        [(); 5].map(|_| Uuid::new_v4());
    let key = SigningKey::generate()?;
    let sd = SigningData::new(key.clone(), "", key.clone());
    let source_board = board(&tenant, &source_event);
    let source = databases
        .create_event(&tenant.to_string(), &source_event.to_string())
        .await?;
    source.create_board(&source_board).await?;
    source
        .append(
            &source_board,
            &mut entries(0..7).into_iter().map(anyhow::Ok),
        )
        .await?;
    let journal = source.journal();
    let early = journal.checkpoint(&source_board).await?;
    // The publication of `early` is recorded in the log.
    source
        .append(
            &source_board,
            &mut std::iter::once(checkpoint_entry(&sd, &early))
                .chain(entries(7..11).into_iter().map(anyhow::Ok)),
        )
        .await?;
    let late = journal.checkpoint(&source_board).await?;
    let (records, mut manifest) = export(&source).await?;
    assert_eq!(records.len(), 12);
    assert_eq!(manifest.logs.len(), 1);
    assert_eq!(manifest.logs[0].checkpoint, late);
    assert_eq!(manifest.logs[0].state, LogState::Open);
    manifest.logs[0].published = vec![sign(&key, &early)?, sign(&key, &late)?];

    let target = databases
        .create_event(&tenant.to_string(), &target_event.to_string())
        .await?;
    // `early` is a checkpoint this environment published itself.
    let imported = import(&target, &manifest, &records, std::slice::from_ref(&early)).await?;
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].checkpoint, late);
    assert_eq!(imported[0].verified_checkpoints, 2);
    assert_eq!(imported[0].anchored_checkpoints, 1);
    let logs = target.logs().await?;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].state, LogState::Sealed);
    // The imported log is sealed and cannot be imported twice.
    assert!(target
        .append(
            &source_board,
            &mut entries(12..13).into_iter().map(anyhow::Ok)
        )
        .await
        .is_err());
    assert!(import(&target, &manifest, &records, &[]).await.is_err());
    // A proof from the imported copy verifies against a checkpoint of the source.
    let id = target
        .query_scope(LogScope::Database, &LogQuery::default())
        .await?
        .last()
        .unwrap()
        .id;
    let proof = target
        .record_proof(
            &target.journal(),
            LogScope::Board(&source_board),
            id,
            Some(&early),
        )
        .await?;
    proof.verify(&early)?;
    let report = target
        .audit(&source_board, &[early.clone(), late.clone()])
        .await?;
    assert!(report.is_clean(), "{:?}", report.findings());

    let tampered = databases
        .create_event(&tenant.to_string(), &tampered_event.to_string())
        .await?;
    let mut changed = records.clone();
    changed[3].username = Some("changed".into());
    let mut reordered = records.clone();
    reordered.swap(1, 2);
    let mut missing = records.clone();
    missing.remove(5);
    let mut forged = manifest.clone();
    forged.logs[0].published[0].signature = forged.logs[0].published[1].signature.clone();
    let mut other_root = manifest.clone();
    other_root.logs[0].published[0].checkpoint.root = vec![7; 32];
    other_root.logs[0].published[0] = sign(&key, &other_root.logs[0].published[0].checkpoint)?;
    // The log records the publication of `early`, so the export cannot leave it out.
    let mut unpublished = manifest.clone();
    unpublished.logs[0].published.remove(0);
    let other_anchor = electoral_log::proofs::Checkpoint {
        root: vec![7; 32],
        ..early.clone()
    };
    for (manifest, records, anchors) in [
        (&manifest, &changed, vec![]),
        (&manifest, &reordered, vec![]),
        (&manifest, &missing, vec![]),
        (&forged, &records, vec![]),
        (&other_root, &records, vec![]),
        (&unpublished, &records, vec![]),
        (&manifest, &records, vec![other_anchor]),
    ] {
        assert!(import(&tampered, manifest, records, &anchors)
            .await
            .is_err());
        assert!(
            tampered.logs().await?.is_empty(),
            "a refused import stored a log"
        );
    }

    // An export of the imported event holds the sealed log, then the event's board,
    // which records that it continues the sealed log.
    let target_board = board(&tenant, &target_event);
    target.create_board(&target_board).await?;
    target
        .append(
            &target_board,
            &mut std::iter::once(continuation_entry(&sd, &late))
                .chain(entries(20..22).into_iter().map(anyhow::Ok)),
        )
        .await?;
    let (chain_records, mut chain_manifest) = export(&target).await?;
    assert_eq!(chain_manifest.logs.len(), 2);
    chain_manifest.logs[0].published = manifest.logs[0].published.clone();
    let chained = databases
        .create_event(&tenant.to_string(), &chained_event.to_string())
        .await?;
    let imported = import(
        &chained,
        &chain_manifest,
        &chain_records,
        std::slice::from_ref(&early),
    )
    .await?;
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[0].anchored_checkpoints, 1);

    // A board that does not record the log before it is refused.
    let unlinked = databases
        .create_event(&tenant.to_string(), &unlinked_event.to_string())
        .await?;
    import(&unlinked, &manifest, &records, &[]).await?;
    let unlinked_board = board(&tenant, &unlinked_event);
    unlinked.create_board(&unlinked_board).await?;
    unlinked
        .append(
            &unlinked_board,
            &mut entries(30..32).into_iter().map(anyhow::Ok),
        )
        .await?;
    let (unlinked_records, mut unlinked_manifest) = export(&unlinked).await?;
    unlinked_manifest.logs[0].published = manifest.logs[0].published.clone();
    let error = import(&tampered, &unlinked_manifest, &unlinked_records, &[])
        .await
        .expect_err("a log that continues nothing was imported");
    assert!(
        error
            .to_string()
            .contains("does not record that it continues"),
        "{error:#}"
    );
    assert!(tampered.logs().await?.is_empty());

    for event in [
        source_event,
        target_event,
        tampered_event,
        chained_event,
        unlinked_event,
    ] {
        databases
            .drop_event(&tenant.to_string(), &event.to_string())
            .await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn upgrading_an_event_database_completes_its_ballot_box() -> Result<()> {
    use electoral_log::adapters::ballot_box_received::{
        ReceiveBallot, ReceiveOutcome, ReceivedSignature,
    };
    let databases = databases()?;
    let (tenant, event, election, area) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4().to_string(),
        Uuid::new_v4().to_string(),
    );
    let event_id = event.to_string();
    let store = databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    store.create_ballot_box(&event_id).await?;
    // The ballot box as it was before received ballots and seals.
    let suffix = event.simple();
    store
        .client()
        .await?
        .batch_execute(&format!(
            "ALTER TABLE ballot_box_received DETACH PARTITION ballot_box_received_{suffix};
             DROP TABLE ballot_box_received_{suffix};
             DROP TABLE ballot_box_seal;"
        ))
        .await?;

    databases.apply_schema(&event_id).await?;
    databases.apply_schema(&event_id).await?;
    let triggers: Vec<String> = store
        .client()
        .await?
        .query(
            "SELECT tgname::text FROM pg_trigger WHERE tgrelid = $1::text::regclass ORDER BY 1",
            &[&format!("ballot_box_received_{suffix}")],
        )
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        triggers,
        ["received_privacy_evidence", "received_privacy_guard"]
    );
    assert_eq!(
        store.ballot_boards(&event_id).await?.len(),
        usize::try_from(electoral_log::adapters::ballot_box::BALLOT_BOARDS)?
    );
    assert!(!store.has_ballot_box_seals(&event_id).await?);
    let received = store
        .receive_ballot(
            &ReceiveBallot {
                election_event_id: &event_id,
                election_id: &election,
                area_id: &area,
                voter_id: "voter",
                ballot_hash: "hash",
                content: "content",
                voter_signing_pk: "key",
                voter_ballot_signature: "signature",
            },
            chrono::DateTime::from_timestamp_millis(1_841_396_472_000).unwrap(),
            |_| {
                Ok(ReceivedSignature {
                    ballot_id: "ABCD-EF01".into(),
                    key_id: "key".into(),
                    received_signature: "signed".into(),
                })
            },
        )
        .await?;
    assert!(matches!(received, ReceiveOutcome::Received(_)));
    databases.drop_event(&tenant.to_string(), &event_id).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn independent_boards_import_with_explicit_main_board_and_verified_links() -> Result<()> {
    let databases = databases()?;
    let tenant = Uuid::new_v4();
    let events = [(); 3].map(|_| Uuid::new_v4());
    let result = async {
        let source = databases
            .create_event(&tenant.to_string(), &events[0].to_string())
            .await?;
        let main = board(&tenant, &events[0]);
        let election = format!("test-election-{}", Uuid::new_v4().simple());
        let continuation = format!("test-copy-{}", Uuid::new_v4().simple());
        source.create_board(&main).await?;
        source.create_board(&election).await?;
        source
            .append(&main, &mut entries(0..2).into_iter().map(anyhow::Ok))
            .await?;
        source
            .append(&election, &mut entries(2..4).into_iter().map(anyhow::Ok))
            .await?;
        let checkpoint = source.journal().checkpoint(&election).await?;
        let key = SigningKey::generate()?;
        let sd = SigningData::new(key.clone(), "", key);
        source.create_board(&continuation).await?;
        source
            .append(
                &continuation,
                &mut std::iter::once(continuation_entry(&sd, &checkpoint)),
            )
            .await?;
        let (records, mut manifest) = export(&source).await?;
        manifest.format = EXPORT_FORMAT_V2.into();
        manifest.board_log_uid = Some(source.journal().checkpoint(&main).await?.log_uid);
        let target = databases
            .create_event(&tenant.to_string(), &events[1].to_string())
            .await?;
        let imported = import(&target, &manifest, &records, &[]).await?;
        assert_eq!(imported.len(), 3);
        assert_eq!(manifest.board().unwrap().checkpoint.log_name, main);
        for (actual, expected) in imported.iter().zip(&manifest.logs) {
            assert_eq!(actual.checkpoint, expected.checkpoint);
        }
        let tampered = databases
            .create_event(&tenant.to_string(), &events[2].to_string())
            .await?;
        manifest
            .logs
            .retain(|log| log.checkpoint.log_name != election);
        let records: Vec<_> = records
            .into_iter()
            .filter(|record| record.log_name != election)
            .collect();
        assert!(import(&tampered, &manifest, &records, &[])
            .await
            .unwrap_err()
            .to_string()
            .contains("continuation"));
        assert!(tampered.logs().await?.is_empty());
        manifest.board_log_uid = Some(Uuid::new_v4());
        assert!(import(&tampered, &manifest, &records, &[])
            .await
            .unwrap_err()
            .to_string()
            .contains("main board"));
        assert!(tampered.logs().await?.is_empty());
        Ok(())
    }
    .await;
    for event in events {
        databases
            .drop_event(&tenant.to_string(), &event.to_string())
            .await?;
    }
    result
}

/// An event's export carries its ballot boards with its main board, and the
/// copy imports them into a new event that has a ballot box of its own.
#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn an_event_with_a_ballot_box_imports_into_another_with_its_own() -> Result<()> {
    let databases = databases()?;
    let tenant = Uuid::new_v4();
    let events = [(); 2].map(|_| Uuid::new_v4());
    let result = async {
        let source = databases
            .create_event(&tenant.to_string(), &events[0].to_string())
            .await?;
        let main = board(&tenant, &events[0]);
        source.create_board(&main).await?;
        source.create_ballot_box(&events[0].to_string()).await?;
        source
            .append(&main, &mut entries(0..2).into_iter().map(anyhow::Ok))
            .await?;
        let (records, mut manifest) = export(&source).await?;
        manifest.format = EXPORT_FORMAT_V2.into();
        manifest.board_log_uid = Some(source.journal().checkpoint(&main).await?.log_uid);
        let target = databases
            .create_event(&tenant.to_string(), &events[1].to_string())
            .await?;
        target.create_board(&board(&tenant, &events[1])).await?;
        target.create_ballot_box(&events[1].to_string()).await?;
        let imported = import(&target, &manifest, &records, &[]).await?;
        assert_eq!(imported.len(), manifest.logs.len());
        Ok(())
    }
    .await;
    for event in events {
        databases
            .drop_event(&tenant.to_string(), &event.to_string())
            .await?;
    }
    result
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn retired_privacy_retention_is_bounded_and_keeps_the_log_read_only() -> Result<()> {
    use chrono::{Duration, Utc};
    use electoral_log::adapters::privacy::{BallotIdentity, ForensicNetworkRecord, PrivacyPurge};

    let databases = databases()?;
    let (tenant, event, election, area) = (
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4(),
    );
    let event_id = event.to_string();
    let board = board(&tenant, &event);
    let store = databases
        .create_event(&tenant.to_string(), &event_id)
        .await?;
    store.create_board(&board).await?;
    store
        .append(&board, &mut entries(0..2).into_iter().map(Ok))
        .await?;
    store
        .set_ballot_identity(&event_id, BallotIdentity::Pseudonym)
        .await?;
    store
        .allocate_voter_pseudonyms(
            &event_id,
            &["first".into(), "second".into(), "third".into()],
        )
        .await?;
    let pseudonym = store.voter_pseudonym(&event_id, "first").await?.unwrap();
    let before = Utc::now();
    for index in 0..2 {
        store
            .record_forensic_network(&ForensicNetworkRecord {
                election_event_id: &event_id,
                election_id: Some(&election.to_string()),
                area_id: Some(&area.to_string()),
                event_kind: "cast",
                delivery_id: &format!("retired-network-{index}"),
                pseudonym: &pseudonym,
                ballot_id: Some("ABCD-EFGH"),
                ip: "192.0.2.1",
                country: Some("GB"),
                user_agent: None,
                recorded_at: before - Duration::days(1),
            })
            .await?;
    }
    assert_eq!(store.refresh_forensic_summary(&event_id, 10).await?, 2);
    let retired = databases
        .retire_event(&tenant.to_string(), &event_id, 1_791_000_009)
        .await?
        .unwrap();
    assert!(!allows_connections(&databases, &retired.database_name).await?);

    // Every retention transaction is bounded, and each one closes the database.
    assert_eq!(
        databases
            .purge_retired_privacy(&retired, PrivacyPurge::Mappings, 1)
            .await?,
        1
    );
    assert!(!allows_connections(&databases, &retired.database_name).await?);
    assert_eq!(
        databases
            .purge_retired_privacy(&retired, PrivacyPurge::Mappings, 10)
            .await?,
        2
    );
    assert_eq!(
        databases
            .purge_retired_privacy(&retired, PrivacyPurge::Network(before), 1)
            .await?,
        1
    );
    assert_eq!(
        databases
            .purge_retired_privacy(&retired, PrivacyPurge::Network(before), 10)
            .await?,
        1
    );
    assert!(!allows_connections(&databases, &retired.database_name).await?);
    let board_read = board.clone();
    databases.read_retired_event(&retired, |store| async move {
        assert_eq!(store.count(&board_read, &LogQuery::default()).await?, 2);
        let client = store.client().await?;
        let row = client.query_one(
            "SELECT (SELECT count(*) FROM sequent_backend.voter_pseudonym),
                    (SELECT count(*) FROM sequent_backend.forensic_network_record),
                    (SELECT count(*) FROM sequent_backend.forensic_network_summary),
                    (SELECT sum(removed)::bigint FROM sequent_backend.privacy_purge_evidence WHERE kind='mappings'),
                    (SELECT sum(removed)::bigint FROM sequent_backend.privacy_purge_evidence WHERE kind='network')", &[]).await?;
        assert_eq!(row.get::<_, i64>(0), 0);
        assert_eq!(row.get::<_, i64>(1), 0);
        assert_eq!(row.get::<_, i64>(2), 0);
        assert_eq!(row.get::<_, i64>(3), 3);
        assert_eq!(row.get::<_, i64>(4), 2);
        assert!(client.execute("DELETE FROM sequent_backend.privacy_purge_evidence", &[]).await.is_err());
        Ok(())
    }).await?;
    assert!(!allows_connections(&databases, &retired.database_name).await?);
    assert!(databases
        .purge_retired_privacy(&retired, PrivacyPurge::Mappings, 0)
        .await
        .is_err());
    assert!(!allows_connections(&databases, &retired.database_name).await?);
    assert!(databases
        .read_retired_event(&retired, |_| async {
            anyhow::bail!("read failed") as Result<()>
        })
        .await
        .is_err());
    assert!(!allows_connections(&databases, &retired.database_name).await?);
    let foreign = RetiredEventDatabase {
        tenant_id: Uuid::new_v4().to_string(),
        ..retired.clone()
    };
    assert!(databases
        .purge_retired_privacy(&foreign, PrivacyPurge::Mappings, 1)
        .await
        .is_err());
    let catalog = databases.catalog().client().await?;
    catalog
        .batch_execute(&format!(
            "DROP DATABASE \"{}\" WITH (FORCE)",
            retired.database_name
        ))
        .await?;
    catalog
        .execute(
            "DELETE FROM electoral_log_retired_events WHERE database_name=$1",
            &[&retired.database_name],
        )
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn event_privacy_retention_visits_active_and_every_retired_copy() -> Result<()> {
    use chrono::{Duration, Utc};
    use electoral_log::adapters::privacy::{BallotIdentity, ForensicNetworkRecord, PrivacyPurge};
    let databases = databases()?;
    let tenant = Uuid::new_v4().to_string();
    let event = Uuid::new_v4().to_string();
    let before = Utc::now();
    let mut copies = Vec::new();
    for copy in 0..3 {
        let store = databases.create_event(&tenant, &event).await?;
        store
            .set_ballot_identity(&event, BallotIdentity::Pseudonym)
            .await?;
        store
            .allocate_voter_pseudonyms(&event, &["first".into(), "second".into()])
            .await?;
        let code = store.voter_pseudonym(&event, "first").await?.unwrap();
        store
            .record_forensic_network(&ForensicNetworkRecord {
                election_event_id: &event,
                election_id: None,
                area_id: None,
                event_kind: "signin",
                delivery_id: "same-operation-in-retained-copy",
                pseudonym: &code,
                ballot_id: None,
                ip: "192.0.2.1",
                country: None,
                user_agent: None,
                recorded_at: before - Duration::days(1),
            })
            .await?;
        if copy < 2 {
            copies.push(
                databases
                    .retire_event(&tenant, &event, 1_791_000_020 + copy)
                    .await?
                    .unwrap(),
            );
        }
    }
    assert!(databases
        .purge_event_privacy(
            &Uuid::new_v4().to_string(),
            &event,
            PrivacyPurge::Mappings,
            1
        )
        .await
        .is_err());
    assert_eq!(
        databases
            .purge_event_privacy(&tenant, &event, PrivacyPurge::Mappings, 1)
            .await?,
        3
    );
    assert_eq!(
        databases
            .purge_event_privacy(&tenant, &event, PrivacyPurge::Mappings, 1)
            .await?,
        3
    );
    assert_eq!(
        databases
            .purge_event_privacy(&tenant, &event, PrivacyPurge::Mappings, 1)
            .await?,
        0
    );
    assert_eq!(
        databases
            .purge_event_privacy(&tenant, &event, PrivacyPurge::Network(before), 1)
            .await?,
        3
    );
    assert_eq!(
        databases
            .purge_event_privacy(&tenant, &event, PrivacyPurge::Network(before), 1)
            .await?,
        0
    );
    for copy in &copies {
        assert!(!allows_connections(&databases, &copy.database_name).await?);
        databases
            .read_retired_event(copy, |store| async move {
                let row = store
                    .client()
                    .await?
                    .query_one(
                        "SELECT (SELECT count(*) FROM sequent_backend.voter_pseudonym),
                 (SELECT count(*) FROM sequent_backend.forensic_network_record)",
                        &[],
                    )
                    .await?;
                assert_eq!(row.get::<_, i64>(0), 0);
                assert_eq!(row.get::<_, i64>(1), 0);
                Ok(())
            })
            .await?;
    }
    databases.drop_event(&tenant, &event).await?;
    let catalog = databases.catalog().client().await?;
    for copy in copies {
        catalog
            .batch_execute(&format!(
                "DROP DATABASE \"{}\" WITH (FORCE)",
                copy.database_name
            ))
            .await?;
        catalog
            .execute(
                "DELETE FROM electoral_log_retired_events WHERE database_name=$1",
                &[&copy.database_name],
            )
            .await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_deleted_tenants_log_database_is_dropped() -> Result<()> {
    let databases = databases()?;
    let (tenant, other_tenant) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    // Nothing to drop yet.
    databases.drop_tenant(&tenant).await?;
    databases.create_tenant(&tenant).await?;
    databases.create_tenant(&other_tenant).await?;
    let database = databases.tenant(&tenant).await?.unwrap().database_name;
    databases.tenant_store(&tenant).await?;

    databases.drop_tenant(&tenant).await?;
    assert!(databases.tenant(&tenant).await?.is_none());
    let catalog = databases.catalog().client().await?;
    let exists: bool = catalog
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = $1)",
            &[&database],
        )
        .await?
        .get(0);
    assert!(!exists, "{database} is still there");
    // Another tenant's log is untouched, and dropping again is a no-op.
    assert!(databases.tenant(&other_tenant).await?.is_some());
    databases.drop_tenant(&tenant).await?;
    databases.drop_tenant(&other_tenant).await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires ELECTORAL_LOG_PG_* with a role that may create databases"]
async fn a_tenants_retired_databases_count_their_ballots() -> Result<()> {
    use electoral_log::adapters::ballot_box::{AcceptBallot, AcceptOutcome, BallotStatus};

    let databases = databases()?;
    let (tenant, other) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    assert_eq!(databases.retired_ballots(&tenant).await?, 0);
    for (owner, ballots) in [(&tenant, 2), (&tenant, 0), (&other, 1)] {
        let event = Uuid::new_v4().to_string();
        let store = databases.create_event(owner, &event).await?;
        store.create_ballot_box(&event).await?;
        let (election, area) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        for _ in 0..ballots {
            let (voter, ballot) = (
                Uuid::new_v4().to_string(),
                Uuid::new_v4().simple().to_string(),
            );
            let outcome = store
                .accept_ballot(
                    &AcceptBallot {
                        election_event_id: &event,
                        election_id: &election,
                        area_id: &area,
                        voter_id: &voter,
                        ballot_id: &ballot,
                        format: "test",
                        content: "ciphertext",
                        voter_signature: None,
                        pseudonym_hash: &[1; 64],
                        ballot_hash: &[2; 64],
                        voting_channel: "ONLINE",
                        status: BallotStatus::Valid,
                        voter_ip: None,
                        voter_country: None,
                        username: None,
                        allowed_votes: 1,
                    },
                    &test_signer(),
                )
                .await?;
            assert!(
                matches!(outcome, AcceptOutcome::Accepted { .. }),
                "{outcome:?}"
            );
        }
        databases
            .retire_event(owner, &event, 1_791_000_030)
            .await?
            .unwrap();
    }
    // Only the tenant's own retired copies count.
    assert_eq!(databases.retired_ballots(&tenant).await?, 2);
    assert_eq!(databases.retired_ballots(&other).await?, 1);

    for owner in [&tenant, &other] {
        for retired in databases.retired_events(owner).await? {
            databases.drop_retired(&retired).await?;
        }
    }
    assert_eq!(databases.retired_ballots(&tenant).await?, 0);
    Ok(())
}
