// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The census receipts of a package import: the official event and its
//! final test are certified by the import itself, and readiness passes their
//! voter check; the ERT event's receipt is rehearsal-only, strict production
//! readiness never reads it, and it binds only to its own ERT event, package
//! and roster. Synthetic data only.

#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/schema.rs"]
mod schema;

use std::collections::BTreeMap;

use deadpool_postgres::Transaction;
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::{AuditLogEntry, AuditStatementKind, EventIdString};
use electoral_log::messages::statement::{StatementEventType, StatementLogType};
use electoral_log::ports::ElectoralLogStore;
use electoral_log::{ElectoralLogMessage, LogEntry};
use event_database::{run, EventDatabase};
use sequent_core::election_config::companion::{CompanionCensus, CompanionEvent, CompanionRole};
use sequent_core::election_config::manifest::{sha256_hex, Manifest};
use sequent_core::election_config::package_verify::{
    CertificateIdentity, VerificationScheme, VerifiedPackage,
};
use sequent_core::services::keycloak::get_event_realm;
use sequent_core::types::keycloak::AREA_ID_ATTR_NAME;
use sequent_core::types::voter_import::VotersImportedEvidence;
use serde_json::json;
use uuid::Uuid;
use windmill::domain::readiness::{
    CheckKind, EventRole, FindingCode, ReadinessReport, RehearsalComparison,
};
use windmill::postgres::configuration_packages::record_import;
use windmill::postgres::voter_import::{
    latest_rehearsal_voter_import, latest_voter_import, stage_voter_import_receipt,
};
use windmill::services::audit_log::AuditActor;
use windmill::services::electoral_log_board::{
    create_protocol_manager_keys, get_board_signing_key,
};
use windmill::services::import::configuration_package::PackageMember;
use windmill::services::import::import_election_event::{
    certify_package_census, package_census_receipt, PackageCensus,
};
use windmill::services::readiness::{
    rehearsal_census_side, rehearsal_receipt_binds, rehearsal_receipt_scope,
    strict_receipt_accepted, verify,
};

const OFFICIAL_MEMBER: &str = "export_voters-e1.csv";
const ERT_MEMBER: &str = "ert_census-e1.csv";

async fn event(tx: &Transaction<'_>, tenant: Uuid, event: Uuid, db: &EventDatabase) {
    tx.execute(
        "INSERT INTO sequent_backend.election_event (id, tenant_id, encryption_protocol, status, bulletin_board_reference) VALUES ($1, $2, 'RSA256', '{}'::jsonb, $3)",
        &[&event, &tenant, &json!({"id": 1, "database_name": db.board, "is_archived": false})],
    )
    .await
    .unwrap();
    create_protocol_manager_keys(tx, &tenant.to_string(), &event.to_string(), &db.board)
        .await
        .unwrap();
}

async fn outbox_count(client: &deadpool_postgres::Client, tenant: Uuid) -> i64 {
    client
        .query_one(
            "SELECT count(*) FROM sequent_backend.audit_log_outbox WHERE tenant_id = $1",
            &[&tenant],
        )
        .await
        .unwrap()
        .get(0)
}

fn counts(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
    pairs
        .iter()
        .map(|(area, n)| ((*area).to_string(), *n))
        .collect()
}

