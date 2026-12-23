// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Actual readiness snapshots over migrated Hasura rows, an isolated Keycloak
//! census and an event's signed audit board. Missing approved configuration and
//! publication must refuse readiness without appending a success statement.

#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/member_keys.rs"]
mod member_keys;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/signing.rs"]
mod signing;
#[path = "support/signing_actions.rs"]
mod signing_actions;

use chrono::{Duration, Utc};
use deadpool_postgres::Transaction;
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::{AuditLogEntry, AuditStatementKind, EventIdString};
use electoral_log::messages::statement::{StatementEventType, StatementLogType};
use electoral_log::ports::ElectoralLogStore;
use electoral_log::{ElectoralLogMessage, LogEntry, LogQuery};
use event_database::{run, EventDatabase};
use sequent_core::election_config::companion::{
    companion_events, CompanionEventsPolicy, CompanionRole,
};
use sequent_core::election_config::design::{
    ballot_design_digests_with_algorithm, BallotDesign, DesignDigestAlgorithm, DesignKeys,
};
use sequent_core::election_config::manifest::{
    ConfigurationRevision, Content, Manifest, ManifestFormat, Produced,
};
use sequent_core::election_config::package_verify::{
    CertificateIdentity, VerificationScheme, VerifiedPackage,
};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::types::voter_import::VotersImportedEvidence;
use serde_json::json;
use uuid::Uuid;
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::{RecordDeserialize, RecordSerialize};
use windmill::domain::readiness::{CheckKind, ElectionActivity, FindingCode, ReadinessReport};
use windmill::postgres::configuration_packages::{companion_role_of_event, record_import};
use windmill::postgres::voter_import::{complete_import_task, record_voter_import};
use windmill::services::audit_log::AuditActor;
use windmill::services::electoral_log_board::{
    create_protocol_manager_keys, get_board_signing_key,
};
use windmill::services::import::configuration_package::PackageMember;
use windmill::services::readiness::{snapshot, verify};

fn signed_receipt(event: &str, receipt: &VotersImportedEvidence, key: &SigningKey) -> LogEntry {
    receipt_with_counts_key(event, receipt, key, "counts_by_area")
}

fn receipt_with_counts_key(
    event: &str,
    receipt: &VotersImportedEvidence,
    key: &SigningKey,
    counts_key: &str,
) -> LogEntry {
    let mut details = serde_json::to_value(receipt).unwrap();
    let object = details.as_object_mut().unwrap();
    let counts = object
        .remove("counts_by_area")
        .or_else(|| object.remove("counts_by_post"))
        .unwrap();
    object.insert(counts_key.into(), counts);
    details["actor"] = json!({"user_id":"admin-id", "username":"ada", "role":null});
    let message = Message::audit_message(
        EventIdString(event.into()),
        AuditLogEntry {
            kind: AuditStatementKind::VotersImported,
            event_type: StatementEventType::USER,
            log_type: StatementLogType::INFO,
            description: "Imported 2 voters".into(),
            details_json: details.to_string(),
            entry_id: receipt.import_id.clone(),
        },
        1_792_000_000,
        &SigningData::new(key.clone(), "ada", key.clone()),
        Some("admin-id".into()),
        Some("ada".into()),
        None,
        None,
    )
    .unwrap();
    LogEntry {
        delivery_id: format!("audit:{}", receipt.import_id),
        message: ElectoralLogMessage::try_from(&message).unwrap(),
    }
}

#[derive(Clone, Copy)]
struct FixtureIds {
    tenant: Uuid,
    event: Uuid,
    election: Uuid,
    area: Uuid,
}

/// Generate the actual published ballot through the same producer as Windmill.
/// Configuration admission/certificate validation has its own package tests;
/// this fixture persists the metadata that a successful admission supplies.
async fn published_content(tx: &Transaction<'_>, ids: FixtureIds) -> Content {
    published_content_with_algorithm(tx, ids, DesignDigestAlgorithm::V1, |_| {})
        .await
        .0
}

async fn published_content_with_algorithm(
    tx: &Transaction<'_>,
    ids: FixtureIds,
    algorithm: DesignDigestAlgorithm,
    change_published_style: impl FnOnce(&mut sequent_core::ballot::BallotStyle),
) -> (Content, Uuid) {
    content_with_algorithm(tx, ids, algorithm, change_published_style, true).await
}

/// [`published_content_with_algorithm`], with the publication generated but
/// left unpublished when `published` is false.
async fn content_with_algorithm(
    tx: &Transaction<'_>,
    ids: FixtureIds,
    algorithm: DesignDigestAlgorithm,
    change_published_style: impl FnOnce(&mut sequent_core::ballot::BallotStyle),
    published: bool,
) -> (Content, Uuid) {
    let (tenant, event) = (ids.tenant.to_string(), ids.event.to_string());
    tx.execute(
        "UPDATE sequent_backend.election_event SET presentation = $2 WHERE id = $1",
        &[
            &ids.event,
            &json!({
                "ballot_box_seal_policy":"seal-at-close", "file_integrity_policy":"REQUIRED_SHA256"
            }),
        ],
    )
    .await
    .unwrap();
    tx.execute("UPDATE sequent_backend.election SET external_id = COALESCE(external_id, 'approved-election'), presentation = $2, voting_channels = $3 WHERE id = $1", &[&ids.election, &json!({"i18n":{"en":{"name":"General election"}}}), &json!({"online":true})]).await.unwrap();
    let contest = Uuid::new_v4();
    tx.execute("INSERT INTO sequent_backend.contest (id, tenant_id, election_event_id, election_id, external_id, min_votes, max_votes, winning_candidates_num, is_encrypted, counting_algorithm, presentation) VALUES ($1, $2, $3, $4, 'president', 0, 1, 1, true, 'plurality-at-large', $5)", &[&contest, &ids.tenant, &ids.event, &ids.election, &json!({"i18n":{"en":{"name":"President"}}})]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.candidate (id, tenant_id, election_event_id, contest_id, external_id, presentation) VALUES ($1, $2, $3, $4, 'alice', $5)", &[&Uuid::new_v4(), &ids.tenant, &ids.event, &contest, &json!({"i18n":{"en":{"name":"Alice"}}})]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.area_contest (id, tenant_id, election_event_id, area_id, contest_id) VALUES ($1, $2, $3, $4, $5)", &[&Uuid::new_v4(), &ids.tenant, &ids.event, &ids.area, &contest]).await.unwrap();
    let areas = windmill::postgres::area::get_event_areas(tx, &tenant, &event)
        .await
        .unwrap();
    let elections = windmill::postgres::election::get_elections(tx, &tenant, &event)
        .await
        .unwrap();
    let event_row =
        windmill::postgres::election_event::get_election_event_by_id(tx, &tenant, &event)
            .await
            .unwrap();
    let contests = windmill::postgres::contest::export_contests(tx, &tenant, &event)
        .await
        .unwrap();
    let candidates = windmill::postgres::candidate::export_candidates(tx, &tenant, &event)
        .await
        .unwrap();
    let keys = DesignKeys::of_entities(&areas, &elections, &contests, &candidates).unwrap();
    let mut style = sequent_core::ballot_style::create_ballot_style(
        Uuid::new_v4().to_string(),
        areas
            .iter()
            .find(|area| area.id == ids.area.to_string())
            .unwrap()
            .clone(),
        event_row,
        elections
            .iter()
            .find(|election| election.id == ids.election.to_string())
            .unwrap()
            .clone(),
        contests.clone(),
        &contests,
        candidates,
        Default::default(),
        None,
        Some("ajR/I9RqyOwbpsVRucSNOgXVLCvLpfQxCgPoXGQ2RF4".into()),
    )
    .unwrap();
    let designs =
        ballot_design_digests_with_algorithm(std::slice::from_ref(&style), &keys, algorithm)
            .unwrap()
            .into_iter()
            .map(|design| BallotDesign {
                area: design.area,
                election: design.election,
                sha256: design.sha256,
                version: 1,
            })
            .collect();
    change_published_style(&mut style);
    let publication = Uuid::new_v4();
    tx.execute("INSERT INTO sequent_backend.ballot_publication (id, tenant_id, election_event_id, election_id) VALUES ($1, $2, $3, $4)", &[&publication, &ids.tenant, &ids.event, &ids.election]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml) VALUES ($1, $2, $3, $4, $5, $6, $7)", &[&Uuid::parse_str(&style.id).unwrap(), &ids.tenant, &ids.event, &ids.election, &ids.area, &publication, &serde_json::to_string(&style).unwrap()]).await.unwrap();
    // Complete through the production server helper: it supplies the trusted
    // transaction mark required by the publication authority guard.
    windmill::postgres::ballot_publication::update_ballot_publication(
        tx,
        &tenant,
        &event,
        &publication.to_string(),
        true,
        published.then(chrono::Local::now),
    )
    .await
    .unwrap()
    .expect("Publication completed");
    (
        Content {
            files: vec![],
            ballot_design_digest_algorithm: algorithm,
            ballot_designs: designs,
            reports: vec![],
            companion_events: Vec::new(),
        },
        publication,
    )
}

async fn imported_manifest(tx: &Transaction<'_>, ids: FixtureIds, revision: u64, content: Content) {
    let manifest = Manifest {
        format: ManifestFormat::V1,
        configuration: ConfigurationRevision {
            external_id: "approved-2028".into(),
            name: "Approved configuration".into(),
            revision,
            previous: None,
        },
        content_sha256: content.sha256().unwrap(),
        content,
        approvals: vec![],
        produced: Produced {
            at: "2026-10-14T10:00:00Z".into(),
            custodian: "Fixture custodian".into(),
            key_label: "fixture".into(),
            producer: Default::default(),
        },
        revocation_lists: vec![],
        signing: None,
    };
    let approvers = json!([{"subject":"CN=Fixture approver", "issuer":"CN=Fixture CA", "serial":"01", "fingerprint_sha256":"11".repeat(32)}]);
    let hash = sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
    tx.execute("INSERT INTO sequent_backend.configuration_package (tenant_id, election_event_id, external_id, revision, manifest_sha256, manifest, signer_subject, signer_serial, signer_fingerprint, approvers) VALUES ($1, $2, 'approved-2028', $3, $4, $5, 'CN=Fixture signer', '02', $6, $7)", &[&ids.tenant, &ids.event, &i64::try_from(revision).unwrap(), &hash, &serde_json::to_value(&manifest).unwrap(), &"22".repeat(32), &approvers]).await.unwrap();
}

