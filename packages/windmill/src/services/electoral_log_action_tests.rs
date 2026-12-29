// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::domain::readiness::evaluate;
use crate::services::electoral_log_pending::{pending_mac, StoredPending};
use electoral_log::messages::statement::{StatementBody, StatementType};
use electoral_log::ElectoralLogMessage;
use uuid::Uuid;
use voting_crypto::RecordDeserialize;

const MAC_KEY: [u8; 32] = [7; 32];
const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
const EVENT: &str = "33f18502-a67c-4853-8333-a58630663559";

fn event() -> EventIdString {
    EventIdString(EVENT.to_string())
}

/// `pending` as the outbox and the waiting table keep it.
fn stored(pending: &PendingStatement, delivery_id: &str) -> StoredPending {
    StoredPending {
        statement: serde_json::to_value(pending).unwrap(),
        scope: pending.scope(),
        created_ms: i64::try_from(electoral_log::timestamp() * 1000).unwrap(),
        mac: Some(pending_mac(&MAC_KEY, delivery_id, pending).unwrap()),
    }
}

/// `pending` as the batch task reads it back.
fn read_back(pending: &PendingStatement) -> Result<PendingStatement> {
    let delivery_id = PendingOrigin::Action.delivery_id();
    PendingStatement::read(
        &pending.reference_event(&delivery_id)?,
        Some(stored(pending, &delivery_id)),
        Some(MAC_KEY),
        electoral_log::timestamp(),
    )
}

/// The entry an administrator's action records, stored later with `board`'s
/// signature, and that administrator's public key.
fn admin_entry(
    board: &SigningKey,
    build: impl FnOnce(&SigningData) -> Result<Message>,
) -> (Message, VerificationKey) {
    let admin = SigningKey::generate().unwrap();
    let pending = PendingStatement::of_action(
        TENANT,
        EVENT,
        MessageDraft::signed_by(&admin, build).unwrap(),
        Some("admin-id".to_string()),
    );
    let sd = SigningData::new(board.clone(), "", board.clone());
    let message = read_back(&pending).unwrap().sign(&sd).unwrap();
    (message, VerificationKey::from_sk(&admin).unwrap())
}

fn published(configuration: Option<PublishedConfiguration>) -> Message {
    let board = SigningKey::generate().unwrap();
    let (message, admin) = admin_entry(&board, |sd| {
        Message::election_published_message(
            event(),
            ElectionIdString(Some("election".to_string())),
            BallotPublicationIdString("publication".to_string()),
            configuration,
            sd,
            Some("admin-id".to_string()),
            Some("admin".to_string()),
        )
    });
    message
        .verify(&VerificationKey::from_sk(&board).unwrap())
        .unwrap();
    assert_eq!(
        message.sender.pk.to_b64_string().unwrap(),
        admin.to_b64_string().unwrap()
    );
    message
}

#[test]
fn a_signed_configurations_publication_is_one_entry_with_its_manifest_and_designs() {
    let configuration = PublishedConfiguration {
        external_id: "ov-2028".to_string(),
        revision: 3,
        manifest_sha256: "ab".repeat(32),
        design_digests: vec![ConfigurationDesignDigest {
            area: "Post 1".to_string(),
            election: "national".to_string(),
            sha256: "cd".repeat(32),
        }],
    };
    let message = published(Some(configuration.clone()));
    assert!(matches!(
        message.statement.head.kind,
        StatementType::ElectionPublish
    ));
    match &message.statement.body {
        StatementBody::ElectionPublishWithConfiguration(election, publication, logged) => {
            assert_eq!(election.0.as_deref(), Some("election"));
            assert_eq!(publication.0, "publication");
            assert_eq!(logged, &configuration);
        }
        other => panic!("unexpected body {other:?}"),
    }
    assert_eq!(message.user_id.as_deref(), Some("admin-id"));
    assert_eq!(message.username.as_deref(), Some("admin"));
    assert_eq!(message.election_id.as_deref(), Some("election"));

    let stored = ElectoralLogMessage::try_from(&message).unwrap();
    assert_eq!(stored.statement_kind, "ElectionPublish");
    let read = Message::record_deserialize(&stored.message).unwrap();
    assert!(matches!(
        read.statement.body,
        StatementBody::ElectionPublishWithConfiguration(_, _, logged) if logged == configuration
    ));
}

#[test]
fn a_publication_without_a_package_names_no_configuration() {
    let message = published(None);
    assert!(matches!(
        message.statement.head.kind,
        StatementType::ElectionPublish
    ));
    assert!(matches!(
        message.statement.body,
        StatementBody::ElectionPublish(..)
    ));
}

#[test]
fn a_statement_with_a_writer_of_its_own_is_never_an_actions_entry() {
    let draft = MessageDraft::of_the_system(|sd| {
        Message::electoral_log_checkpoint_message(
            event(),
            ElectoralLogCheckpointV2 {
                log_uid: Uuid::new_v4().to_string(),
                tree_size: 1,
                root: "00".repeat(32),
                reason: ElectoralLogCheckpointReason::Periodic,
            },
            sd,
        )
    })
    .unwrap();
    let pending = PendingStatement::of_action(TENANT, EVENT, draft, None);
    assert!(pending
        .check_before_writing(&PendingOrigin::Action.delivery_id())
        .is_err());
    assert!(read_back(&pending).is_err());
}

#[test]
fn an_entry_of_another_event_is_refused_before_it_is_written() {
    let draft = MessageDraft::of_the_system(|sd| {
        Message::keygen_message(
            EventIdString(Uuid::new_v4().to_string()),
            sd,
            None,
            None,
            None,
        )
    })
    .unwrap();
    assert!(PendingStatement::of_action(TENANT, EVENT, draft, None)
        .check_before_writing(&PendingOrigin::Action.delivery_id())
        .is_err());
}