#[test]
fn a_rehearsal_receipt_never_substitutes_for_independent_certification() {
    run(async {
        std::env::set_var("MASTER_SECRET", "5a".repeat(32));
        let pool = schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let tenant = Uuid::new_v4();
        let (official, ert) = (Uuid::new_v4(), Uuid::new_v4());
        let official_db = EventDatabase::create(tenant, official).await;
        let ert_db = EventDatabase::create(tenant, ert).await;
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("receipts-{tenant}")],
        )
        .await
        .unwrap();
        event(&tx, tenant, official, &official_db).await;
        event(&tx, tenant, ert, &ert_db).await;
        let (tenant_id, official_id, ert_id) =
            (tenant.to_string(), official.to_string(), ert.to_string());
        let manifest = "ab".repeat(32);
        let official_digest = "0a".repeat(32);
        let ert_digest = "0b".repeat(32);
        let declared = CompanionCensus {
            member: ERT_MEMBER.to_string(),
            sha256: ert_digest.clone(),
        };
        let ert_scope = rehearsal_receipt_scope(&ert_id, &manifest, ERT_MEMBER, &ert_digest);
        let ert_census = || {
            package_census_receipt(
                "package-document",
                ERT_MEMBER,
                ert_digest.clone(),
                Some(ert_digest.clone()),
                counts(&[("Area A", 1)]),
            )
        };

        // The official event's independent certified import (the integrity
        // procedure's receipt), and the ERT event's rehearsal-only receipt.
        stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &official_id,
            None,
            None,
            package_census_receipt(
                "certified-voter-file",
                OFFICIAL_MEMBER,
                official_digest.clone(),
                Some(official_digest.clone()),
                counts(&[("Area A", 3), ("Area B", 2)]),
            ),
        )
        .await
        .unwrap();
        stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &ert_id,
            None,
            Some(&ert_scope),
            ert_census(),
        )
        .await
        .unwrap();

        // Strict production evidence: the official event's own independent
        // receipt; the ERT event has none, its rehearsal receipt is not one.
        let strict_official = latest_voter_import(&tx, &tenant_id, &official_id)
            .await
            .unwrap()
            .expect("the official event's independent receipt");
        assert_eq!(strict_official.file_name, OFFICIAL_MEMBER);
        assert!(strict_official.is_certified());
        assert!(latest_voter_import(&tx, &tenant_id, &ert_id)
            .await
            .unwrap()
            .is_none());

        // The statement as staged, which is what the electoral log signs:
        // readiness judges the rehearsal receipt by its signed statement only.
        let signed = |event: Uuid| {
            let tx = &tx;
            async move {
                tx.query_one(
                    "SELECT details FROM sequent_backend.audit_log_outbox
                     WHERE election_event_id = $1 AND statement_kind = 'VotersImported'
                     ORDER BY seq DESC LIMIT 1",
                    &[&event],
                )
                .await
                .unwrap()
                .get::<_, serde_json::Value>(0)
            }
        };
        let ert_signed = signed(ert).await;
        let official_signed = signed(official).await;
        let binds = |details: &serde_json::Value,
                     event: &str,
                     manifest: &str,
                     role: Option<CompanionRole>,
                     declared: Option<&CompanionCensus>| {
            rehearsal_receipt_binds(details, event, manifest, role, declared)
        };
        assert!(binds(
            &ert_signed,
            &ert_id,
            &manifest,
            Some(CompanionRole::Rehearsal),
            Some(&declared)
        ));
        let other_manifest = "cd".repeat(32);
        let other_member = CompanionCensus {
            member: OFFICIAL_MEMBER.to_string(),
            sha256: ert_digest.clone(),
        };
        let other_digest = CompanionCensus {
            member: ERT_MEMBER.to_string(),
            sha256: "0c".repeat(32),
        };
        // Pair negatives: not the official event, not a final test or an
        // unrecorded role, not another package or roster, not undeclared.
        for (event, manifest, role, declared) in [
            (
                official_id.as_str(),
                manifest.as_str(),
                Some(CompanionRole::Rehearsal),
                Some(&declared),
            ),
            (ert_id.as_str(), manifest.as_str(), None, Some(&declared)),
            (
                ert_id.as_str(),
                manifest.as_str(),
                Some(CompanionRole::FinalTest),
                Some(&declared),
            ),
            (
                ert_id.as_str(),
                other_manifest.as_str(),
                Some(CompanionRole::Rehearsal),
                Some(&declared),
            ),
            (
                ert_id.as_str(),
                manifest.as_str(),
                Some(CompanionRole::Rehearsal),
                Some(&other_member),
            ),
            (
                ert_id.as_str(),
                manifest.as_str(),
                Some(CompanionRole::Rehearsal),
                Some(&other_digest),
            ),
            (
                ert_id.as_str(),
                manifest.as_str(),
                Some(CompanionRole::Rehearsal),
                None,
            ),
        ] {
            assert!(
                !binds(&ert_signed, event, manifest, role, declared),
                "{event} {role:?}"
            );
        }
        // Tampered or missing signed scope, and a signed roster that is not
        // the declared one, never bind.
        let tampered = |edit: &dyn Fn(&mut serde_json::Value)| {
            let mut details = ert_signed.clone();
            edit(&mut details);
            binds(
                &details,
                &ert_id,
                &manifest,
                Some(CompanionRole::Rehearsal),
                Some(&declared),
            )
        };
        assert!(!tampered(&|d| {
            d.as_object_mut().unwrap().remove("rehearsal");
        }));
        for (key, value) in [
            ("purpose", "official"),
            ("event_class", "ftl"),
            ("event_id", official_id.as_str()),
            ("manifest_sha256", other_manifest.as_str()),
            ("census_member", OFFICIAL_MEMBER),
            ("census_sha256", "0c0c"),
        ] {
            assert!(
                !tampered(&|d| d["rehearsal"][key] = serde_json::json!(value)),
                "{key}"
            );
        }
        assert!(!tampered(
            &|d| d["rehearsal"]["extra"] = serde_json::json!(true)
        ));
        assert!(!tampered(
            &|d| d["sha256"] = serde_json::json!("0c".repeat(32))
        ));
        assert!(!tampered(
            &|d| d["file_name"] = serde_json::json!(OFFICIAL_MEMBER)
        ));
        assert!(!tampered(
            &|d| d["declared_sha256"] = serde_json::Value::Null
        ));

        // Substituted strict evidence: strict production accepts only a
        // signed statement without a rehearsal scope.
        assert!(strict_receipt_accepted(Some(&official_signed)));
        assert!(!strict_receipt_accepted(Some(&ert_signed)));
        assert!(!strict_receipt_accepted(None));
        // The official receipt's signed statement carries no scope at all, so
        // nothing about it binds as rehearsal evidence either.
        assert!(!binds(
            &official_signed,
            &ert_id,
            &manifest,
            Some(CompanionRole::Rehearsal),
            Some(&declared)
        ));

        // Only the ERT side of the signed Official vs ERT pair may read it.
        for comparison in [
            RehearsalComparison::OfficialErt,
            RehearsalComparison::ErtStl,
            RehearsalComparison::OfficialStl,
        ] {
            for role in [
                EventRole::Official,
                EventRole::Ert,
                EventRole::Stl,
                EventRole::Tested,
            ] {
                assert_eq!(
                    rehearsal_census_side(comparison, role),
                    comparison == RehearsalComparison::OfficialErt && role == EventRole::Ert,
                    "{comparison:?} {role:?}"
                );
            }
        }

        // A rehearsal-scoped receipt planted on the official event is still
        // never its strict evidence: the independent receipt stays.
        stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &official_id,
            None,
            Some(&ert_scope),
            ert_census(),
        )
        .await
        .unwrap();
        let still = latest_voter_import(&tx, &tenant_id, &official_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(still.import_id, strict_official.import_id);

        // Importing the ERT census again changes nothing for the official
        // event, and the newest ERT receipt still binds.
        stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &ert_id,
            None,
            Some(&ert_scope),
            ert_census(),
        )
        .await
        .unwrap();
        let again = signed(ert).await;
        assert!(rehearsal_receipt_binds(
            &again,
            &ert_id,
            &manifest,
            Some(CompanionRole::Rehearsal),
            Some(&declared)
        ));
        assert_eq!(
            latest_voter_import(&tx, &tenant_id, &official_id)
                .await
                .unwrap()
                .unwrap()
                .import_id,
            strict_official.import_id
        );
        tx.commit().await.unwrap();

        // Readiness reads them in a read-only transaction and writes nothing.
        let before = outbox_count(&client, tenant).await;
        let read_only = client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .unwrap();
        assert!(latest_voter_import(&read_only, &tenant_id, &official_id)
            .await
            .unwrap()
            .unwrap()
            .is_certified());
        assert!(latest_voter_import(&read_only, &tenant_id, &ert_id)
            .await
            .unwrap()
            .is_none());
        assert!(
            latest_rehearsal_voter_import(&read_only, &tenant_id, &ert_id)
                .await
                .unwrap()
                .is_some()
        );
        read_only.rollback().await.unwrap();
        assert_eq!(outbox_count(&client, tenant).await, before);
    });
}