/// One package that creates both events, recorded as the importer records
/// it: the same signed manifest, declaring its final test, under the
/// configuration's external id for the official event and under the final
/// test's own for the other.
async fn paired_import(
    tx: &Transaction<'_>,
    official: FixtureIds,
    final_test: FixtureIds,
    revision: u64,
    mut content: Content,
) -> String {
    content.companion_events = companion_events(CompanionEventsPolicy::FinalTest, "approved-2028");
    let manifest = Manifest {
        format: ManifestFormat::V1,
        configuration: ConfigurationRevision {
            external_id: "approved-2028".into(),
            name: "Approved configuration".into(),
            revision,
            previous: None,
        },
        content_sha256: content.sha256().unwrap(),
        content,
        approvals: vec![],
        produced: Produced {
            at: "2026-10-14T10:00:00Z".into(),
            custodian: "Fixture custodian".into(),
            key_label: "fixture".into(),
            producer: Default::default(),
        },
        revocation_lists: vec![],
        signing: None,
    };
    let identity = |subject: &str, serial: &str, byte: &str| CertificateIdentity {
        subject: subject.into(),
        issuer: "CN=Fixture CA".into(),
        serial: serial.into(),
        fingerprint_sha256: byte.repeat(32),
        spki_sha256: byte.repeat(32),
    };
    let manifest_sha256 =
        sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
    let package = VerifiedPackage {
        scheme: VerificationScheme::Certificate,
        manifest,
        manifest_sha256: manifest_sha256.clone(),
        signer: identity("CN=Fixture signer", "02", "22"),
        approvers: vec![identity("CN=Fixture approver", "01", "11")],
        members: vec![],
        signer_id: None,
        approver_ids: vec![],
    };
    for (ids, member) in [
        (official, PackageMember::Official),
        (
            final_test,
            PackageMember::Companion(CompanionRole::FinalTest),
        ),
    ] {
        let chain_key = member.chain_key(&package.manifest).unwrap();
        record_import(
            tx,
            &ids.tenant.to_string(),
            &ids.event.to_string(),
            &package,
            &chain_key,
        )
        .await
        .unwrap();
    }
    manifest_sha256
}

/// Store a genuine native signed seal, its immutable event-store guard and the
/// Hasura work-list completion just as the successful sealer does.
async fn seal_tested_box(
    tx: &Transaction<'_>,
    ids: FixtureIds,
    db: &EventDatabase,
    key: &SigningKey,
) {
    use electoral_log::adapters::ballot_box_seal::{
        insert_seal, BallotBoxId, NewSeal, SealOutcome,
    };
    use windmill::postgres::ballot_box_seal::{
        insert_pending, list_for_elections, mark_sealed, ClosedBy, NewPendingSeal, SealLogRecord,
        SealedFields,
    };
    let closed = Utc::now() - Duration::hours(1);
    insert_pending(
        tx,
        &[NewPendingSeal {
            tenant_id: ids.tenant,
            election_event_id: ids.event,
            election_id: ids.election,
            area_id: ids.area,
            closed_at: closed,
            grace_deadline: closed,
            close_request_id: None,
            closed_by: ClosedBy::User {
                username: Some("ada".into()),
            },
        }],
    )
    .await
    .unwrap();
    let built = electoral_log::seal::build(electoral_log::seal::BallotBoxSealManifest {
        format: electoral_log::seal::SEAL_FORMAT_V2.into(),
        tenant_id: ids.tenant.to_string(),
        election_event_id: ids.event.to_string(),
        election_id: ids.election.to_string(),
        area_id: ids.area.to_string(),
        closed_at: closed.timestamp() as u64,
        grace_deadline: closed.timestamp() as u64,
        sealed_at: Utc::now().timestamp() as u64,
        close_request_id: None,
        eligible_voters: 2,
        entries: vec![],
    })
    .unwrap();
    let message = Message::ballot_box_sealed_message(
        &built.manifest,
        built.hash,
        "General election",
        "Area A",
        &SigningData::new(key.clone(), "ada", key.clone()),
    )
    .unwrap();
    let signed = message.record_serialize().unwrap();
    let entry = LogEntry {
        delivery_id: format!(
            "ballot-box-seal:{}:{}:{}",
            ids.event, ids.election, ids.area
        ),
        message: ElectoralLogMessage::try_from(&message).unwrap(),
    };
    let mut board_client = db.store.client().await.unwrap();
    let board_tx = board_client.transaction().await.unwrap();
    let stored = electoral_log::adapters::postgres::append_in(&board_tx, &db.board, &[entry])
        .await
        .unwrap();
    let outcome = SealOutcome::Sealed {
        seal_hash: built.hash.to_vec(),
        manifest: built.bytes.clone(),
        ballots_in_box: 0,
        ballots_counted: 0,
    };
    assert!(insert_seal(
        &board_tx,
        &NewSeal {
            ballot_box: BallotBoxId {
                election_event_id: &ids.event.to_string(),
                election_id: &ids.election.to_string(),
                area_id: &ids.area.to_string()
            },
            outcome: &outcome,
            signed_message: &signed,
            record: &stored[0]
        }
    )
    .await
    .unwrap());
    board_tx.commit().await.unwrap();
    let seals = list_for_elections(tx, &ids.tenant, &ids.event, &[ids.election])
        .await
        .unwrap();
    mark_sealed(
        tx,
        &seals[0].id,
        &SealedFields {
            sealed_at: Utc::now(),
            ballots_in_box: 0,
            ballots_counted: 0,
            seal_hash: hex::encode(built.hash),
            manifest: built.bytes,
            signed_message: signed,
            log_record: SealLogRecord::from(&stored[0]),
        },
    )
    .await
    .unwrap();
}

/// The codes of the tested event's close and seal findings for `election`.
fn tested_findings(report: &ReadinessReport, election: Uuid) -> Vec<FindingCode> {
    report
        .checks
        .iter()
        .filter(|check| check.kind == CheckKind::TestedFinished)
        .flat_map(|check| &check.findings)
        .filter(|finding| finding.election_id == Some(election.to_string()))
        .map(|finding| finding.code)
        .collect()
}

