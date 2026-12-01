// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The certified census receipt a configuration package import records for
//! each event of an official + ERT pair: one per event, from that event's own
//! census member and the digest the signed package declares for it.
//! Synthetic data only.

#[path = "support/event_database.rs"]
mod event_database;
#[path = "support/schema.rs"]
mod schema;

use std::collections::BTreeMap;

use deadpool_postgres::Transaction;
use event_database::{run, EventDatabase};
use serde_json::json;
use uuid::Uuid;
use windmill::postgres::voter_import::{latest_voter_import, stage_voter_import_receipt};
use windmill::services::electoral_log_board::create_protocol_manager_keys;
use windmill::services::import::import_election_event::package_census_receipt;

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

fn counts(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
    pairs
        .iter()
        .map(|(area, n)| ((*area).to_string(), *n))
        .collect()
}

#[test]
fn each_event_of_the_pair_has_its_own_certified_census_receipt() {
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

        // Each member's census, as the import reads it: its own bytes' digest,
        // the digest the signed package declares for it, its voters by area.
        let official_digest = "0a".repeat(32);
        let ert_digest = "0b".repeat(32);
        let official_receipt = stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &official_id,
            None,
            package_census_receipt(
                "package-document",
                OFFICIAL_MEMBER,
                official_digest.clone(),
                Some(official_digest.clone()),
                counts(&[("Area A", 3), ("Area B", 2)]),
            ),
        )
        .await
        .unwrap();
        let ert_receipt = stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &ert_id,
            None,
            package_census_receipt(
                "package-document",
                ERT_MEMBER,
                ert_digest.clone(),
                Some(ert_digest.clone()),
                counts(&[("Area A", 1)]),
            ),
        )
        .await
        .unwrap();
        assert_ne!(official_receipt.import_id, ert_receipt.import_id);

        // Each event reads back its own receipt, never the other's.
        let read_official = latest_voter_import(&tx, &tenant_id, &official_id)
            .await
            .unwrap()
            .expect("the official receipt");
        let read_ert = latest_voter_import(&tx, &tenant_id, &ert_id)
            .await
            .unwrap()
            .expect("the ERT receipt");
        assert_eq!(read_official.file_name, OFFICIAL_MEMBER);
        assert_eq!(read_official.sha256, official_digest);
        assert_eq!(
            read_official.counts_by_area,
            counts(&[("Area A", 3), ("Area B", 2)])
        );
        assert_eq!(read_ert.file_name, ERT_MEMBER);
        assert_eq!(read_ert.sha256, ert_digest);
        assert_eq!(read_ert.counts_by_area, counts(&[("Area A", 1)]));
        // Both certified by the signed package's digests, not by the bytes alone.
        assert!(read_official.is_certified());
        assert!(read_ert.is_certified());

        // A census the package declares no digest for is never certified.
        let unsigned = package_census_receipt(
            "package-document",
            OFFICIAL_MEMBER,
            official_digest.clone(),
            None,
            counts(&[("Area A", 3)]),
        );
        assert!(!unsigned.is_certified());
        let tampered = package_census_receipt(
            "package-document",
            ERT_MEMBER,
            "0c".repeat(32),
            Some(ert_digest.clone()),
            counts(&[("Area A", 1)]),
        );
        assert!(!tampered.is_certified());

        // Recording the official census again (a re-import) changes nothing
        // for the ERT event, and the official event still reads its own.
        stage_voter_import_receipt(
            &tx,
            &tenant_id,
            &official_id,
            None,
            package_census_receipt(
                "package-document",
                OFFICIAL_MEMBER,
                official_digest.clone(),
                Some(official_digest.clone()),
                counts(&[("Area A", 3), ("Area B", 2)]),
            ),
        )
        .await
        .unwrap();
        let again_ert = latest_voter_import(&tx, &tenant_id, &ert_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again_ert.import_id, read_ert.import_id);
        let again_official = latest_voter_import(&tx, &tenant_id, &official_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again_official.file_name, OFFICIAL_MEMBER);
        assert_eq!(again_official.sha256, official_digest);
        tx.commit().await.unwrap();

        // Readiness reads the receipts in a read-only transaction and writes
        // nothing: no receipt is added for either event.
        let outbox = |client: &deadpool_postgres::Client| {
            let tenant = tenant;
            async move {
                client
                    .query_one(
                        "SELECT count(*) FROM sequent_backend.audit_log_outbox WHERE tenant_id = $1",
                        &[&tenant],
                    )
                    .await
                    .unwrap()
                    .get::<_, i64>(0)
            }
        };
        let before = outbox(&client).await;
        let read_only = client
            .build_transaction()
            .read_only(true)
            .start()
            .await
            .unwrap();
        for event_id in [&official_id, &ert_id] {
            assert!(latest_voter_import(&read_only, &tenant_id, event_id)
                .await
                .unwrap()
                .unwrap()
                .is_certified());
        }
        read_only.rollback().await.unwrap();
        assert_eq!(outbox(&client).await, before);
    });
}