/// The census file of the package, as its import reads it.
const CENSUS: &[u8] = b"username,area_name\nada,Area A\nbob,Area A\ncarla,Area B\n";
/// Another file with the same voters by area.
const OTHER_CENSUS: &[u8] = b"username,area_name\ndan,Area A\neve,Area A\nfay,Area B\n";
const AREAS: [&str; 2] = ["Area A", "Area B"];

fn identity(subject: &str, byte: &str) -> CertificateIdentity {
    CertificateIdentity {
        subject: subject.into(),
        issuer: "CN=Fixture CA".into(),
        serial: byte.into(),
        fingerprint_sha256: byte.repeat(32),
        spki_sha256: byte.repeat(32),
    }
}

/// A verified package of configuration `external_id` whose event zip carries
/// `census` as its census member, declaring a final test and, when given, an
/// ERT census.
fn package(external_id: &str, census: &[u8], ert: Option<&CompanionCensus>) -> VerifiedPackage {
    let companion = |role: CompanionRole, census: Option<&CompanionCensus>| CompanionEvent {
        role,
        external_id: format!("{external_id}{}", role.external_id_suffix()),
        display_name_suffix: role.display_name_suffix().map(str::to_string),
        census: census.cloned(),
    };
    let mut companions = vec![companion(CompanionRole::FinalTest, None)];
    if let Some(ert) = ert {
        companions.push(companion(CompanionRole::Rehearsal, Some(ert)));
    }
    let manifest: Manifest = serde_json::from_value(json!({
        "format": "sequent.configuration-manifest/1",
        "configuration": {"external_id": external_id, "name": "Election", "revision": 1, "previous": null},
        "content_sha256": "cd".repeat(32),
        "content": {
            "files": [{
                "path": "official_election_setup.zip", "size": 1, "sha256": "ee".repeat(32),
                "members": [{"path": OFFICIAL_MEMBER, "size": census.len(), "sha256": sha256_hex(census)}]
            }],
            "ballot_designs": AREAS.iter().map(|area| json!({
                "area": area, "election": "post", "version": 1, "sha256": "dd".repeat(32)
            })).collect::<Vec<_>>(),
            "reports": [],
            "companion_events": companions
        },
        "approvals": [],
        "produced": {"at": "2026-10-17T00:00:00Z", "custodian": "Custodian", "key_label": "configuration", "producer": {}}
    }))
    .unwrap();
    VerifiedPackage {
        scheme: VerificationScheme::Certificate,
        manifest_sha256: sha256_hex(&manifest.to_bytes().unwrap()),
        manifest,
        signer: identity("CN=Fixture signer", "22"),
        approvers: vec![identity("CN=Fixture approver", "11")],
        members: vec![],
        signer_id: None,
        approver_ids: vec![],
    }
}