async fn assert_signed_report(
    db: &EventDatabase,
    key: &SigningKey,
    report: &windmill::domain::readiness::ReadinessReport,
) {
    let delivered = db
        .store
        .delivered(
            &db.board,
            &format!("readiness:{}", report.log_entry_id.as_ref().unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    let message = Message::record_deserialize(&delivered.message.message).unwrap();
    message
        .verify(&VerificationKey::from_sk(key).unwrap())
        .unwrap();
    let electoral_log::messages::statement::StatementBody::Audit(entry) = message.statement.body
    else {
        panic!("Expected readiness audit");
    };
    assert_eq!(entry.kind, AuditStatementKind::ReadinessVerified);
    let details: serde_json::Value = serde_json::from_str(&entry.details_json).unwrap();
    assert_eq!(details["report"], serde_json::to_value(report).unwrap());
    assert_eq!(details["actor"]["user_id"], "admin-id");
    // The operator ran it: a USER entry under their identity, still signed.
    assert_eq!(
        message.statement.head.event_type,
        electoral_log::messages::statement::StatementEventType::USER
    );
    assert_eq!(
        entry.event_type,
        electoral_log::messages::statement::StatementEventType::USER
    );
    assert_eq!(message.user_id.as_deref(), Some("admin-id"));
}

#[test]
fn real_snapshot_requires_delivered_valid_receipt_and_current_full_census_without_writing_a_pass() {
    run(async {
        std::env::set_var("MASTER_SECRET", "5a".repeat(32));
        let pool = schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let database_name: String = client
            .query_one("SELECT current_database()", &[])
            .await
            .unwrap()
            .get(0);
        // This binary owns its entire migrated fixture database. The production
        // Keycloak pool reads committed census rows through another connection.
        std::env::set_var("KEYCLOAK_DB__DBNAME", database_name);
        client.batch_execute("CREATE TABLE realm (id text PRIMARY KEY, name text UNIQUE);
            CREATE TABLE user_entity (id text PRIMARY KEY, realm_id text, service_account_client_link text);
            CREATE TABLE user_attribute (user_id text, name text, value text);").await.unwrap();
        let tenant = Uuid::new_v4();
        let event = Uuid::new_v4();
        let election = Uuid::new_v4();
        let area = Uuid::new_v4();
        let task = Uuid::new_v4();
        let realm = get_event_realm(&tenant.to_string(), &event.to_string());
        client
            .execute("INSERT INTO realm VALUES ('realm', $1)", &[&realm])
            .await
            .unwrap();
        client
            .batch_execute(
                "INSERT INTO user_entity VALUES ('ada', 'realm', NULL), ('bob', 'realm', NULL)",
            )
            .await
            .unwrap();
        for voter in ["ada", "bob"] {
            client
                .execute(
                    "INSERT INTO user_attribute VALUES ($1, $2, $3)",
                    &[&voter, &AREA_ID_ATTR_NAME, &area.to_string()],
                )
                .await
                .unwrap();
        }
        let db = EventDatabase::create(tenant, event).await;
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("snapshot-{tenant}")],
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status, bulletin_board_reference) VALUES ($1, $2, 'RSA256', '{}'::jsonb, $3)", &[&event, &tenant, &json!({"id": 1, "database_name": db.board, "is_archived": false})]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status) VALUES ($1, $2, $3, '{}'::jsonb)", &[&election, &tenant, &event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Area A')", &[&area, &tenant, &event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.tasks_execution (id, tenant_id, election_event_id, name, type, execution_status, executed_by_user) VALUES ($1, $2, $3, 'Import voters', 'IMPORT_USERS', 'IN_PROGRESS', 'ada')", &[&task, &tenant, &event]).await.unwrap();
        let tenant_id = tenant.to_string();
        let event_id = event.to_string();
        create_protocol_manager_keys(&tx, &tenant_id, &event_id, &db.board)
            .await
            .unwrap();
        let key = get_board_signing_key(&tx, &tenant_id, Some(&event_id), &db.board)
            .await
            .unwrap();
        let actor = AuditActor {
            user_id: Some("admin-id".into()),
            username: Some("ada".into()),
            role: None,
        };
        let receipt = record_voter_import(
            &tx,
            &tenant_id,
            &event_id,
            &task.to_string(),
            Some(&actor),
            VotersImportedEvidence {
                import_id: String::new(),
                document_id: "document".into(),
                file_name: "certified.csv".into(),
                sha256: "ab".repeat(32),
                declared_sha256: Some("ab".repeat(32)),
                counts_by_area: [("Area A".into(), 2)].into(),
                imported_at: "2026-10-14T10:00:00Z".into(),
            },
        )
        .await
        .unwrap();
        // Retained outbox rows written before the neutral rename also remain readable.
        tx.execute(
            "UPDATE sequent_backend.audit_log_outbox SET details = (details - 'counts_by_area') || jsonb_build_object('counts_by_post', details->'counts_by_area') WHERE id = $1",
            &[&Uuid::parse_str(&receipt.import_id).unwrap()],
        ).await.unwrap();
        complete_import_task(&tx, &tenant_id, &task.to_string())
            .await
            .unwrap();
        assert!(
            !snapshot(&tx, &tenant_id, &event_id)
                .await
                .unwrap()
                .voter_log_delivered
        );
        let legacy_signed = receipt_with_counts_key(&event_id, &receipt, &key, "counts_by_post");
        let original_signed_bytes = legacy_signed.message.message.clone();
        db.store
            .append(&db.board, &mut [legacy_signed].into_iter().map(Ok))
            .await
            .unwrap();
        let state = snapshot(&tx, &tenant_id, &event_id).await.unwrap();
        assert!(state.voter_log_delivered);
        assert_eq!(state.voters, Some(receipt.clone()));
        let retained = db
            .store
            .delivered(&db.board, &format!("audit:{}", receipt.import_id))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retained.message.message, original_signed_bytes);
        let legacy_message = Message::record_deserialize(&retained.message.message).unwrap();
        legacy_message
            .verify(&VerificationKey::from_sk(&key).unwrap())
            .unwrap();
        let electoral_log::messages::statement::StatementBody::Audit(legacy_entry) =
            legacy_message.statement.body
        else {
            panic!("Expected import receipt");
        };
        let original_details: serde_json::Value =
            serde_json::from_str(&legacy_entry.details_json).unwrap();
        assert!(original_details.get("counts_by_post").is_some());
        assert!(original_details.get("counts_by_area").is_none());
        assert_eq!(state.ballot_count, 0);
        assert_eq!(state.elections.len(), 1);
        assert!(state.configuration.is_none());
        assert!(state.publication.is_none());
        let before = db
            .store
            .count(&db.board, &LogQuery::default())
            .await
            .unwrap();
        let report = verify(&tx, &tenant_id, &event_id, &event_id, &actor)
            .await
            .unwrap();
        assert!(!report.passed);
        assert!(report
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Configuration && !check.passed));
        assert!(report
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::TestedFinished && !check.passed));
        assert_eq!(
            db.store
                .count(&db.board, &LogQuery::default())
                .await
                .unwrap(),
            before
        );
        // A later additive census change invalidates the formerly matching
        // signed file even though no new receipt has reached the log.
        let keycloak = windmill::services::database::get_keycloak_pool().await;
        let census = keycloak.get().await.unwrap();
        census
            .batch_execute("INSERT INTO user_entity VALUES ('delta', 'realm', NULL)")
            .await
            .unwrap();
        census
            .execute(
                "INSERT INTO user_attribute VALUES ('delta', $1, $2)",
                &[&AREA_ID_ATTR_NAME, &area.to_string()],
            )
            .await
            .unwrap();
        let changed = snapshot(&tx, &tenant_id, &event_id).await.unwrap();
        assert!(changed.voter_log_delivered);
        assert_eq!(changed.current_voter_counts, [("Area A".into(), 3)].into());
        let stale_report = verify(&tx, &tenant_id, &event_id, &event_id, &actor)
            .await
            .unwrap();
        assert!(stale_report
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::CertifiedVoters && !check.passed));
        assert_eq!(
            db.store
                .count(&db.board, &LogQuery::default())
                .await
                .unwrap(),
            before
        );
        census.batch_execute("DELETE FROM user_attribute WHERE user_id = 'delta'; DELETE FROM user_entity WHERE id = 'delta'").await.unwrap();
        // Upgrade the same real official snapshot into a complete approved
        // pair, using distinct runtime IDs and different package revisions.
        let tested_event = Uuid::new_v4();
        let tested_election = Uuid::new_v4();
        let tested_area = Uuid::new_v4();
        let tested_task = Uuid::new_v4();
        let tested_db = EventDatabase::create(tenant, tested_event).await;
        let closed_status = json!({"voting_status":"CLOSED", "voting_period_dates":{
            "first_started_at":"2026-10-13T09:00:00Z", "last_stopped_at":"2026-10-13T10:00:00Z"
        }});
        tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status, bulletin_board_reference, presentation) VALUES ($1, $2, 'RSA256', $3, $4, $5)", &[&tested_event, &tenant, &json!({}), &json!({"id":1,"database_name":tested_db.board,"is_archived":false}), &json!({"ballot_box_seal_policy":"seal-at-close", "file_integrity_policy":"REQUIRED_SHA256"})]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status) VALUES ($1, $2, $3, $4)", &[&tested_election, &tenant, &tested_event, &json!({})]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Area A')", &[&tested_area, &tenant, &tested_event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.tasks_execution (id, tenant_id, election_event_id, name, type, execution_status, executed_by_user) VALUES ($1, $2, $3, 'Import voters', 'IMPORT_USERS', 'IN_PROGRESS', 'ada')", &[&tested_task, &tenant, &tested_event]).await.unwrap();
        let tested_realm = get_event_realm(&tenant_id, &tested_event.to_string());
        census
            .execute(
                "INSERT INTO realm VALUES ($1, $2)",
                &[&tested_event.to_string(), &tested_realm],
            )
            .await
            .unwrap();
        for name in ["tested-ada", "tested-bob"] {
            census
                .execute(
                    "INSERT INTO user_entity VALUES ($1, $2, NULL)",
                    &[&name, &tested_event.to_string()],
                )
                .await
                .unwrap();
            census
                .execute(
                    "INSERT INTO user_attribute VALUES ($1, $2, $3)",
                    &[&name, &AREA_ID_ATTR_NAME, &tested_area.to_string()],
                )
                .await
                .unwrap();
        }
        create_protocol_manager_keys(&tx, &tenant_id, &tested_event.to_string(), &tested_db.board)
            .await
            .unwrap();
        let tested_key = get_board_signing_key(
            &tx,
            &tenant_id,
            Some(&tested_event.to_string()),
            &tested_db.board,
        )
        .await
        .unwrap();
        let tested_receipt = record_voter_import(
            &tx,
            &tenant_id,
            &tested_event.to_string(),
            &tested_task.to_string(),
            Some(&actor),
            receipt.clone(),
        )
        .await
        .unwrap();
        complete_import_task(&tx, &tenant_id, &tested_task.to_string())
            .await
            .unwrap();
        tested_db
            .store
            .append(
                &tested_db.board,
                &mut [signed_receipt(
                    &tested_event.to_string(),
                    &tested_receipt,
                    &tested_key,
                )]
                .into_iter()
                .map(Ok),
            )
            .await
            .unwrap();
        let official_ids = FixtureIds {
            tenant,
            event,
            election,
            area,
        };
        let tested_ids = FixtureIds {
            tenant,
            event: tested_event,
            election: tested_election,
            area: tested_area,
        };
        let official_content = published_content(&tx, official_ids).await;
        let tested_content = published_content(&tx, tested_ids).await;
        assert_eq!(
            official_content, tested_content,
            "Equivalent generated designs must survive ID renumbering"
        );
        imported_manifest(&tx, official_ids, 8, official_content.clone()).await;
        imported_manifest(&tx, tested_ids, 9, tested_content).await;
        tx.execute(
            "UPDATE sequent_backend.election_event SET status = $2 WHERE id = $1",
            &[&tested_event, &closed_status],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE sequent_backend.election SET status = $2 WHERE id = $1",
            &[&tested_election, &closed_status],
        )
        .await
        .unwrap();
        seal_tested_box(&tx, tested_ids, &tested_db, &tested_key).await;
        windmill::services::readiness::lock_events(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
        )
        .await
        .unwrap();
        let passed = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(passed.passed, "{:#?}", passed.checks);
        assert_eq!(
            passed.evidence.official.current_voter_counts,
            [("Area A".into(), 2)].into()
        );
        assert_eq!(passed.evidence.tested.expected_boxes.len(), 1);
        assert_eq!(
            passed.evidence.tested.expected_boxes,
            passed.evidence.tested.sealed_boxes
        );
        assert_signed_report(&db, &key, &passed).await;

        // The same pair as one package creates it: both events read one signed
        // configuration, and the strict check passes on the same evidence.
        tx.batch_execute("SAVEPOINT paired_package").await.unwrap();
        let paired_manifest =
            paired_import(&tx, official_ids, tested_ids, 10, official_content.clone()).await;
        let paired = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(paired.passed, "{:#?}", paired.checks);
        for configuration in [
            paired.evidence.official.configuration.as_ref().unwrap(),
            paired.evidence.tested.configuration.as_ref().unwrap(),
        ] {
            assert_eq!(configuration.external_id, "approved-2028");
            assert_eq!(configuration.revision, 10);
            assert_eq!(configuration.manifest_sha256, paired_manifest);
        }
        assert_signed_report(&db, &key, &paired).await;
        assert_eq!(
            companion_role_of_event(&tx, &tenant_id, &tested_event.to_string())
                .await
                .unwrap(),
            Some(CompanionRole::FinalTest)
        );
        assert_eq!(
            companion_role_of_event(&tx, &tenant_id, &event_id)
                .await
                .unwrap(),
            None
        );
        // Nothing is relaxed for the pair: a final test whose registry no
        // longer matches its certified voter file is refused like any other.
        census
            .execute(
                "INSERT INTO user_entity VALUES ('tested-extra', $1, NULL)",
                &[&tested_event.to_string()],
            )
            .await
            .unwrap();
        census
            .execute(
                "INSERT INTO user_attribute VALUES ('tested-extra', $1, $2)",
                &[&AREA_ID_ATTR_NAME, &tested_area.to_string()],
            )
            .await
            .unwrap();
        let changed = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        census
            .batch_execute(
                "DELETE FROM user_attribute WHERE user_id = 'tested-extra'; \
                 DELETE FROM user_entity WHERE id = 'tested-extra'",
            )
            .await
            .unwrap();
        assert!(!changed.passed);
        assert!(changed
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::CertifiedVoters && !check.passed));
        // Nor is the signed content: a final test recorded from another
        // approved content is refused.
        tx.execute(
            "UPDATE sequent_backend.configuration_package SET manifest = jsonb_set(manifest, '{content_sha256}', to_jsonb($2::text)) WHERE election_event_id = $1 AND revision = 10",
            &[&tested_event, &"ab".repeat(32)],
        )
        .await
        .unwrap();
        let tampered = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(!tampered.passed);
        assert!(tampered
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::Configuration && !check.passed));
        tx.batch_execute("ROLLBACK TO SAVEPOINT paired_package")
            .await
            .unwrap();

        // Real readiness entrypoint: the official event can be ready before
        // publishing anything, and the separately tested event still must
        // prove its own active publication and seals.
        tx.batch_execute("SAVEPOINT official_unpublished")
            .await
            .unwrap();
        tx.execute(
            "UPDATE sequent_backend.ballot_publication SET deleted_at=clock_timestamp() WHERE tenant_id=$1 AND election_event_id=$2 AND published_at IS NOT NULL",
            &[&tenant, &event],
        ).await.unwrap();
        let unpublished = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        tx.batch_execute("ROLLBACK TO SAVEPOINT official_unpublished")
            .await
            .unwrap();
        assert!(unpublished.passed, "{:#?}", unpublished.checks);
        assert_eq!(unpublished.checks.len(), 4);
        assert!(unpublished.evidence.official.publication.is_none());
        assert!(unpublished.evidence.tested.publication.is_some());
        assert_signed_report(&db, &key, &unpublished).await;

        // Per-election publications remain supported: neither individual
        // publication contains every design, but together they cover both.
        tx.batch_execute("SAVEPOINT split_publications")
            .await
            .unwrap();
        for ids in [official_ids, tested_ids] {
            let second = FixtureIds {
                election: Uuid::new_v4(),
                ..ids
            };
            tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, external_id, status) VALUES ($1, $2, $3, 'second-election', '{}'::jsonb)", &[&second.election, &tenant, &ids.event]).await.unwrap();
            let additional = published_content(&tx, second).await;
            let row = tx.query_one("SELECT manifest FROM sequent_backend.configuration_package WHERE election_event_id = $1", &[&ids.event]).await.unwrap();
            let mut manifest: Manifest = serde_json::from_value(row.get(0)).unwrap();
            manifest
                .content
                .ballot_designs
                .extend(additional.ballot_designs);
            manifest.content_sha256 = manifest.content.sha256().unwrap();
            let hash =
                sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
            tx.execute("UPDATE sequent_backend.configuration_package SET manifest = $2, manifest_sha256 = $3 WHERE election_event_id = $1", &[&ids.event, &serde_json::to_value(manifest).unwrap(), &hash]).await.unwrap();
            if ids.event == tested_event {
                tx.execute(
                    "UPDATE sequent_backend.election SET status = $2 WHERE id = $1",
                    &[&second.election, &closed_status],
                )
                .await
                .unwrap();
                seal_tested_box(&tx, second, &tested_db, &tested_key).await;
            }
        }
        let split = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(
            split.passed,
            "Separate published elections must compose: {:#?}",
            split.checks
        );
        // The official scope never inspects publications; only the tested
        // event's own publications and seals are evidence.
        assert!(split.evidence.official.publication.is_none());
        assert_eq!(
            split
                .evidence
                .tested
                .publication
                .as_ref()
                .unwrap()
                .publication_ids
                .len(),
            2
        );
        assert_eq!(split.evidence.tested.expected_boxes.len(), 2);
        assert_eq!(
            split.evidence.tested.expected_boxes,
            split.evidence.tested.sealed_boxes
        );
        // A retained publication may also contain retired styles after a
        // partial replacement. Even unreadable retired content is irrelevant
        // to the current published design set.
        for ids in [official_ids, tested_ids] {
            let publication: Uuid = tx.query_one("SELECT id FROM sequent_backend.ballot_publication WHERE election_event_id = $1 ORDER BY published_at ASC LIMIT 1", &[&ids.event]).await.unwrap().get(0);
            let second: Uuid = tx.query_one("SELECT id FROM sequent_backend.election WHERE election_event_id = $1 AND external_id = 'second-election'", &[&ids.event]).await.unwrap().get(0);
            tx.execute("INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml, deleted_at) VALUES ($1, $2, $3, $4, $5, $6, 'retired material', now())", &[&Uuid::new_v4(), &tenant, &ids.event, &second, &ids.area, &publication]).await.unwrap();
        }
        let retired = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(
            retired.passed,
            "Retired styles must not affect readiness: {:#?}",
            retired.checks
        );
        tx.batch_execute("ROLLBACK TO SAVEPOINT split_publications")
            .await
            .unwrap();

        // A second Post the test never opened needs no close and no seal,
        // published or not, and the signed designs of a Post never published
        // are not required. Once it opens it must close, and be sealed.
        tx.batch_execute("SAVEPOINT untouched_sibling")
            .await
            .unwrap();
        let sibling = FixtureIds {
            election: Uuid::new_v4(),
            ..tested_ids
        };
        let official_sibling = FixtureIds {
            election: Uuid::new_v4(),
            ..official_ids
        };
        // Published on the tested event, a generated draft on the official.
        for (ids, published) in [(official_sibling, false), (sibling, true)] {
            tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, external_id, status) VALUES ($1, $2, $3, 'sibling-election', '{}'::jsonb)", &[&ids.election, &tenant, &ids.event]).await.unwrap();
            let (additional, _) =
                content_with_algorithm(&tx, ids, DesignDigestAlgorithm::V1, |_| {}, published)
                    .await;
            let row = tx.query_one("SELECT manifest FROM sequent_backend.configuration_package WHERE election_event_id = $1", &[&ids.event]).await.unwrap();
            let mut manifest: Manifest = serde_json::from_value(row.get(0)).unwrap();
            manifest
                .content
                .ballot_designs
                .extend(additional.ballot_designs);
            manifest.content_sha256 = manifest.content.sha256().unwrap();
            let hash =
                sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
            tx.execute("UPDATE sequent_backend.configuration_package SET manifest = $2, manifest_sha256 = $3 WHERE election_event_id = $1", &[&ids.event, &serde_json::to_value(manifest).unwrap(), &hash]).await.unwrap();
        }
        let mut verdicts = Vec::new();
        // Each history is one the lifecycle guards permit. Closing directly
        // without starting is a terminal branch of its own, so it is isolated
        // and rolled back to the untouched state before the Post opens.
        for (isolated, status) in [
            // Never touched.
            (false, json!({})),
            // Closed directly without ever starting, as Seal at close allows.
            (
                true,
                json!({"voting_status":"CLOSED", "voting_period_dates":{
                    "first_stopped_at":"2026-10-13T10:00:00Z", "last_stopped_at":"2026-10-13T10:00:00Z"
                }}),
            ),
            // Opened and still open.
            (
                false,
                json!({"voting_status":"OPEN", "voting_period_dates":{
                    "first_started_at":"2026-10-13T09:00:00Z", "last_started_at":"2026-10-13T09:00:00Z"
                }}),
            ),
            // Opened and closed, its box not sealed yet.
            (false, closed_status.clone()),
        ] {
            if isolated {
                tx.batch_execute("SAVEPOINT closed_unstarted_sibling")
                    .await
                    .unwrap();
            }
            tx.execute(
                "UPDATE sequent_backend.election SET status = $2 WHERE id = $1",
                &[&sibling.election, &status],
            )
            .await
            .unwrap();
            let report = verify(
                &tx,
                &tenant_id,
                &event_id,
                &tested_event.to_string(),
                &actor,
            )
            .await
            .unwrap();
            verdicts.push(report);
            if isolated {
                tx.batch_execute("ROLLBACK TO SAVEPOINT closed_unstarted_sibling")
                    .await
                    .unwrap();
            }
        }
        seal_tested_box(&tx, sibling, &tested_db, &tested_key).await;
        let sealed = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        tx.batch_execute("ROLLBACK TO SAVEPOINT untouched_sibling")
            .await
            .unwrap();
        let [untouched, closed_unstarted, opened, unsealed] = &verdicts[..] else {
            panic!("Four verdicts");
        };
        for report in [untouched, closed_unstarted] {
            assert!(report.passed, "{:#?}", report.checks);
            assert_eq!(report.evidence.tested.expected_boxes.len(), 1);
            assert!(report.evidence.tested.elections.iter().any(|election| {
                election.election_id == sibling.election.to_string()
                    && election.activity == Some(ElectionActivity::Untouched)
            }));
        }
        assert!(!opened.passed);
        assert!(
            tested_findings(opened, sibling.election).contains(&FindingCode::ChannelsOpen),
            "{:#?}",
            opened.checks
        );
        assert!(!unsealed.passed);
        assert_eq!(
            tested_findings(unsealed, sibling.election),
            [FindingCode::BoxesUnsealed],
            "{:#?}",
            unsealed.checks
        );
        assert!(sealed.passed, "{:#?}", sealed.checks);
        assert_eq!(sealed.evidence.tested.expected_boxes.len(), 2);
        assert_eq!(
            sealed.evidence.tested.expected_boxes,
            sealed.evidence.tested.sealed_boxes
        );

        // A generated draft was never used for voting. It must not enlarge
        // the tested publication's required seal scope.
        tx.batch_execute("SAVEPOINT draft_publication")
            .await
            .unwrap();
        let draft_publication = Uuid::new_v4();
        let draft_area = Uuid::new_v4();
        tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Draft area')", &[&draft_area, &tenant, &tested_event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.ballot_publication (id, tenant_id, election_event_id, is_generated) VALUES ($1, $2, $3, true)", &[&draft_publication, &tenant, &tested_event]).await.unwrap();
        let eml: String = tx.query_one("SELECT ballot_eml FROM sequent_backend.ballot_style WHERE election_event_id = $1 LIMIT 1", &[&tested_event]).await.unwrap().get(0);
        let mut draft: serde_json::Value = serde_json::from_str(&eml).unwrap();
        let draft_style = Uuid::new_v4();
        draft["id"] = json!(draft_style);
        draft["area_id"] = json!(draft_area);
        tx.execute("INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml) VALUES ($1, $2, $3, $4, $5, $6, $7)", &[&draft_style, &tenant, &tested_event, &tested_election, &draft_area, &draft_publication, &draft.to_string()]).await.unwrap();
        let with_draft = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        tx.batch_execute("ROLLBACK TO SAVEPOINT draft_publication")
            .await
            .unwrap();

        // Matching signed packages are insufficient if both actual
        // publications omit an approved ballot of a Post they publish, as
        // publication admission refuses it too.
        tx.batch_execute("SAVEPOINT missing_design").await.unwrap();
        for id in [event, tested_event] {
            let row = tx.query_one("SELECT manifest FROM sequent_backend.configuration_package WHERE election_event_id = $1", &[&id]).await.unwrap();
            let mut manifest: Manifest = serde_json::from_value(row.get(0)).unwrap();
            let mut missing = manifest.content.ballot_designs[0].clone();
            missing.area = "Missing area".into();
            manifest.content.ballot_designs.push(missing);
            manifest.content_sha256 = manifest.content.sha256().unwrap();
            let hash =
                sequent_core::election_config::manifest::sha256_hex(&manifest.to_bytes().unwrap());
            tx.execute("UPDATE sequent_backend.configuration_package SET manifest = $2, manifest_sha256 = $3 WHERE election_event_id = $1", &[&id, &serde_json::to_value(manifest).unwrap(), &hash]).await.unwrap();
        }
        let entries_before_missing = db
            .store
            .count(&db.board, &LogQuery::default())
            .await
            .unwrap();
        let missing = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        let missing_wrote_nothing = db
            .store
            .count(&db.board, &LogQuery::default())
            .await
            .unwrap()
            == entries_before_missing;
        tx.batch_execute("ROLLBACK TO SAVEPOINT missing_design")
            .await
            .unwrap();
        assert!(with_draft.passed && !missing.passed && missing_wrote_nothing,
            "Unpublished draft verdict: {:#?}; missing approved design verdict: {:#?}; missing design wrote nothing: {missing_wrote_nothing}", with_draft.checks, missing.checks);
        assert!(
            missing
                .checks
                .iter()
                .any(|check| check.kind == CheckKind::TestedFinished && !check.passed),
            "{:#?}",
            missing.checks
        );

        tx.batch_execute("SAVEPOINT pending_import").await.unwrap();
        tx.execute("INSERT INTO sequent_backend.tasks_execution (id, tenant_id, election_event_id, name, type, execution_status, executed_by_user) VALUES ($1, $2, $3, 'Pending import', 'IMPORT_USERS', 'IN_PROGRESS', 'ada')", &[&Uuid::new_v4(), &tenant, &event]).await.unwrap();
        let entries_before_pending = db
            .store
            .count(&db.board, &LogQuery::default())
            .await
            .unwrap();
        let pending = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(!pending.passed);
        assert!(pending
            .checks
            .iter()
            .any(|check| check.kind == CheckKind::CertifiedVoters && !check.passed));
        assert_eq!(
            db.store
                .count(&db.board, &LogQuery::default())
                .await
                .unwrap(),
            entries_before_pending
        );
        tx.batch_execute("ROLLBACK TO SAVEPOINT pending_import")
            .await
            .unwrap();
        tx.execute("UPDATE sequent_backend.election_event SET presentation = jsonb_set(presentation, '{locked_down}', $2) WHERE id = $1", &[&event, &json!("locked-down")]).await.unwrap();
        let lockdown = verify(
            &tx,
            &tenant_id,
            &event_id,
            &tested_event.to_string(),
            &actor,
        )
        .await
        .unwrap();
        assert!(lockdown.passed, "{:#?}", lockdown.checks);
        assert!(lockdown.evidence.official.locked_down);
        assert_ne!(lockdown.log_entry_id, passed.log_entry_id);
        assert_signed_report(&db, &key, &lockdown).await;
        // Stored audit bytes alone are insufficient: an entry signed by a
        // different system identity must never become certified evidence.
        let newer = record_voter_import(
            &tx,
            &tenant_id,
            &event_id,
            &task.to_string(),
            Some(&actor),
            receipt,
        )
        .await
        .unwrap();
        db.store
            .append(
                &db.board,
                &mut [signed_receipt(
                    &event_id,
                    &newer,
                    &SigningKey::generate().unwrap(),
                )]
                .into_iter()
                .map(Ok),
            )
            .await
            .unwrap();
        let error = snapshot(&tx, &tenant_id, &event_id).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("invalid electoral-log signature"),
            "{error:#}"
        );
        tx.rollback().await.unwrap();
        tested_db.drop().await;
        db.drop().await;
    });
}

