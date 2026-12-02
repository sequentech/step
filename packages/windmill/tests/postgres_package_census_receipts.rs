// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The ERT event's rehearsal-only census receipt and the official event's
//! independent certification: strict production readiness reads only the
//! latter, and a rehearsal receipt binds only to its own ERT event, package
//! and roster. Synthetic data only.

#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/schema.rs"]
mod schema;

use std::collections::BTreeMap;

use deadpool_postgres::Transaction;
use event_database::{run, EventDatabase};
use sequent_core::election_config::companion::{CompanionCensus, CompanionRole};
use serde_json::json;
use uuid::Uuid;
use windmill::domain::readiness::{EventRole, RehearsalComparison};
use windmill::postgres::voter_import::{
    latest_rehearsal_voter_import, latest_voter_import, stage_voter_import_receipt,
};
use windmill::services::electoral_log_board::create_protocol_manager_keys;
use windmill::services::import::import_election_event::package_census_receipt;
use windmill::services::readiness::{
    rehearsal_census_side, rehearsal_receipt_binds, rehearsal_receipt_scope,
    strict_receipt_accepted,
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