fn importer() -> AuditActor {
    AuditActor {
        user_id: Some("admin-id".into()),
        username: Some("ada".into()),
        role: None,
    }
}

/// An event a package import created from `package` as `member`: its row,
/// its electoral log, areas with UUIDs of its own and, in its realm, the
/// voters of `census` (username, area name).
async fn imported_event(
    tx: &Transaction<'_>,
    keycloak: &deadpool_postgres::Client,
    tenant: Uuid,
    package: &VerifiedPackage,
    member: PackageMember,
    census: &[(&str, &str)],
) -> (Uuid, EventDatabase) {
    let id = Uuid::new_v4();
    let db = EventDatabase::create(tenant, id).await;
    event(tx, tenant, id, &db).await;
    let mut area_ids = BTreeMap::new();
    for name in AREAS {
        let area = Uuid::new_v4();
        tx.execute(
            "INSERT INTO sequent_backend.area (id, tenant_id, election_event_id, name) VALUES ($1, $2, $3, $4)",
            &[&area, &tenant, &id, &name],
        )
        .await
        .unwrap();
        area_ids.insert(name, area.to_string());
    }
    record_import(
        tx,
        &tenant.to_string(),
        &id.to_string(),
        package,
        &member.chain_key(&package.manifest).unwrap(),
    )
    .await
    .unwrap();
    let realm = id.to_string();
    keycloak
        .execute(
            "INSERT INTO realm VALUES ($1, $2)",
            &[
                &realm,
                &get_event_realm(&tenant.to_string(), &id.to_string()),
            ],
        )
        .await
        .unwrap();
    for (username, area) in census {
        let user = format!("{id}-{username}");
        keycloak
            .execute(
                "INSERT INTO user_entity VALUES ($1, $2, NULL)",
                &[&user, &realm],
            )
            .await
            .unwrap();
        keycloak
            .execute(
                "INSERT INTO user_attribute VALUES ($1, $2, $3)",
                &[&user, &AREA_ID_ATTR_NAME, &area_ids[area]],
            )
            .await
            .unwrap();
    }
    (id, db)
}