#[tokio::test]
async fn publication_uses_the_persisted_design_algorithm_without_relaxing_non_messaging() {
    use windmill::services::ballot_styles::design_check::check_publication_designs;

    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("design-{tenant}")],
    )
    .await
    .unwrap();

    // The fixture uses a single external ID for this tenant; give each
    // comparison its own signed revision as a real import would.
    for (revision, (algorithm, change_design, accepted)) in (1..).zip([
        (DesignDigestAlgorithm::V1, false, false),
        (DesignDigestAlgorithm::V2, false, true),
        (DesignDigestAlgorithm::V2, true, false),
    ]) {
        let ids = FixtureIds {
            tenant,
            event: Uuid::new_v4(),
            election: Uuid::new_v4(),
            area: Uuid::new_v4(),
        };
        tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&ids.event, &tenant]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status) VALUES ($1, $2, $3, '{}'::jsonb)", &[&ids.election, &tenant, &ids.event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Area A')", &[&ids.area, &tenant, &ids.event]).await.unwrap();
        let (content, publication) =
            published_content_with_algorithm(&tx, ids, algorithm, |style| {
                let annotations = style
                    .election_event_annotations
                    .get_or_insert_with(Default::default);
                annotations.insert("messaging:config".into(), "runtime choice".into());
                annotations.insert(
                    "janitor.param.event.messaging_config".into(),
                    "runtime choice".into(),
                );
                if change_design {
                    annotations.insert("ballot-facing-copy".into(), "changed".into());
                }
            })
            .await;
        imported_manifest(&tx, ids, revision, content).await;
        let checked = check_publication_designs(
            &tx,
            &tenant.to_string(),
            &ids.event.to_string(),
            &publication.to_string(),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            checked.mismatches.is_empty(),
            accepted,
            "{algorithm:?}, non-messaging change={change_design}"
        );
        assert_eq!(checked.digests.len(), 1);
        assert_eq!(checked.manifest_sha256.len(), 64);
    }
    tx.rollback().await.unwrap();
}

