// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! An action's electoral-log entries exist exactly when the action does.

#[path = "support/recorded_entries.rs"]
mod recorded_entries;
#[path = "support/schema.rs"]
mod schema;

use deadpool_postgres::{Client, Transaction};
use electoral_log::messages::message::Message;
use electoral_log::messages::newtypes::*;
use recorded_entries::recorded_entries;
use std::sync::{Once, OnceLock};
use uuid::Uuid;
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::RecordDeserialize;
use windmill::services::electoral_log_action::ActionLog;
use windmill::services::electoral_log_board::ensure_tenant_log;

const ADMIN_ID: &str = "0f6f2ae0-6f4c-4c0f-9a3c-3f1d9b0f7c11";

/// The tests share one runtime: the electoral log's connections belong to the
/// one that opened them.
fn run<F: std::future::Future>(test: F) -> F::Output {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
        })
        .block_on(test)
}

async fn client() -> Client {
    static SET: Once = Once::new();
    SET.call_once(|| {
        std::env::set_var("MASTER_SECRET", "5a".repeat(32));
        std::env::set_var("ENV_SLUG", "actionstest");
    });
    schema::pool().await.get().await.unwrap()
}

async fn new_tenant(client: &Client) -> String {
    let tenant = Uuid::new_v4();
    client
        .execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("tenant-{tenant}")],
        )
        .await
        .unwrap();
    tenant.to_string()
}

async fn admin_log<'a>(tx: &'a Transaction<'a>, tenant: &str, event: &str) -> ActionLog<'a> {
    ActionLog::for_admin_user(tx, tenant, event, ADMIN_ID, Some("ada".into()), None, None)
        .await
        .unwrap()
}

/// Records one entry of each kind an action has.
async fn record_every_kind(log: &ActionLog<'_>) {
    let user = || Some(ADMIN_ID.to_string());
    let name = || Some("ada".to_string());
    let election = || Uuid::new_v4().to_string();
    let elections = || Some(vec![election()]);
    let online = || VotingChannelString("ONLINE".into());

    log.election_published(elections(), election(), None, user(), name())
        .await
        .unwrap();
    for election_id in [Some(election()), None] {
        log.election_open(election_id.clone(), elections(), online(), user(), name())
            .await
            .unwrap();
        log.election_pause(election_id.clone(), online(), user(), name())
            .await
            .unwrap();
        log.election_close(election_id, elections(), online(), user(), name())
            .await
            .unwrap();
    }
    log.keygen(user(), name(), Some(election())).await.unwrap();
    log.key_insertion_start(user(), name(), elections())
        .await
        .unwrap();
    log.key_insertion("trustee1".into(), user(), name(), elections())
        .await
        .unwrap();
    log.tally_open(elections(), user(), name()).await.unwrap();
    log.tally_close(elections(), user(), name()).await.unwrap();
    log.tally_resumed_with_resolution(elections(), vec![election()])
        .await
        .unwrap();
    log.tally_paused_pending_resolution(elections(), vec![election()])
        .await
        .unwrap();
    log.tally_tie_resolved(elections(), election(), election(), user(), name())
        .await
        .unwrap();
    log.tally_tie_resolution_updated(elections(), election(), election(), user(), name())
        .await
        .unwrap();
    log.results_publication_action(
        ResultsPublicationDetails {
            publication_id: ResultsPublicationIdString(election()),
            action: ResultsPublicationAction::Publish,
            route_scope: ResultsPublicationRouteScopeString("event".into()),
            route_election_id: ElectionIdString(None),
            access: ResultsPublicationAccessString("public".into()),
            visibility_scope: ResultsPublicationVisibilityScopeString("all".into()),
            contest_ids: vec![],
        },
        user(),
        name(),
    )
    .await
    .unwrap();
    log.approval_matrix_updated(1, "ab".repeat(32), user(), name())
        .await
        .unwrap();
    log.monitoring_config_changed(
        MonitoringConfigChangeDetails {
            origin: MonitoringConfigOrigin::Editor,
            preset: None,
            mode: MonitoringDashboardMode::Configured,
            generation: 1,
            revisions: vec![],
        },
        user(),
        name(),
    )
    .await
    .unwrap();
    log.configuration_package(
        ConfigurationPackageImportDetails {
            package: ConfigurationPackageDetails {
                action: ConfigurationPackageAction::Imported,
                external_id: "package".into(),
                revision: 1,
                manifest_sha256: "ab".repeat(32),
                design_digests: vec![],
            },
            content_hash: "cd".repeat(32),
        },
        user(),
        name(),
    )
    .await
    .unwrap();
    log.report_generated(report("ab"), user(), name())
        .await
        .unwrap();
    log.external_reconciliation(
        ExternalReconciliationKind::ChangesApplied,
        1,
        2,
        "in".into(),
        Some("out".into()),
        Some(vec![1, 2, 3]),
        user(),
        name(),
    )
    .await
    .unwrap();
    log.keycloak_event("UPDATE_PASSWORD".into(), "changed".into(), user(), name())
        .await
        .unwrap();
}