/// What the import certifies once its voters are in, signed onto the event's
/// log as the audit outbox delivers it.
async fn certify(
    tx: &Transaction<'_>,
    tenant: Uuid,
    (event, db): &(Uuid, EventDatabase),
    package: &VerifiedPackage,
    member: PackageMember,
    census: &[u8],
) -> VotersImportedEvidence {
    let (tenant_id, event_id) = (tenant.to_string(), event.to_string());
    let receipt = certify_package_census(
        tx,
        &tenant_id,
        &event_id,
        Some(&importer()),
        PackageCensus {
            member,
            manifest: &package.manifest,
            manifest_sha256: &package.manifest_sha256,
            document_id: "package-document",
            file_name: OFFICIAL_MEMBER,
            sha256: sha256_hex(census),
            counts_by_area: counts(&[("Area A", 2), ("Area B", 1)]),
        },
    )
    .await
    .unwrap();
    let details: serde_json::Value = tx
        .query_one(
            "SELECT details FROM sequent_backend.audit_log_outbox WHERE id = $1",
            &[&Uuid::parse_str(&receipt.import_id).unwrap()],
        )
        .await
        .unwrap()
        .get(0);
    assert!(details.get("rehearsal").is_none());
    let key = get_board_signing_key(tx, &tenant_id, Some(&event_id), &db.board)
        .await
        .unwrap();
    let message = Message::audit_message(
        EventIdString(event_id),
        AuditLogEntry {
            kind: AuditStatementKind::VotersImported,
            event_type: StatementEventType::USER,
            log_type: StatementLogType::INFO,
            description: "Imported 3 voters".into(),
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
    let entry = LogEntry {
        delivery_id: format!("audit:{}", receipt.import_id),
        message: ElectoralLogMessage::try_from(&message).unwrap(),
    };
    db.store
        .append(&db.board, &mut [entry].into_iter().map(Ok))
        .await
        .unwrap();
    receipt
}

fn voter_findings(report: &ReadinessReport) -> Vec<(FindingCode, EventRole)> {
    let check = report
        .checks
        .iter()
        .find(|check| check.kind == CheckKind::CertifiedVoters)
        .unwrap();
    assert_eq!(check.passed, check.findings.is_empty());
    check
        .findings
        .iter()
        .map(|finding| (finding.code, finding.event))
        .collect()
}

#[test]
fn a_package_imported_official_event_and_final_test_pass_the_certified_voter_check() {
    run(async {
        std::env::set_var("MASTER_SECRET", "5a".repeat(32));
        let pool = schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let database: String = client
            .query_one("SELECT current_database()", &[])
            .await
            .unwrap()
            .get(0);
        // The census is read through the Keycloak pool, from tables of this
        // binary's own database.
        std::env::set_var("KEYCLOAK_DB__DBNAME", database);
        client
            .batch_execute(
                "CREATE TABLE IF NOT EXISTS realm (id text PRIMARY KEY, name text UNIQUE);
                 CREATE TABLE IF NOT EXISTS user_entity (id text PRIMARY KEY, realm_id text, service_account_client_link text);
                 CREATE TABLE IF NOT EXISTS user_attribute (user_id text, name text, value text);",
            )
            .await
            .unwrap();
        let keycloak = windmill::services::database::get_keycloak_pool()
            .await
            .get()
            .await
            .unwrap();
        let tenant = Uuid::new_v4();
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("pair-{tenant}")],
        )
        .await
        .unwrap();
        let voters = [("ada", "Area A"), ("bob", "Area A"), ("carla", "Area B")];
        let paired = package("pair-2028", CENSUS, None);
        let final_test_member = PackageMember::Companion(CompanionRole::FinalTest);
        let official = imported_event(
            &tx,
            &keycloak,
            tenant,
            &paired,
            PackageMember::Official,
            &voters,
        )
        .await;
        let final_test =
            imported_event(&tx, &keycloak, tenant, &paired, final_test_member, &voters).await;
        let (tenant_id, official_id, final_test_id) = (
            tenant.to_string(),
            official.0.to_string(),
            final_test.0.to_string(),
        );

        // Without the import's own receipts, the reported failure.
        let report = verify(&tx, &tenant_id, &official_id, &final_test_id, &importer())
            .await
            .unwrap();
        assert!(voter_findings(&report)
            .contains(&(FindingCode::VoterImportMissing, EventRole::Official)));

        // Each event certified by the import of the same package census: a
        // strict receipt with the signed package's declared digest.
        let official_receipt = certify(
            &tx,
            tenant,
            &official,
            &paired,
            PackageMember::Official,
            CENSUS,
        )
        .await;
        let final_test_receipt =
            certify(&tx, tenant, &final_test, &paired, final_test_member, CENSUS).await;
        for (event, receipt) in [
            (&official_id, &official_receipt),
            (&final_test_id, &final_test_receipt),
        ] {
            assert!(receipt.is_certified());
            assert_eq!(receipt.declared_sha256, Some(sha256_hex(CENSUS)));
            assert_eq!(
                latest_voter_import(&tx, &tenant_id, event).await.unwrap(),
                Some(receipt.clone())
            );
        }

        // The areas have UUIDs of their own in each event; the counts compare
        // by area name, so the voter check passes. Nothing else is ready, so
        // nothing is recorded.
        let report = verify(&tx, &tenant_id, &official_id, &final_test_id, &importer())
            .await
            .unwrap();
        assert_eq!(voter_findings(&report), vec![]);
        assert!(!report.passed);
        assert_eq!(
            report.evidence.official.current_voter_counts,
            counts(&[("Area A", 2), ("Area B", 1)])
        );

        // A final test loaded from another file, even with the same voters by
        // area, still fails the check.
        let other = package("other-2028", OTHER_CENSUS, None);
        let other_test = imported_event(
            &tx,
            &keycloak,
            tenant,
            &other,
            final_test_member,
            &[("dan", "Area A"), ("eve", "Area A"), ("fay", "Area B")],
        )
        .await;
        certify(
            &tx,
            tenant,
            &other_test,
            &other,
            final_test_member,
            OTHER_CENSUS,
        )
        .await;
        let report = verify(
            &tx,
            &tenant_id,
            &official_id,
            &other_test.0.to_string(),
            &importer(),
        )
        .await
        .unwrap();
        assert_eq!(
            voter_findings(&report),
            vec![(FindingCode::VoterFileMismatch, EventRole::Both)]
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn the_ert_census_of_a_package_import_stays_rehearsal_only() {
    run(async {
        std::env::set_var("MASTER_SECRET", "5a".repeat(32));
        let pool = schema::pool().await;
        let mut client = pool.get().await.unwrap();
        let tenant = Uuid::new_v4();
        let ert = Uuid::new_v4();
        let ert_db = EventDatabase::create(tenant, ert).await;
        let tx = client.transaction().await.unwrap();
        tx.execute(
            "INSERT INTO sequent_backend.tenant (id, slug) VALUES ($1, $2)",
            &[&tenant, &format!("ert-{tenant}")],
        )
        .await
        .unwrap();
        event(&tx, tenant, ert, &ert_db).await;
        let declared = CompanionCensus {
            member: ERT_MEMBER.to_string(),
            sha256: "0b".repeat(32),
        };
        let with_ert = package("ert-2028", CENSUS, Some(&declared));
        let (tenant_id, ert_id) = (tenant.to_string(), ert.to_string());
        let receipt = certify_package_census(
            &tx,
            &tenant_id,
            &ert_id,
            Some(&importer()),
            PackageCensus {
                member: PackageMember::Companion(CompanionRole::Rehearsal),
                manifest: &with_ert.manifest,
                manifest_sha256: &with_ert.manifest_sha256,
                document_id: "package-document",
                file_name: ERT_MEMBER,
                sha256: declared.sha256.clone(),
                counts_by_area: counts(&[("Area A", 1)]),
            },
        )
        .await
        .unwrap();
        assert_eq!(receipt.declared_sha256, Some(declared.sha256.clone()));
        assert!(latest_voter_import(&tx, &tenant_id, &ert_id)
            .await
            .unwrap()
            .is_none());
        let (rehearsal, scope) = latest_rehearsal_voter_import(&tx, &tenant_id, &ert_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(rehearsal, receipt);
        assert_eq!(
            scope,
            rehearsal_receipt_scope(
                &ert_id,
                &with_ert.manifest_sha256,
                ERT_MEMBER,
                &declared.sha256
            )
        );
        tx.rollback().await.unwrap();
    });
}