async fn design_event(tx: &Transaction<'_>, tenant: Uuid) -> FixtureIds {
    let ids = FixtureIds {
        tenant,
        event: Uuid::new_v4(),
        election: Uuid::new_v4(),
        area: Uuid::new_v4(),
    };
    tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&ids.event, &tenant]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status) VALUES ($1, $2, $3, '{}'::jsonb)", &[&ids.election, &tenant, &ids.event]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Area A')", &[&ids.area, &tenant, &ids.event]).await.unwrap();
    ids
}

/// The publication's design publication, and whether it was published.
async fn design_row(
    tx: &Transaction<'_>,
    publication: Uuid,
) -> (
    Option<chrono::DateTime<chrono::Utc>>,
    Option<String>,
    Option<chrono::DateTime<chrono::Utc>>,
) {
    let row = tx
        .query_one(
            "SELECT design_published_at, design_published_by, published_at
             FROM sequent_backend.ballot_publication WHERE id = $1",
            &[&publication],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

/// Design Publish of an event imported from a signed package, before keys,
/// through the real ballot-style producer: after the schedule locked the
/// event down and opened enrollment, the generated publication is still the
/// approved design and is recorded once, without publishing it.
#[tokio::test]
async fn design_publish_records_the_signed_design_before_keys_without_publishing() {
    use sequent_core::ballot::{Enrollment, LockedDown};
    use windmill::services::signing::actions::design::design_publish;
    use windmill::services::signing::actions::EffectRefused;

    let mut db = schema::pool().await.get().await.unwrap();
    let mut tx = db.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("design-publish-{tenant}")],
    )
    .await
    .unwrap();
    let refused_code = |error: anyhow::Error| {
        error
            .downcast_ref::<EffectRefused>()
            .map(|refused| refused.code.clone())
            .unwrap_or_else(|| format!("not refused: {error:#}"))
    };

    // Approved, then changed only by the schedule: lockdown and enrollment.
    let ids = design_event(&tx, tenant).await;
    let (content, publication) = content_with_algorithm(
        &tx,
        ids,
        DesignDigestAlgorithm::V2,
        |style| {
            let presentation = style
                .election_event_presentation
                .get_or_insert_with(Default::default);
            presentation.locked_down = Some(LockedDown::LOCKED_DOWN);
            presentation.enrollment = Some(Enrollment::ENABLED);
        },
        false,
    )
    .await;
    imported_manifest(&tx, ids, 1, content).await;

    let done = design_publish(
        &tx,
        tenant,
        ids.event,
        &publication.to_string(),
        None,
        "officer",
        None,
    )
    .await
    .unwrap();
    assert_eq!(done["design_published"], true);
    assert_eq!(done["already_design_published"], false);
    assert_eq!(done["for_voting"], false);
    let (at, by, published_at) = design_row(&tx, publication).await;
    assert!(at.is_some());
    assert_eq!(by.as_deref(), Some("officer"));
    // Not published: no voter receives it, nothing casts, opens or tallies it.
    assert_eq!(published_at, None);

    // Again: nothing is written a second time.
    let again = design_publish(
        &tx,
        tenant,
        ids.event,
        &publication.to_string(),
        None,
        "someone-else",
        None,
    )
    .await
    .unwrap();
    assert_eq!(again["already_design_published"], true);
    assert_eq!(design_row(&tx, publication).await.0, at);
    assert_eq!(
        design_row(&tx, publication).await.1.as_deref(),
        Some("officer")
    );

    // Signatures over another subject (a live Publish's, say) don't apply.
    let other_subject = json!({"ballot_publication_id": publication.to_string()});
    let refused = design_publish(
        &tx,
        tenant,
        ids.event,
        &publication.to_string(),
        Some(&other_subject),
        "officer",
        Some(Uuid::new_v4()),
    )
    .await
    .unwrap_err();
    assert_eq!(refused_code(refused), "payload-changed");

    // Only the server, in a trusted write, and once.
    tx.execute("SELECT set_config('sequent.trusted_write', '', true)", &[])
        .await
        .unwrap();
    for (sql, trusted) in [
        ("UPDATE sequent_backend.ballot_publication SET design_published_by = 'forged' WHERE id = $1", false),
        ("UPDATE sequent_backend.ballot_publication SET design_published_by = 'forged' WHERE id = $1", true),
    ] {
        let savepoint = tx.savepoint("design_guard").await.unwrap();
        if trusted {
            windmill::postgres::trusted_write(&savepoint).await.unwrap();
        }
        let error = savepoint.execute(sql, &[&publication]).await.unwrap_err();
        // tokio-postgres displays a server error only as "db error"; the
        // guard's own SQLSTATE and message are on the DbError.
        let db = error.as_db_error().expect("a database error");
        assert_eq!(db.code().code(), "42501", "{db:?}");
        assert!(db.message().contains("Design Publish"), "{db:?}");
        savepoint.rollback().await.unwrap();
    }

    // A genuine unsigned design edit is refused: a new signed revision is
    // needed.
    let edited = design_event(&tx, tenant).await;
    let (content, edited_publication) = content_with_algorithm(
        &tx,
        edited,
        DesignDigestAlgorithm::V2,
        |style| {
            style
                .election_event_annotations
                .get_or_insert_with(Default::default)
                .insert("ballot-facing-copy".into(), "changed".into());
        },
        false,
    )
    .await;
    imported_manifest(&tx, edited, 2, content).await;
    let refused = design_publish(
        &tx,
        tenant,
        edited.event,
        &edited_publication.to_string(),
        None,
        "officer",
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(refused_code(refused), "design-not-approved");
    assert_eq!(design_row(&tx, edited_publication).await.0, None);

    tx.rollback().await.unwrap();
}

/// Regression for meta#15524 (rc.39 field report, synthetic data): an event
/// imported from a signed package, a Post-scoped publication of a labelled
/// Post, signed and approved; then the schedule ran START_ENROLLMENT_PERIOD
/// and START_LOCKDOWN_PERIOD, which rewrite the event presentation every
/// ballot style embeds. Publishing refused it as publication-invalid ("the
/// ballot … is not the approved design") although nobody changed the design.
/// The check now accepts exactly those two runtime fields and still refuses
/// an unsigned edit made alongside them.
#[tokio::test]
async fn a_post_publication_after_scheduled_enrollment_and_lockdown_is_still_the_approved_design() {
    use sequent_core::ballot::{Enrollment, LockedDown};
    use windmill::services::ballot_styles::design_check::check_publication_designs;

    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("post-scheduled-{tenant}")],
    )
    .await
    .unwrap();

    // What the scheduled enrollment and lockdown tasks write.
    let scheduled = |style: &mut sequent_core::ballot::BallotStyle| {
        let presentation = style
            .election_event_presentation
            .get_or_insert_with(Default::default);
        presentation.enrollment = Some(Enrollment::ENABLED);
        presentation.locked_down = Some(LockedDown::LOCKED_DOWN);
    };
    for (revision, (algorithm, unsigned_edit)) in (1..).zip([
        (DesignDigestAlgorithm::V1, false),
        (DesignDigestAlgorithm::V2, false),
        (DesignDigestAlgorithm::V1, true),
        (DesignDigestAlgorithm::V2, true),
    ]) {
        let ids = FixtureIds {
            tenant,
            event: Uuid::new_v4(),
            election: Uuid::new_v4(),
            area: Uuid::new_v4(),
        };
        tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&ids.event, &tenant]).await.unwrap();
        // A labelled Post, as an embassy Post is.
        tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status, permission_label) VALUES ($1, $2, $3, '{}'::jsonb, 'post-synthetic')", &[&ids.election, &tenant, &ids.event]).await.unwrap();
        tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Synthetic Post area')", &[&ids.area, &tenant, &ids.event]).await.unwrap();
        let (content, publication) =
            published_content_with_algorithm(&tx, ids, algorithm, |style| {
                scheduled(style);
                if unsigned_edit {
                    style
                        .election_event_annotations
                        .get_or_insert_with(Default::default)
                        .insert("ballot-facing-copy".into(), "changed".into());
                }
            })
            .await;
        let approved: Vec<String> = content
            .ballot_designs
            .iter()
            .map(|design| design.sha256.clone())
            .collect();
        imported_manifest(&tx, ids, revision, content).await;

        // The publication is the Post's own.
        let post: Option<Uuid> = tx
            .query_one(
                "SELECT election_id FROM sequent_backend.ballot_publication WHERE id = $1",
                &[&publication],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(post, Some(ids.election));

        let checked = check_publication_designs(
            &tx,
            &tenant.to_string(),
            &ids.event.to_string(),
            &publication.to_string(),
        )
        .await
        .unwrap()
        .unwrap();
        if unsigned_edit {
            assert_eq!(checked.mismatches.len(), 1, "{algorithm:?}");
            assert_eq!(checked.restored, None);
            // Refused against its approved design (the callers add the
            // request for a new signed revision).
            let mismatch = &checked.mismatches[0];
            assert_eq!(mismatch.expected.as_ref(), Some(&approved[0]));
            assert_ne!(mismatch.actual, approved[0]);
            assert!(
                mismatch.to_string().contains("not the approved design"),
                "{mismatch}"
            );
        } else {
            assert!(
                checked.mismatches.is_empty(),
                "{algorithm:?}: {:?}",
                checked.mismatches
            );
            let restored = checked.restored.clone().expect("scheduled values put back");
            assert_eq!(restored.enrollment, None);
            assert_eq!(restored.locked_down, None);
            assert_eq!(restored.voting_period_end, None);
            // What the publication's log entry records: the approved digests.
            let logged: Vec<String> = checked
                .digests
                .iter()
                .map(|digest| digest.sha256.clone())
                .collect();
            assert_eq!(logged, approved, "{algorithm:?}");
        }
    }
    tx.rollback().await.unwrap();
}