/// How many entries [`record_every_kind`] records.
const EVERY_KIND: usize = 23;

fn report(digest: &str) -> ReportGeneratedDetails {
    ReportGeneratedDetails {
        report_type: "ACTIVITY_LOGS".into(),
        document_id: None,
        report_manifest_sha256: digest.repeat(32),
        external_id: "package".into(),
        revision: 1,
        manifest_sha256: "cd".repeat(32),
    }
}

fn key_text(key: &VerificationKey) -> String {
    key.to_b64_string().unwrap()
}

#[test]
fn every_entry_of_an_admins_action_can_be_stored_after_it_commits() {
    run(async {
        let mut client = client().await;
        let tenant = new_tenant(&client).await;
        let event = Uuid::new_v4();
        let board = SigningKey::generate().unwrap();

        let tx = client.transaction().await.unwrap();
        record_every_kind(&admin_log(&tx, &tenant, &event.to_string()).await).await;
        tx.commit().await.unwrap();

        let tx = client.transaction().await.unwrap();
        let entries = recorded_entries(&tx, event, &board).await;
        assert_eq!(entries.len(), EVERY_KIND);
        let system = VerificationKey::from_sk(&board).unwrap();
        let admin = key_text(&entries[0].sender.pk);
        assert_ne!(admin, key_text(&system));
        for entry in &entries {
            entry.verify(&system).unwrap();
            assert_eq!(key_text(&entry.sender.pk), admin);
            assert_eq!(entry.statement.head.event.0, event.to_string());
        }

        // Each carries the announcement of that key, signed for the tenant's log.
        let log = ensure_tenant_log(&tx, &tenant).await.unwrap();
        let announcements: Vec<Option<Vec<u8>>> = tx
            .query(
                "SELECT announcement FROM sequent_backend.electoral_log_outbox
                  WHERE election_event_id = $1",
                &[&event],
            )
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.get(0))
            .collect();
        assert_eq!(announcements.len(), EVERY_KIND);
        for announcement in announcements {
            let message = Message::record_deserialize(&announcement.unwrap()).unwrap();
            message.verify(&log.system_public_key).unwrap();
            assert_eq!(message.user_id.as_deref(), Some(ADMIN_ID));
        }
        tx.rollback().await.unwrap();
    });
}

#[test]
fn the_systems_entries_need_no_announcement() {
    run(async {
        let mut client = client().await;
        let tenant = new_tenant(&client).await;
        let event = Uuid::new_v4();
        let board = SigningKey::generate().unwrap();

        let tx = client.transaction().await.unwrap();
        let log = ActionLog::for_the_system(&tx, &tenant, &event.to_string())
            .await
            .unwrap();
        record_every_kind(&log).await;
        let entries = recorded_entries(&tx, event, &board).await;
        assert_eq!(entries.len(), EVERY_KIND);
        let system = VerificationKey::from_sk(&board).unwrap();
        for entry in &entries {
            entry.verify(&system).unwrap();
            assert_eq!(key_text(&entry.sender.pk), key_text(&system));
        }
        let announced: i64 = tx
            .query_one(
                "SELECT count(announcement) FROM sequent_backend.electoral_log_outbox
                  WHERE election_event_id = $1",
                &[&event],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(announced, 0);
        tx.rollback().await.unwrap();
    });
}

#[test]
fn an_action_that_is_rolled_back_leaves_no_entry() {
    run(async {
        let mut client = client().await;
        let tenant = new_tenant(&client).await;
        let event = Uuid::new_v4();
        let board = SigningKey::generate().unwrap();

        let tx = client.transaction().await.unwrap();
        admin_log(&tx, &tenant, &event.to_string())
            .await
            .tally_open(None, None, None)
            .await
            .unwrap();
        assert_eq!(recorded_entries(&tx, event, &board).await.len(), 1);
        tx.rollback().await.unwrap();

        let tx = client.transaction().await.unwrap();
        assert!(recorded_entries(&tx, event, &board).await.is_empty());
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_once_only_entry_recorded_again_adds_nothing() {
    run(async {
        let mut client = client().await;
        let tenant = new_tenant(&client).await;
        let event = Uuid::new_v4();
        let board = SigningKey::generate().unwrap();

        for _ in 0..2 {
            let tx = client.transaction().await.unwrap();
            let log = ActionLog::for_the_system(&tx, &tenant, &event.to_string())
                .await
                .unwrap();
            log.report_generated(report("ab"), None, None)
                .await
                .unwrap();
            tx.commit().await.unwrap();
        }
        let tx = client.transaction().await.unwrap();
        assert_eq!(recorded_entries(&tx, event, &board).await.len(), 1);
        let log = ActionLog::for_the_system(&tx, &tenant, &event.to_string())
            .await
            .unwrap();
        log.report_generated(report("ef"), None, None)
            .await
            .unwrap();
        assert_eq!(recorded_entries(&tx, event, &board).await.len(), 2);
        tx.rollback().await.unwrap();
    });
}