#[test]
fn an_entry_recorded_once_keeps_its_delivery_id_in_its_log_only() {
    let once = |scope: &str, key: &str| PendingOrigin::Action.delivery_id_once(scope, key);
    assert_eq!(
        once("tenant/one", "report:1"),
        once("tenant/one", "report:1")
    );
    assert_ne!(
        once("tenant/one", "report:1"),
        once("tenant/one", "report:2")
    );
    assert_ne!(
        once("tenant/one", "report:1"),
        once("tenant/two", "report:1")
    );
}

#[test]
fn each_once_only_entry_is_named_by_what_it_records() {
    assert_eq!(
        approval_matrix_key(3, &"ab".repeat(32)),
        format!("approval-matrix:3:{}", "ab".repeat(32))
    );
    assert_eq!(
        configuration_package_key(&ConfigurationPackageDetails {
            action: ConfigurationPackageAction::Imported,
            external_id: "ov-2028".to_string(),
            revision: 4,
            manifest_sha256: "cd".repeat(32),
            design_digests: vec![],
        }),
        format!("configuration-package:ov-2028:4:{}", "cd".repeat(32))
    );
    assert_eq!(
        report_generated_key(&ReportGeneratedDetails {
            report_type: "ACTIVITY_LOGS".to_string(),
            document_id: None,
            report_manifest_sha256: "ef".repeat(32),
            external_id: "ov-2028".to_string(),
            revision: 4,
            manifest_sha256: "cd".repeat(32),
        }),
        format!("report-generated:{}", "ef".repeat(32))
    );
}

#[test]
fn a_monitoring_change_is_named_by_its_generation_and_content() {
    let key = |generation: u64, mode: MonitoringDashboardMode| {
        monitoring_config_key(&MonitoringConfigChangeDetails {
            origin: MonitoringConfigOrigin::Editor,
            preset: None,
            mode,
            generation,
            revisions: vec![],
        })
        .unwrap()
    };
    let saved = key(7, MonitoringDashboardMode::Configured);
    assert!(saved.starts_with("monitoring-config:7:"), "{saved}");
    assert_eq!(saved, key(7, MonitoringDashboardMode::Configured));
    assert_ne!(saved, key(7, MonitoringDashboardMode::Legacy));
    assert_ne!(saved, key(8, MonitoringDashboardMode::Configured));
}

fn passed() -> ReadinessReport {
    let mut report = evaluate(
        serde_json::from_value(crate::domain::readiness::tests::evidence()).unwrap(),
        "2026-10-14T10:00:00Z".into(),
    );
    report.log_entry_id = Some(Uuid::new_v4().to_string());
    report
}

fn operator() -> AuditActor {
    AuditActor {
        user_id: Some("admin-id".into()),
        username: Some("admin".into()),
        role: Some("admin-user".into()),
    }
}

/// The entry of a readiness check, signed with a new board key.
fn verified(report: &ReadinessReport, actor: &AuditActor) -> Result<Message> {
    let board = SigningKey::generate()?;
    let message = readiness_verified_message(
        event(),
        report,
        actor,
        &SigningData::new(board.clone(), "", board.clone()),
    )?;
    message.verify(&VerificationKey::from_sk(&board)?)?;
    Ok(message)
}

fn audit(message: &Message) -> AuditLogEntry {
    match &message.statement.body {
        StatementBody::Audit(entry) => entry.clone(),
        other => panic!("Expected an audit entry, got {other:?}"),
    }
}

#[test]
fn a_check_a_person_runs_is_their_user_entry() {
    let report = passed();
    let message = verified(&report, &operator()).unwrap();
    assert_eq!(message.statement.head.event_type, StatementEventType::USER);
    assert_eq!(message.user_id.as_deref(), Some("admin-id"));
    assert_eq!(message.username.as_deref(), Some("admin"));
    let entry = audit(&message);
    assert_eq!(entry.kind, AuditStatementKind::ReadinessVerified);
    assert_eq!(entry.event_type, StatementEventType::USER);
    assert_eq!(&entry.entry_id, report.log_entry_id.as_ref().unwrap());
    let details: serde_json::Value = serde_json::from_str(&entry.details_json).unwrap();
    assert_eq!(details["report"], serde_json::to_value(&report).unwrap());
    assert_eq!(details["actor"], serde_json::to_value(operator()).unwrap());
}

#[test]
fn a_check_without_a_person_is_a_system_entry() {
    let message = verified(&passed(), &AuditActor::default()).unwrap();
    assert_eq!(
        message.statement.head.event_type,
        StatementEventType::SYSTEM
    );
    assert_eq!(audit(&message).event_type, StatementEventType::SYSTEM);
    assert!(message.user_id.is_none());
}

#[test]
fn failed_or_unidentified_reports_are_never_recorded() {
    let mut failed = passed();
    failed.evidence.official.ballot_count = 1;
    let failed = ReadinessReport {
        log_entry_id: Some(Uuid::new_v4().to_string()),
        ..evaluate(failed.evidence, failed.checked_at)
    };
    assert!(!failed.passed);
    assert!(verified(&failed, &operator()).is_err());
    let mut forged = failed.clone();
    forged.passed = true;
    assert!(verified(&forged, &operator()).is_err());
    let unidentified = ReadinessReport {
        log_entry_id: None,
        ..passed()
    };
    assert!(verified(&unidentified, &operator()).is_err());
}