/// Regression for meta#15651 (rc.52 field report, synthetic data): the
/// imported package's scheduled events were past-dated and all ran at import.
/// ALLOW_VOTING_PERIOD_END set every election's `presentation.voting_period_end`
/// from null to "allowed", which every ballot style embeds, and the first
/// configuration approval of a Post failed as publication-invalid. Each field
/// a scheduled or lifecycle task writes into a ballot style, alone and all
/// together, still passes under V1 and V2; an unsigned edit alongside any of
/// them is still refused.
#[tokio::test]
async fn a_post_publication_after_each_scheduled_change_is_still_the_approved_design() {
    use sequent_core::ballot::{
        BallotStyle, ElectionPresentation, Enrollment, LockedDown, VotingPeriodEnd,
    };
    use windmill::services::ballot_styles::design_check::check_publication_designs;

    fn event(style: &mut BallotStyle) -> &mut sequent_core::ballot::ElectionEventPresentation {
        style
            .election_event_presentation
            .get_or_insert_with(Default::default)
    }
    fn election(style: &mut BallotStyle) -> &mut ElectionPresentation {
        style
            .election_presentation
            .get_or_insert_with(Default::default)
    }
    // What each scheduled task writes (the voting start, pause, stop and
    // close, init report, allow tally and test windows write only statuses
    // and dates, which no design digest covers).
    type Change = fn(&mut BallotStyle);
    let changes: [(&str, Change); 6] = [
        ("START_ENROLLMENT_PERIOD", |style| {
            event(style).enrollment = Some(Enrollment::ENABLED)
        }),
        ("END_ENROLLMENT_PERIOD", |style| {
            event(style).enrollment = Some(Enrollment::DISABLED)
        }),
        ("START_LOCKDOWN_PERIOD", |style| {
            event(style).locked_down = Some(LockedDown::LOCKED_DOWN)
        }),
        ("END_LOCKDOWN_PERIOD", |style| {
            event(style).locked_down = Some(LockedDown::NOT_LOCKED_DOWN)
        }),
        ("ALLOW_VOTING_PERIOD_END allowed", |style| {
            election(style).voting_period_end = Some(VotingPeriodEnd::ALLOWED)
        }),
        ("ALLOW_VOTING_PERIOD_END disallowed", |style| {
            election(style).voting_period_end = Some(VotingPeriodEnd::DISALLOWED)
        }),
    ];
    // As on ovcs-server: enrollment closed, then the voting period end allowed.
    let field_report: Change = |style| {
        event(style).enrollment = Some(Enrollment::DISABLED);
        election(style).voting_period_end = Some(VotingPeriodEnd::ALLOWED);
    };
    let all: Change = |style| {
        event(style).enrollment = Some(Enrollment::ENABLED);
        event(style).locked_down = Some(LockedDown::LOCKED_DOWN);
        election(style).voting_period_end = Some(VotingPeriodEnd::ALLOWED);
    };
    let mut cases: Vec<(&str, Change)> = changes.to_vec();
    cases.push(("the rc.52 field report", field_report));
    cases.push(("all of them", all));

    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("post-scheduled-all-{tenant}")],
    )
    .await
    .unwrap();

    let mut revision = 0;
    for algorithm in [DesignDigestAlgorithm::V1, DesignDigestAlgorithm::V2] {
        for (name, change) in &cases {
            for unsigned_edit in [false, true] {
                revision += 1;
                let ids = FixtureIds {
                    tenant,
                    event: Uuid::new_v4(),
                    election: Uuid::new_v4(),
                    area: Uuid::new_v4(),
                };
                tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&ids.event, &tenant]).await.unwrap();
                tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status, permission_label) VALUES ($1, $2, $3, '{}'::jsonb, 'post-synthetic')", &[&ids.election, &tenant, &ids.event]).await.unwrap();
                tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Synthetic Post area')", &[&ids.area, &tenant, &ids.event]).await.unwrap();
                let (content, publication) =
                    published_content_with_algorithm(&tx, ids, algorithm, |style| {
                        change(style);
                        if unsigned_edit {
                            election(style).grace_period_secs = Some(600);
                        }
                    })
                    .await;
                let approved: Vec<String> = content
                    .ballot_designs
                    .iter()
                    .map(|design| design.sha256.clone())
                    .collect();
                imported_manifest(&tx, ids, revision, content).await;

                let checked = check_publication_designs(
                    &tx,
                    &tenant.to_string(),
                    &ids.event.to_string(),
                    &publication.to_string(),
                )
                .await
                .unwrap()
                .unwrap();
                if unsigned_edit {
                    assert_eq!(checked.mismatches.len(), 1, "{algorithm:?} {name}");
                    assert_eq!(checked.restored, None, "{algorithm:?} {name}");
                    assert!(
                        checked.mismatches[0]
                            .to_string()
                            .contains("not the approved design"),
                        "{algorithm:?} {name}"
                    );
                } else {
                    assert!(
                        checked.mismatches.is_empty(),
                        "{algorithm:?} {name}: {:?}",
                        checked.mismatches
                    );
                    let restored = checked.restored.clone().expect("scheduled values put back");
                    assert_eq!(restored.enrollment, None, "{name}");
                    assert_eq!(restored.locked_down, None, "{name}");
                    assert_eq!(restored.voting_period_end, None, "{name}");
                    let logged: Vec<String> = checked
                        .digests
                        .iter()
                        .map(|digest| digest.sha256.clone())
                        .collect();
                    assert_eq!(logged, approved, "{algorithm:?} {name}");
                }
            }
        }
    }
    tx.rollback().await.unwrap();
}

/// The design review of a publication of a signed configuration.
async fn signed_review(
    tx: &Transaction<'_>,
    tenant: Uuid,
    event: Uuid,
    publication: Uuid,
) -> windmill::services::ballot_styles::design_check::SignedDesignReview {
    windmill::services::ballot_styles::design_check::review_publication_designs(
        tx,
        &tenant.to_string(),
        &event.to_string(),
        &publication.to_string(),
    )
    .await
    .unwrap()
    .signed
    .expect("a signed configuration")
}

/// The design review (and Design Publish) needs a publication to be exactly
/// its Post's approved ballots, once each, and fails closed on a style
/// without EML, two ballots for one area, a ballot of another Post or a Post
/// with no approved design.
#[tokio::test]
async fn a_design_review_needs_exactly_the_posts_approved_ballots_and_fails_closed() {
    let mut db = schema::pool().await.get().await.unwrap();
    let tx = db.transaction().await.unwrap();
    let tenant = Uuid::new_v4();
    tx.execute(
        "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
        &[&tenant, &format!("coverage-{tenant}")],
    )
    .await
    .unwrap();
    let ids = FixtureIds {
        tenant,
        event: Uuid::new_v4(),
        election: Uuid::new_v4(),
        area: Uuid::new_v4(),
    };
    tx.execute("INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status) VALUES ($1, $2, 'RSA256', '{}'::jsonb)", &[&ids.event, &tenant]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status, permission_label) VALUES ($1, $2, $3, '{}'::jsonb, 'post-synthetic')", &[&ids.election, &tenant, &ids.event]).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, 'Synthetic Post area')", &[&ids.area, &tenant, &ids.event]).await.unwrap();
    let (content, publication) =
        published_content_with_algorithm(&tx, ids, DesignDigestAlgorithm::V2, |_| {}).await;
    imported_manifest(&tx, ids, 1, content).await;

    // Exactly the Post's approved ballot.
    let exact = signed_review(&tx, tenant, ids.event, publication).await;
    assert!(exact.approved, "{:?}", exact.mismatches);

    // A style row without EML: refused, not skipped.
    windmill::postgres::trusted_write(&tx).await.unwrap();
    tx.execute("INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml) VALUES ($1, $2, $3, $4, $5, $6, NULL)", &[&Uuid::new_v4(), &tenant, &ids.event, &ids.election, &ids.area, &publication]).await.unwrap();
    let unreadable = signed_review(&tx, tenant, ids.event, publication).await;
    assert!(!unreadable.approved);
    assert!(
        unreadable
            .mismatches
            .iter()
            .any(|problem| problem.contains("no EML")),
        "{:?}",
        unreadable.mismatches
    );
    tx.execute(
        "DELETE FROM sequent_backend.ballot_style WHERE ballot_publication_id = $1 AND ballot_eml IS NULL",
        &[&publication],
    )
    .await
    .unwrap();

    // Two ballots for the Post's one area, both the approved design: neither
    // is chosen, the publication is refused.
    tx.execute(
        "INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml)
         SELECT $2, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml
         FROM sequent_backend.ballot_style WHERE ballot_publication_id = $1 AND ballot_eml IS NOT NULL LIMIT 1",
        &[&publication, &Uuid::new_v4()],
    )
    .await
    .unwrap();
    let duplicated = signed_review(&tx, tenant, ids.event, publication).await;
    assert!(!duplicated.approved);
    assert!(
        duplicated
            .mismatches
            .iter()
            .any(|problem| problem.contains("more than one ballot for")),
        "{:?}",
        duplicated.mismatches
    );
    tx.execute(
        "DELETE FROM sequent_backend.ballot_style WHERE ballot_publication_id = $1
           AND id <> (SELECT id FROM sequent_backend.ballot_style
                      WHERE ballot_publication_id = $1 ORDER BY created_at, id LIMIT 1)",
        &[&publication],
    )
    .await
    .unwrap();
    assert!(
        signed_review(&tx, tenant, ids.event, publication)
            .await
            .approved
    );

    // The same ballots as another Post's publication: none of its Post's
    // approved ballots, and a ballot outside them.
    let other = Uuid::new_v4();
    tx.execute("INSERT INTO sequent_backend.election (id, tenant_id, election_event_id, status, external_id) VALUES ($1, $2, $3, '{}'::jsonb, 'other-post')", &[&other, &tenant, &ids.event]).await.unwrap();
    tx.execute(
        "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2]::uuid[] WHERE id = $1",
        &[&publication, &other],
    )
    .await
    .unwrap();
    let elsewhere = signed_review(&tx, tenant, ids.event, publication).await;
    assert!(!elsewhere.approved);
    assert!(
        elsewhere
            .mismatches
            .iter()
            .any(|problem| problem.contains("approves no ballot")),
        "{:?}",
        elsewhere.mismatches
    );
    assert!(
        elsewhere
            .mismatches
            .iter()
            .any(|problem| problem.contains("not an approved ballot of this publication's Posts")),
        "{:?}",
        elsewhere.mismatches
    );

    // A publication of both Posts: its own Post's ballot is exact, but the
    // other Post has no approved design, and is not silently left out.
    tx.execute(
        "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2, $3]::uuid[] WHERE id = $1",
        &[&publication, &ids.election, &other],
    )
    .await
    .unwrap();
    let missing = signed_review(&tx, tenant, ids.event, publication).await;
    assert!(!missing.approved);
    assert_eq!(missing.mismatches.len(), 1, "{:?}", missing.mismatches);
    assert!(
        missing.mismatches[0].contains("approves no ballot for the Post"),
        "{:?}",
        missing.mismatches
    );
    tx.rollback().await.unwrap();
}

/// Starts (or runs) the Design Publish of `publication` as `who`.
async fn design_gate(
    w: &signing::World,
    who: &windmill::services::signing::SigningCaller,
    publication: Uuid,
) -> windmill::services::signing::SigningResult<windmill::services::signing::guard::GuardOutcome> {
    let mut client = w.pool.get().await.unwrap();
    let tx = client.transaction().await.unwrap();
    let outcome = windmill::services::signing::actions::design::gate_design_publication(
        &tx,
        who,
        &w.tenant.to_string(),
        &w.event.to_string(),
        &publication.to_string(),
    )
    .await;
    tx.commit().await.unwrap();
    outcome
}

/// A Post's Design Publish through the signing route, under Publish's rule
/// (two signatures), signed by the Post's own officials with certificates
/// and with server-held keys: another Post's signer can't sign it, the
/// executed effect records the design once with its request, and the
/// publication is still not published, so nothing votes with it.
#[tokio::test]
async fn a_posts_design_publish_is_signed_by_its_own_officials_and_never_activates_voting() {
    use member_keys::{sign_server_held, signed_in, FakeKeys};
    use sequent_core::ballot::{Enrollment, LockedDown};
    use sequent_core::signing::{RequesterSigning, SigningAction, SigningRequestStatus};
    use sequent_core::types::permissions::Permissions;
    use signing::{at, caller, services, world, FakeVerifier};
    use signing_actions::{signers, waiting_id, Dispatched};
    use std::sync::Arc;
    use windmill::services::signing::actions::{
        executors, run_dispatched, NoSeal, ProductionEffects, RunOutcome,
    };

    for server_held in [false, true] {
        let w = world(if server_held {
            "design-held"
        } else {
            "design-p12"
        })
        .await;
        // Design Publish has no rule of its own: it applies Publish's.
        w.rule(
            SigningAction::ApproveConfiguration,
            2,
            RequesterSigning::Allowed,
            None,
        )
        .await;
        let ids = FixtureIds {
            tenant: w.tenant,
            event: w.event,
            election: w.post,
            area: w.area,
        };
        let publication = {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            // Generated before keys, then changed only by the schedule.
            let (content, publication) = content_with_algorithm(
                &tx,
                ids,
                DesignDigestAlgorithm::V2,
                |style| {
                    let presentation = style
                        .election_event_presentation
                        .get_or_insert_with(Default::default);
                    presentation.enrollment = Some(Enrollment::ENABLED);
                    presentation.locked_down = Some(LockedDown::LOCKED_DOWN);
                },
                false,
            )
            .await;
            // The Post's own publication.
            windmill::postgres::trusted_write(&tx).await.unwrap();
            tx.execute(
                "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2]::uuid[] WHERE id = $1",
                &[&publication, &w.post],
            )
            .await
            .unwrap();
            imported_manifest(&tx, ids, 1, content).await;
            tx.commit().await.unwrap();
            publication
        };

        // The Post's publisher starts it, for the Post, as not for voting.
        let publisher = caller(
            "board-member",
            &[Permissions::PUBLISH_ELECTION_WRITE],
            &[w.label.as_str()],
        );
        let id = waiting_id(design_gate(&w, &publisher, publication).await);
        let request = w.request(id).await;
        assert_eq!(request.action, SigningAction::PublishDesign);
        assert_eq!(request.election_id, Some(w.post));
        assert_eq!(request.subject["for_voting"], false);
        assert_eq!(
            request.subject["ballot_publication_id"],
            publication.to_string()
        );
        // Asking again joins the same request.
        assert_eq!(
            waiting_id(design_gate(&w, &publisher, publication).await),
            id
        );

        let dispatched = Dispatched::default();
        let outsider = caller(
            "other-signer",
            &[SigningAction::PublishDesign.sign_permission()],
            &["other-post"],
        );
        let last = if server_held {
            let keys = FakeKeys::default();
            let services = services(
                FakeVerifier::knowing(&[]),
                executors(Arc::new(dispatched.clone())),
            );
            // Another Post's configuration signer can't sign it.
            assert!(sign_server_held(
                &w,
                &services,
                &keys,
                &outsider,
                id,
                signed_in(10, at(1)),
                at(1)
            )
            .await
            .is_err());
            assert!(w.approvals(id).await.is_empty());
            let mut last = None;
            for (minute, user) in [(2, "maria"), (3, "jose")] {
                last = Some(
                    sign_server_held(
                        &w,
                        &services,
                        &keys,
                        &w.signer(user, SigningAction::PublishDesign),
                        id,
                        signed_in(10, at(minute)),
                        at(minute),
                    )
                    .await
                    .unwrap(),
                );
            }
            last.unwrap()
        } else {
            let own = signers(&w, SigningAction::PublishDesign, 2, "sbei").await;
            let services = services(
                FakeVerifier::knowing(&own.iter().map(|(_, c)| c).collect::<Vec<_>>()),
                executors(Arc::new(dispatched.clone())),
            );
            let mut last = None;
            for (i, (signer, certificate)) in own.iter().enumerate() {
                last = Some(
                    w.sign(&services, signer, id, certificate, at(2 + i as u32))
                        .await
                        .unwrap(),
                );
            }
            last.unwrap()
        };
        assert_eq!(last.count, 2);
        assert_eq!(w.approvals(id).await.len(), 2);

        // The signed effect runs once: the design is recorded, with its
        // request, and the publication is still not published.
        if last.status == SigningRequestStatus::Completed {
            let tasks = dispatched.tasks();
            assert_eq!(tasks.len(), 1);
            let mut client = w.pool.get().await.unwrap();
            match run_dispatched(
                &mut client,
                &ProductionEffects::default(),
                &NoSeal,
                &tasks[0],
            )
            .await
            .unwrap()
            {
                RunOutcome::Executed(result) => {
                    assert_eq!(result["design_published"], true);
                    assert_eq!(result["for_voting"], false);
                }
                other => panic!("expected Design Publish to run, got {other:?}"),
            }
        }
        assert_eq!(w.request(id).await.status, SigningRequestStatus::Executed);
        let row = w
            .pool
            .get()
            .await
            .unwrap()
            .query_one(
                "SELECT design_published_at IS NOT NULL, design_signing_request_id, published_at IS NULL
                 FROM sequent_backend.ballot_publication WHERE id = $1",
                &[&publication],
            )
            .await
            .unwrap();
        assert!(row.get::<_, bool>(0), "design published");
        assert_eq!(row.get::<_, Option<Uuid>>(1), Some(id));
        assert!(row.get::<_, bool>(2), "never published for voting");
    }
}

/// After a Post's Design Publish before keys, the keys ceremony and a
/// regenerated publication: its live Publish is its own approve-configuration
/// request, which none of the Design Publish signatures count for, and which
/// another Post's publisher can't start. Publishing still goes through the
/// key and custody checks against the Post's completed ceremony: only its
/// verified joint key passes them; a stale key, another ceremony's key or a
/// demo key is refused with its own reason, and nothing is published. Nothing
/// here bypasses a check.
#[tokio::test]
async fn after_the_ceremony_a_regenerated_post_publication_needs_its_own_publish_approval() {
    use sequent_core::signing::{RequesterSigning, SigningAction, SigningRequestStatus};
    use sequent_core::types::permissions::Permissions;
    use signing::{at, caller, services, world, FakeVerifier};
    use signing_actions::{signers, waiting_id, Dispatched};
    use std::sync::Arc;
    use windmill::domain::publication_files::{publication_root, FILES_ANNOTATION};
    use windmill::services::ballot_styles::ballot_publication::{
        update_publish_ballot, BallotPublicationValidationError,
    };
    use windmill::services::scheduled_outcome::PublicationLifecycle;
    use windmill::services::signing::actions::configuration::gate_publication;
    use windmill::services::signing::actions::{
        executors, run_dispatched, NoSeal, ProductionEffects, RunOutcome,
    };

    let w = world("post-ceremony").await;
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let ids = FixtureIds {
        tenant: w.tenant,
        event: w.event,
        election: w.post,
        area: w.area,
    };
    let (design, style_eml) = {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (content, publication) =
            content_with_algorithm(&tx, ids, DesignDigestAlgorithm::V2, |_| {}, false).await;
        windmill::postgres::trusted_write(&tx).await.unwrap();
        tx.execute(
            "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2]::uuid[] WHERE id = $1",
            &[&publication, &w.post],
        )
        .await
        .unwrap();
        imported_manifest(&tx, ids, 1, content).await;
        let eml: String = tx
            .query_one(
                "SELECT ballot_eml FROM sequent_backend.ballot_style WHERE ballot_publication_id = $1",
                &[&publication],
            )
            .await
            .unwrap()
            .get(0);
        tx.commit().await.unwrap();
        (publication, eml)
    };

    // Design Publish before keys, signed by two of the Post's officials.
    let publisher = caller(
        "board-member",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &[w.label.as_str()],
    );
    let design_request = waiting_id(design_gate(&w, &publisher, design).await);
    let dispatched = Dispatched::default();
    let own = signers(&w, SigningAction::PublishDesign, 2, "sbei").await;
    let signing_services = services(
        FakeVerifier::knowing(&own.iter().map(|(_, c)| c).collect::<Vec<_>>()),
        executors(Arc::new(dispatched.clone())),
    );
    for (i, (signer, certificate)) in own.iter().enumerate() {
        w.sign(
            &signing_services,
            signer,
            design_request,
            certificate,
            at(1 + i as u32),
        )
        .await
        .unwrap();
    }
    for task in dispatched.tasks() {
        let mut client = w.pool.get().await.unwrap();
        assert!(matches!(
            run_dispatched(&mut client, &ProductionEffects::default(), &NoSeal, &task)
                .await
                .unwrap(),
            RunOutcome::Executed(_)
        ));
    }
    assert_eq!(
        w.request(design_request).await.status,
        SigningRequestStatus::Executed
    );

    // After the ceremony: a regenerated publication of the Post whose ballot
    // carries a non-demo key (the key is outside the design digest).
    let regenerated = Uuid::new_v4();
    {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let mut style: serde_json::Value = serde_json::from_str(&style_eml).unwrap();
        let style_id = Uuid::new_v4();
        style["id"] = json!(style_id);
        style["public_key"] =
            json!({"public_key": "joint-key-after-the-ceremony", "is_demo": false});
        let annotations = json!({
            FILES_ANNOTATION: publication_root(w.tenant, w.event, regenerated, Uuid::new_v4())
        });
        windmill::postgres::trusted_write(&tx).await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.ballot_publication (id, tenant_id, election_event_id, election_id, election_ids, is_generated, annotations)
             VALUES ($1, $2, $3, $4, ARRAY[$4]::uuid[], true, $5)",
            &[&regenerated, &w.tenant, &w.event, &w.post, &annotations],
        )
        .await
        .unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.ballot_style (id, tenant_id, election_event_id, election_id, area_id, ballot_publication_id, ballot_eml)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[&style_id, &w.tenant, &w.event, &w.post, &w.area, &regenerated, &style.to_string()],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    // Its live Publish waits for its own signatures: the Design Publish ones
    // were for another action and purpose, and count for nothing here.
    let publish_request = {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let outcome = gate_publication(
            &tx,
            &publisher,
            &w.tenant.to_string(),
            &w.event.to_string(),
            &regenerated.to_string(),
        )
        .await;
        tx.commit().await.unwrap();
        waiting_id(outcome)
    };
    assert_ne!(publish_request, design_request);
    let request = w.request(publish_request).await;
    assert_eq!(request.action, SigningAction::ApproveConfiguration);
    assert_eq!(request.status, SigningRequestStatus::Waiting);
    assert!(w.approvals(publish_request).await.is_empty());
    assert_eq!(w.approvals(design_request).await.len(), 2);

    // Another Post's publisher can start neither for this Post's publication.
    let outsider = caller(
        "other-board-member",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &["other-post"],
    );
    assert!(design_gate(&w, &outsider, regenerated).await.is_err());
    {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let outcome = gate_publication(
            &tx,
            &outsider,
            &w.tenant.to_string(),
            &w.event.to_string(),
            &regenerated.to_string(),
        )
        .await;
        tx.rollback().await.unwrap();
        assert!(outcome.is_err(), "{outcome:?}");
    }

    // Publishing runs the key checks against the Post's completed ceremony:
    // only its verified joint key passes them and is written as published,
    // reaching the electoral log; a stale key, another ceremony's key or a
    // demo key is refused as such, and nothing is published.
    let ceremony = Uuid::new_v4();
    let other_ceremony = Uuid::new_v4().to_string();
    let cases = [
        (
            "joint-key-after-the-ceremony",
            Some(ceremony.to_string()),
            false,
            None,
        ),
        (
            "stale-key",
            Some(ceremony.to_string()),
            false,
            Some("verified joint public key"),
        ),
        (
            "joint-key-after-the-ceremony",
            Some(other_ceremony),
            false,
            Some("has completed, but this publication's ballots carry another ceremony's key"),
        ),
        (
            "demo-key",
            None,
            true,
            Some("has completed, but this publication's ballots carry a demo key"),
        ),
    ];
    for (public_key, keys_ceremony_id, is_demo, refusal) in cases {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        windmill::postgres::trusted_write(&tx).await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.keys_ceremony
                 (id, tenant_id, election_event_id, trustee_ids, threshold, execution_status, status)
             VALUES ($1, $2, $3, '{}', 1, 'SUCCESS', $4)",
            &[
                &ceremony,
                &w.tenant,
                &w.event,
                &json!({
                    "public_key": "joint-key-after-the-ceremony",
                    "public_key_hash": "verified-hash",
                    "logs": [],
                    "trustees": [],
                }),
            ],
        )
        .await
        .unwrap();
        tx.execute(
            "UPDATE sequent_backend.election SET keys_ceremony_id = $2 WHERE id = $1",
            &[&w.post, &ceremony],
        )
        .await
        .unwrap();
        let mut style: serde_json::Value = serde_json::from_str(&style_eml).unwrap();
        style["public_key"] = json!({
            "public_key": public_key,
            "is_demo": is_demo,
            "keys_ceremony_id": keys_ceremony_id,
        });
        tx.execute(
            "UPDATE sequent_backend.ballot_style SET ballot_eml = $2 WHERE ballot_publication_id = $1",
            &[&regenerated, &style.to_string()],
        )
        .await
        .unwrap();
        let outcome = update_publish_ballot(
            &tx,
            "board-member".to_string(),
            "board-member-name".to_string(),
            w.tenant.to_string(),
            w.event.to_string(),
            regenerated.to_string(),
            &PublicationLifecycle::Current,
        )
        .await;
        let reasons = match &outcome {
            Err(error) => error
                .downcast_ref::<BallotPublicationValidationError>()
                .map(|refused| refused.reasons.join(" ")),
            Ok(()) => None,
        };
        let published: Option<chrono::DateTime<chrono::Utc>> = tx
            .query_one(
                "SELECT published_at FROM sequent_backend.ballot_publication WHERE id = $1",
                &[&regenerated],
            )
            .await
            .unwrap()
            .get(0);
        match refusal {
            // Every check passed and the publication was written: it stops
            // only at the electoral log, whose bulletin board this synthetic
            // event deliberately lacks (the transaction is rolled back).
            None => {
                let error = outcome.expect_err("the synthetic event has no bulletin board");
                assert_eq!(error.to_string(), "missing bulletin board", "{error:#}");
                assert_eq!(reasons, None);
                assert!(published.is_some(), "{public_key}");
            }
            Some(expected) => {
                let reasons = reasons.unwrap_or_else(|| panic!("{public_key}: {outcome:?}"));
                assert!(reasons.contains(expected), "{public_key}: {reasons}");
                assert!(reasons.contains(&ceremony.to_string()), "{reasons}");
                assert!(published.is_none(), "{public_key}");
            }
        }
        tx.rollback().await.unwrap();
    }
    let client = w.pool.get().await.unwrap();
    // The Design Publish record is untouched, and never published either.
    let row = client
        .query_one(
            "SELECT design_published_at IS NOT NULL, published_at IS NULL
             FROM sequent_backend.ballot_publication WHERE id = $1",
            &[&design],
        )
        .await
        .unwrap();
    assert!(row.get::<_, bool>(0) && row.get::<_, bool>(1));
}

/// Design Publish's real entry point on an event a direct HSM path governs
/// (its action scope, which this build cannot verify): refused whether
/// Publish's rule is off or required, and no request is left waiting. The
/// same event without that scope keeps the ordinary policy: off runs now,
/// required waits for signatures. Synthetic: only the optional schema
/// boundary is substituted, in a rolled-back transaction of the test
/// binary's private database.
#[cfg(not(feature = "comelec-demo-direct-hsm"))]
#[tokio::test]
async fn design_publish_on_a_direct_hsm_event_is_refused_whatever_publishs_rule() {
    use sequent_core::ballot::{Enrollment, LockedDown};
    use sequent_core::signing::{RequesterSigning, SigningAction};
    use sequent_core::types::permissions::Permissions;
    use signing::{caller, world_in};
    use windmill::services::signing::actions::design::gate_design_publication;
    use windmill::services::signing::guard::GuardOutcome;

    let w = world_in(schema::isolated_pool().await, "design-direct").await;
    let ids = FixtureIds {
        tenant: w.tenant,
        event: w.event,
        election: w.post,
        area: w.area,
    };
    let publication = {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (content, publication) = content_with_algorithm(
            &tx,
            ids,
            DesignDigestAlgorithm::V2,
            |style| {
                let presentation = style
                    .election_event_presentation
                    .get_or_insert_with(Default::default);
                presentation.enrollment = Some(Enrollment::ENABLED);
                presentation.locked_down = Some(LockedDown::LOCKED_DOWN);
            },
            false,
        )
        .await;
        windmill::postgres::trusted_write(&tx).await.unwrap();
        tx.execute(
            "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2]::uuid[] WHERE id = $1",
            &[&publication, &w.post],
        )
        .await
        .unwrap();
        imported_manifest(&tx, ids, 1, content).await;
        tx.commit().await.unwrap();
        publication
    };
    let publisher = caller(
        "board-member",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &[w.label.as_str()],
    );
    let (t, e) = (w.tenant.to_string(), w.event.to_string());

    // Publish's rule off (the default), then required.
    for required in [false, true] {
        if required {
            w.rule(
                SigningAction::ApproveConfiguration,
                2,
                RequesterSigning::Allowed,
                None,
            )
            .await;
        }
        for direct in [false, true] {
            let mut client = w.pool.get().await.unwrap();
            let tx = client.transaction().await.unwrap();
            // Same exclusive lock used by installation; the DDL is rolled back.
            tx.query_one(
                "SELECT pg_advisory_xact_lock(hashtextextended('operational-signing-policy:deployment',0))",
                &[],
            )
            .await
            .unwrap();
            if direct {
                tx.batch_execute(&format!(
                    "CREATE SCHEMA felix3_initialize_direct;
                     CREATE TABLE felix3_initialize_direct.action_installation (id uuid);
                     CREATE FUNCTION felix3_initialize_direct.action_scope(uuid,uuid)
                     RETURNS TABLE(post_id uuid, publication_id uuid, installation_id uuid)
                     LANGUAGE sql STABLE AS $$ SELECT '{post}'::uuid, '{publication}'::uuid,
                     '{installation}'::uuid WHERE $1='{t}'::uuid AND $2='{e}'::uuid $$",
                    post = w.post,
                    installation = Uuid::new_v4(),
                ))
                .await
                .unwrap();
            }
            let outcome =
                gate_design_publication(&tx, &publisher, &t, &e, &publication.to_string()).await;
            let requests: i64 = tx
                .query_one(
                    "SELECT count(*) FROM sequent_backend.signing_request
                     WHERE tenant_id = $1 AND election_event_id = $2",
                    &[&w.tenant, &w.event],
                )
                .await
                .unwrap()
                .get(0);
            match (direct, required) {
                (true, _) => {
                    assert!(outcome.is_err(), "required {required}: {outcome:?}");
                    assert_eq!(requests, 0, "required {required}");
                }
                (false, false) => {
                    assert!(matches!(outcome, Ok(GuardOutcome::Proceed)), "{outcome:?}");
                    assert_eq!(requests, 0);
                }
                (false, true) => {
                    assert!(
                        matches!(outcome, Ok(GuardOutcome::SigningRequired(_))),
                        "{outcome:?}"
                    );
                    assert_eq!(requests, 1);
                }
            }
            assert_eq!(design_row(&tx, publication).await.0, None);
            tx.rollback().await.unwrap();
        }
    }
}

/// A new ballot publication for a Post supersedes the Post's waiting Design
/// Publish, as it does its waiting Publish: the request is cancelled instead
/// of waiting for signatures its execution would refuse. Another Post's
/// generation leaves it waiting.
#[tokio::test]
async fn a_new_post_publication_cancels_the_posts_waiting_design_publish() {
    use sequent_core::signing::{RequesterSigning, SigningAction, SigningRequestStatus};
    use sequent_core::types::permissions::Permissions;
    use signing::{caller, world};
    use signing_actions::waiting_id;
    use windmill::services::signing::actions::configuration::cancel_for_new_publication;

    let w = world("design-superseded").await;
    w.rule(
        SigningAction::ApproveConfiguration,
        2,
        RequesterSigning::Allowed,
        None,
    )
    .await;
    let ids = FixtureIds {
        tenant: w.tenant,
        event: w.event,
        election: w.post,
        area: w.area,
    };
    let publication = {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let (content, publication) =
            content_with_algorithm(&tx, ids, DesignDigestAlgorithm::V2, |_| {}, false).await;
        windmill::postgres::trusted_write(&tx).await.unwrap();
        tx.execute(
            "UPDATE sequent_backend.ballot_publication SET election_ids = ARRAY[$2]::uuid[] WHERE id = $1",
            &[&publication, &w.post],
        )
        .await
        .unwrap();
        imported_manifest(&tx, ids, 1, content).await;
        tx.commit().await.unwrap();
        publication
    };
    let publisher = caller(
        "board-member",
        &[Permissions::PUBLISH_ELECTION_WRITE],
        &[w.label.as_str()],
    );
    let id = waiting_id(design_gate(&w, &publisher, publication).await);
    let (t, e) = (w.tenant.to_string(), w.event.to_string());

    // Another Post's generation: still waiting.
    let other_post = Uuid::new_v4().to_string();
    {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        cancel_for_new_publication(&tx, &publisher, &t, &e, Some(&other_post))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    assert_eq!(w.request(id).await.status, SigningRequestStatus::Waiting);

    // The Post's own generation: cancelled.
    let post = w.post.to_string();
    let cancelled = {
        let mut client = w.pool.get().await.unwrap();
        let tx = client.transaction().await.unwrap();
        let cancelled = cancel_for_new_publication(&tx, &publisher, &t, &e, Some(&post))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        cancelled
    };
    assert_eq!(cancelled, 1);
    assert_eq!(w.request(id).await.status, SigningRequestStatus::Cancelled);
}
