// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Privacy invariants against the disposable ELECTORAL_LOG_TEST_DATABASE_URL.

use anyhow::Result;
use chrono::{Duration, Utc};
use electoral_log::adapters::ballot_box::{
    AcceptBallot, AcceptOutcome, AcceptReceived, BallotStatus,
};
use electoral_log::adapters::ballot_box_received::{
    ReceiveBallot, ReceiveOutcome, ReceivedSignature,
};
use electoral_log::adapters::postgres::PostgresStore;
use electoral_log::adapters::privacy::{
    BallotIdentity, ForensicNetworkRecord, PrivacyBallotQuery, ReceivedEvidenceKind,
};
use uuid::Uuid;

/// The schema, applied once per test process: applying it while other tests vote
/// takes locks that can deadlock with theirs.
static SCHEMA: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

/// A signer for the ballot box's records.
fn test_signer() -> electoral_log::signer::SharedSigner {
    electoral_log::signer::software(
        voting_crypto::signing::SigningKey::generate().expect("a signing key"),
    )
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn privacy_storage_keeps_identity_private_and_cast_effects_atomic() -> Result<()> {
    let store = PostgresStore::new(std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?)?;
    SCHEMA.get_or_try_init(|| store.initialize()).await?;
    let event = Uuid::new_v4().to_string();
    let election = Uuid::new_v4().to_string();
    let other_election = Uuid::new_v4().to_string();
    let area = Uuid::new_v4().to_string();
    let other_area = Uuid::new_v4().to_string();
    let voter = "private-test-voter".to_owned();
    store.create_ballot_box(&event).await?;
    assert_eq!(
        store.ballot_identity(&event).await?,
        BallotIdentity::VoterId
    );
    store
        .set_ballot_identity(&event, BallotIdentity::Pseudonym)
        .await?;
    assert!(store
        .set_ballot_identity(&event, BallotIdentity::VoterId)
        .await
        .is_err());
    assert_eq!(
        store
            .allocate_voter_pseudonyms(&event, &[voter.clone(), voter.clone()])
            .await?,
        1
    );
    assert_eq!(
        store
            .allocate_voter_pseudonyms(&event, &[voter.clone()])
            .await?,
        0
    );
    let pseudonym = store
        .voter_pseudonym(&event, &voter)
        .await?
        .expect("allocated");
    assert_eq!(
        store.resolve_pseudonym(&event, &pseudonym).await?,
        Some(voter.clone())
    );
    assert!(store
        .participation_for_voters(&event, &[voter.clone()], None)
        .await?
        .is_empty());
    let received = ReceiveBallot {
        election_event_id: &event,
        election_id: &election,
        area_id: &area,
        voter_id: &pseudonym,
        ballot_hash: "encrypted-ballot-hash",
        content: "encrypted-ballot",
        voter_signing_pk: "test-public-key",
        voter_ballot_signature: "test-voter-signature",
    };
    let now = Utc::now();
    let mut attempts = 0;
    let stored = match store
        .receive_ballot(&received, now, |_| {
            attempts += 1;
            Ok(ReceivedSignature {
                ballot_id: if attempts == 1 {
                    pseudonym.clone()
                } else {
                    "AAAA-0001".into()
                },
                key_id: "test-key-id".into(),
                received_signature: "test-box-signature".into(),
            })
        })
        .await?
    {
        ReceiveOutcome::Received(row) => row,
        other => panic!("Unexpected receive outcome: {other:?}"),
    };
    assert_eq!(attempts, 2, "a pseudonym occupies the short-ID namespace");
    assert_eq!(stored.voter_id, pseudonym);
    assert!(matches!(
        store
            .receive_ballot(&received, now, |_| panic!("retry must reuse receipt"))
            .await?,
        ReceiveOutcome::AlreadyReceived(_)
    ));
    let pending = store.pending_received_ballots(&event, 100).await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, ReceivedEvidenceKind::Received);
    assert_eq!(pending[0].kind.as_str(), "received");
    let by_hash = store
        .received_ballots_for_hashes(
            &event,
            &["encrypted-ballot-hash".into(), "absent-hash".into()],
        )
        .await?;
    assert_eq!(by_hash.len(), 1);
    assert_eq!(by_hash[0].ballot_id, stored.ballot_id);
    assert!(store
        .received_ballots_for_hashes(&other_election, &["encrypted-ballot-hash".into()])
        .await?
        .is_empty());
    store.create_ballot_box(&event).await?;
    assert_eq!(
        store.pending_received_ballots(&event, 100).await?.len(),
        1,
        "publication retries retain pending evidence"
    );
    assert!(store.pending_count(&event).await? >= 1);
    assert!(store.events_with_pending_ballots().await?.contains(&event));
    let hash = [7u8; 64];
    let ballot = AcceptBallot {
        election_event_id: &event,
        election_id: &election,
        area_id: &area,
        voter_id: &pseudonym,
        ballot_id: received.ballot_hash,
        format: "hashable-ballot",
        content: received.content,
        voter_signature: None,
        pseudonym_hash: &hash,
        ballot_hash: &hash,
        voting_channel: "ONLINE",
        status: BallotStatus::Valid,
        voter_ip: None,
        voter_country: None,
        username: Some(&pseudonym),
        allowed_votes: 1,
    };
    let cast = AcceptReceived {
        ballot_id: &stored.ballot_id,
        cast_at: now,
        cast_signature: "test-cast-signature",
        cast_receipt_signature: "test-cast-receipt",
    };
    let record = ForensicNetworkRecord {
        election_event_id: &event,
        election_id: Some(&election),
        area_id: Some(&area),
        event_kind: "cast",
        delivery_id: "cast-test",
        pseudonym: &pseudonym,
        ballot_id: Some(&stored.ballot_id),
        ip: "192.0.2.10",
        country: Some("XX"),
        user_agent: Some("synthetic"),
        recorded_at: now,
    };
    let mut leaking = ballot.clone();
    leaking.voter_ip = Some("192.0.2.10");
    let rejected = store
        .accept_received_ballot_with_forensics(&leaking, &cast, &record, &test_signer())
        .await
        .expect_err("network data cannot enter public ballots");
    assert_eq!(
        rejected
            .downcast_ref::<tokio_postgres::Error>()
            .and_then(|e| e.as_db_error())
            .map(|e| e.message()),
        Some("ballot_private_fields_forbidden")
    );
    assert!(store
        .participation_for_voters(&event, &[voter.clone()], None)
        .await?
        .is_empty());
    let records: i64 = store.client().await?.query_one("SELECT count(*) FROM sequent_backend.forensic_network_record WHERE election_event_id = $1::text::uuid", &[&event]).await?.get(0);
    assert_eq!(records, 0, "failed acceptance creates no forensic record");
    let signer = test_signer();
    let (first, second) = tokio::join!(
        store.accept_received_ballot_with_forensics(&ballot, &cast, &record, &signer),
        store.accept_received_ballot_with_forensics(&ballot, &cast, &record, &signer),
    );
    let outcomes = [first?, second?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, AcceptOutcome::Accepted { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| **outcome == AcceptOutcome::DuplicateBallotId)
            .count(),
        1
    );
    assert_eq!(
        store
            .participation_for_voters(&event, &[voter.clone()], Some(&election))
            .await?
            .len(),
        1
    );
    assert!(store
        .participation_for_voters(&event, &[voter.clone()], Some(&other_election))
        .await?
        .is_empty());
    assert_eq!(store.privacy_participation_count(&event, None).await?, 1);
    assert_eq!(
        store.participating_voters(&event, Some(&election)).await?,
        vec![voter.clone()]
    );
    assert!(store
        .participating_voters(&event, Some(&other_election))
        .await?
        .is_empty());
    let mapped = store
        .voters_for_pseudonyms(&event, &[pseudonym.clone(), "ABCD-EFGH".into()])
        .await?;
    assert_eq!(mapped.len(), 1);
    assert_eq!(mapped.get(&pseudonym), Some(&voter));
    assert!(store
        .voters_for_pseudonyms(&other_election, &[pseudonym.clone()])
        .await?
        .is_empty());
    assert_eq!(
        store
            .privacy_participation_count(&event, Some(&election))
            .await?,
        1
    );
    assert_eq!(
        store
            .privacy_participation_count(&event, Some(&other_election))
            .await?,
        0
    );
    assert_eq!(store.refresh_forensic_summary(&event, 100).await?, 1);
    assert_eq!(store.refresh_forensic_summary(&event, 100).await?, 0);
    let summarized: i64 = store.client().await?.query_one("SELECT records FROM sequent_backend.forensic_network_summary WHERE election_event_id = $1::text::uuid AND election_id = $2::text::uuid AND area_id = $3::text::uuid", &[&event, &election, &area]).await?.get(0);
    assert_eq!(summarized, 1);
    let query = PrivacyBallotQuery {
        event: &event,
        area: &area,
        election: Some(&election),
        elections: None,
        prefix: None,
        before: None,
        limit: 10,
    };
    let page = store.privacy_ballot_page(&query).await?;
    assert_eq!(page.ballots.len(), 1);
    assert_eq!(page.ballots[0].pseudonym, pseudonym);
    assert_eq!(page.ballots[0].ballot_id, "AAAA-0001");
    assert_eq!(
        store
            .privacy_ballot_page(&PrivacyBallotQuery {
                prefix: Some("AAAA"),
                ..query.clone()
            })
            .await?
            .match_count,
        Some(1)
    );
    assert_eq!(
        store
            .privacy_ballot_page(&PrivacyBallotQuery {
                prefix: Some(&pseudonym[..2]),
                ..query.clone()
            })
            .await?
            .match_count,
        Some(1)
    );
    let forbidden_elections = [other_election.clone()];
    assert!(store
        .privacy_ballot_page(&PrivacyBallotQuery {
            election: None,
            elections: Some(&forbidden_elections),
            ..query.clone()
        })
        .await?
        .ballots
        .is_empty());
    assert_eq!(
        store
            .privacy_ballot_count(&event, &area, None, Some(&forbidden_elections))
            .await?,
        0
    );
    assert!(store
        .privacy_ballot_page(&PrivacyBallotQuery {
            area: &other_area,
            ..query
        })
        .await?
        .ballots
        .is_empty());
    assert!(store
        .privacy_ballot_details(&event, &other_area, Some(&election), &stored.ballot_id)
        .await?
        .is_none());
    let ids = pending.iter().map(|entry| entry.id).collect::<Vec<_>>();
    assert_eq!(
        store.remove_pending_received(&other_election, &ids).await?,
        0
    );
    assert_eq!(store.remove_pending_received(&event, &ids).await?, 1);
    assert_eq!(store.remove_pending_received(&event, &ids).await?, 0);
    // A vote cast directly, not from a received ballot, with its network data
    // kept apart: the forensic record must name the cast ballot.
    let direct_voter = "private-test-voter-direct".to_owned();
    store
        .allocate_voter_pseudonyms(&event, std::slice::from_ref(&direct_voter))
        .await?;
    let direct_pseudonym = store
        .voter_pseudonym(&event, &direct_voter)
        .await?
        .expect("allocated");
    let direct_ballot_id = Uuid::new_v4().simple().to_string();
    let direct = AcceptBallot {
        voter_id: &direct_pseudonym,
        ballot_id: &direct_ballot_id,
        username: Some(&direct_pseudonym),
        ..ballot.clone()
    };
    let direct_record = ForensicNetworkRecord {
        delivery_id: "cast-direct-test",
        pseudonym: &direct_pseudonym,
        ballot_id: Some(&direct_ballot_id),
        ..record.clone()
    };
    let elsewhere = ForensicNetworkRecord {
        ballot_id: Some("another-ballot"),
        ..direct_record.clone()
    };
    assert!(store
        .accept_ballot_with_forensics(&direct, &elsewhere, &test_signer())
        .await
        .is_err());
    let other_voter = ForensicNetworkRecord {
        pseudonym: &pseudonym,
        ..direct_record.clone()
    };
    assert!(store
        .accept_ballot_with_forensics(&direct, &other_voter, &test_signer())
        .await
        .is_err());
    assert!(matches!(
        store
            .accept_ballot_with_forensics(&direct, &direct_record, &test_signer())
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    let direct_records: i64 = store
        .client()
        .await?
        .query_one(
            "SELECT count(*) FROM sequent_backend.forensic_network_record \
             WHERE election_event_id = $1::text::uuid AND ballot_id = $2",
            &[&event, &direct_ballot_id],
        )
        .await?
        .get(0);
    assert_eq!(direct_records, 1);
    assert_eq!(
        store
            .purge_forensic_network(&event, now + Duration::seconds(1), 100)
            .await?,
        2
    );
    assert_eq!(store.purge_voter_pseudonyms(&event).await?, 2);
    assert_eq!(store.purge_voter_pseudonyms(&event).await?, 0);
    assert!(store.resolve_pseudonym(&event, &pseudonym).await?.is_none());
    assert!(store
        .allocate_voter_pseudonyms(&event, &[voter])
        .await
        .is_err());
    assert!(
        store
            .privacy_ballot_details(&event, &area, Some(&election), &stored.ballot_id)
            .await?
            .is_some(),
        "public evidence survives purge"
    );
    // The SQL-console grant must not grant the private schema implicitly.
    let mut client = store.client().await?;
    let tx = client.transaction().await?;
    let reader = format!("privacy_test_reader_{}", Uuid::new_v4().simple());
    tx.batch_execute(&format!(
        "CREATE ROLE {reader}; GRANT USAGE ON SCHEMA public TO {reader};
        GRANT SELECT ON ALL TABLES IN SCHEMA public TO {reader}; SET LOCAL ROLE {reader}"
    ))
    .await?;
    tx.query_one("SELECT count(*) FROM cast_vote_records", &[])
        .await?;
    let denied = tx
        .query("SELECT * FROM sequent_backend.voter_pseudonym", &[])
        .await
        .expect_err("console role cannot read mappings");
    assert_eq!(
        denied.code(),
        Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE)
    );
    tx.rollback().await?; // Also removes the test-only role and its grants.
    drop(client);

    store.drop_ballot_box(&event).await?;

    let allocation_event = Uuid::new_v4().to_string();
    store
        .set_ballot_identity(&allocation_event, BallotIdentity::Pseudonym)
        .await?;
    let voters: Vec<String> = (0..100).map(|i| format!("concurrent-voter-{i}")).collect();
    let (left, right) = tokio::join!(
        store.allocate_voter_pseudonyms(&allocation_event, &voters),
        store.allocate_voter_pseudonyms(&allocation_event, &voters)
    );
    assert_eq!(left? + right?, 100);
    assert_eq!(
        store
            .pseudonyms_for_voters(&allocation_event, &voters)
            .await?
            .len(),
        100
    );
    assert_eq!(
        store
            .purge_voter_pseudonyms_batch(&allocation_event, 7)
            .await?,
        7
    );
    assert_eq!(store.purge_voter_pseudonyms(&allocation_event).await?, 93);
    Ok(())
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn privacy_delivery_queue_preserves_original_bytes_and_scoped_acknowledgements() -> Result<()>
{
    let store = PostgresStore::new(std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?)?;
    SCHEMA.get_or_try_init(|| store.initialize()).await?;
    let event = Uuid::new_v4().to_string();
    let other = Uuid::new_v4().to_string();
    store
        .queue_privacy_message(&event, "delivery-1", b"original-signed-entry")
        .await?;
    store
        .queue_privacy_message(&event, "delivery-1", b"retry-must-not-replace")
        .await?;
    store
        .queue_privacy_message(&event, "delivery-2", b"second-signed-entry")
        .await?;
    store
        .queue_privacy_message(&other, "delivery-1", b"another-events-entry")
        .await?;
    let first = store.pending_privacy_messages(&event, 1).await?;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].delivery_id, "delivery-1");
    assert_eq!(first[0].message, b"original-signed-entry");
    assert_eq!(
        store
            .remove_pending_privacy_messages(&other, &[first[0].id])
            .await?,
        0
    );
    assert_eq!(
        store
            .remove_pending_privacy_messages(&event, &[first[0].id])
            .await?,
        1
    );
    assert_eq!(
        store
            .remove_pending_privacy_messages(&event, &[first[0].id])
            .await?,
        0
    );
    let next = store.pending_privacy_messages(&event, 10).await?;
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].delivery_id, "delivery-2");
    assert_eq!(next[0].message, b"second-signed-entry");
    let other_rows = store.pending_privacy_messages(&other, 10).await?;
    assert_eq!(other_rows.len(), 1);
    assert_eq!(other_rows[0].message, b"another-events-entry");
    for limit in [0, 10_001] {
        assert_eq!(
            store
                .pending_privacy_messages(&event, limit)
                .await
                .unwrap_err()
                .to_string(),
            "Invalid privacy message batch size"
        );
    }
    for (delivery, message) in [("", &b"entry"[..]), ("delivery", &b""[..])] {
        assert_eq!(
            store
                .queue_privacy_message(&event, delivery, message)
                .await
                .unwrap_err()
                .to_string(),
            "Empty privacy audit message"
        );
    }
    store
        .remove_pending_privacy_messages(&event, &[next[0].id])
        .await?;
    store
        .remove_pending_privacy_messages(&other, &[other_rows[0].id])
        .await?;
    assert!(store.pending_privacy_messages(&event, 10).await?.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn private_receipt_documents_require_exact_event_document_and_pseudonym() -> Result<()> {
    let store = PostgresStore::new(std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?)?;
    SCHEMA.get_or_try_init(|| store.initialize()).await?;
    let event = Uuid::new_v4().to_string();
    let other_event = Uuid::new_v4().to_string();
    let document = Uuid::new_v4().to_string();
    let other_document = Uuid::new_v4().to_string();
    store
        .register_receipt_document(&event, &document, "7QKM-2HXD")
        .await?;
    assert!(
        store
            .owns_receipt_document(&event, &document, "7QKM-2HXD")
            .await?
    );
    assert!(
        !store
            .owns_receipt_document(&event, &document, "ABCD-EFGH")
            .await?
    );
    assert!(
        !store
            .owns_receipt_document(&other_event, &document, "7QKM-2HXD")
            .await?
    );
    assert!(
        !store
            .owns_receipt_document(&event, &other_document, "7QKM-2HXD")
            .await?
    );
    assert!(store
        .register_receipt_document(&event, &document, "ABCD-EFGH")
        .await
        .is_err());
    assert!(
        store
            .owns_receipt_document(&event, &document, "7QKM-2HXD")
            .await?
    );
    Ok(())
}

/// What a list of the voters who voted in a pseudonymous event can rely on.
/// Participation flags are set by a valid or a pending ballot and are never
/// removed, so they can name voters whose ballot was not accepted; the valid
/// ballots' distinct identities are a subset of them. A purge removes the
/// flags with the mapping while the ballots stay, so a list that compares the
/// two counts notices both.
#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn participation_flags_cover_the_accepted_voters_and_a_purge_empties_them() -> Result<()> {
    let store = PostgresStore::new(std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?)?;
    SCHEMA.get_or_try_init(|| store.initialize()).await?;
    let event = Uuid::new_v4().to_string();
    let election = Uuid::new_v4().to_string();
    let area = Uuid::new_v4().to_string();
    store.create_ballot_box(&event).await?;
    store
        .set_ballot_identity(&event, BallotIdentity::Pseudonym)
        .await?;
    let voters: Vec<String> = [
        "revoter",
        "pending",
        "rejected-later",
        "rejected",
        "nonvoter",
    ]
    .map(String::from)
    .to_vec();
    store.allocate_voter_pseudonyms(&event, &voters).await?;
    let mut code = std::collections::HashMap::new();
    for voter in &voters {
        code.insert(
            voter.as_str(),
            store
                .voter_pseudonym(&event, voter)
                .await?
                .expect("allocated"),
        );
    }
    assert!(!store.identity_mapping_purged(&event).await?);
    let accept = |voter: &str, status: BallotStatus| {
        let pseudonym = code[voter].clone();
        let (event, election, area) = (event.clone(), election.clone(), area.clone());
        let store = &store;
        async move {
            let ballot = Uuid::new_v4().simple().to_string();
            match store
                .accept_ballot(
                    &AcceptBallot {
                        election_event_id: &event,
                        election_id: &election,
                        area_id: &area,
                        voter_id: &pseudonym,
                        ballot_id: &ballot,
                        format: "test",
                        content: "ciphertext",
                        voter_signature: None,
                        pseudonym_hash: &[1; 64],
                        ballot_hash: &[2; 64],
                        voting_channel: "ONLINE",
                        status,
                        voter_ip: None,
                        voter_country: None,
                        username: None,
                        allowed_votes: 0,
                    },
                    &test_signer(),
                )
                .await?
            {
                AcceptOutcome::Accepted { id, .. } => Ok::<_, anyhow::Error>((pseudonym, id)),
                other => anyhow::bail!("unexpected {other:?}"),
            }
        }
    };
    accept("revoter", BallotStatus::Valid).await?;
    accept("revoter", BallotStatus::Valid).await?;
    accept("pending", BallotStatus::Pending).await?;
    let (later, id) = accept("rejected-later", BallotStatus::Valid).await?;
    assert!(
        store
            .set_ballot_status(
                &event,
                &later,
                &id,
                BallotStatus::Valid,
                BallotStatus::Rejected,
                "test",
                &test_signer()
            )
            .await?
    );
    accept("rejected", BallotStatus::Rejected).await?;

    let accepted = store
        .participation(&event, Some(&election), None)
        .await?
        .voters;
    assert_eq!(accepted, 1, "only the revoter has a valid ballot");
    assert_eq!(
        store
            .privacy_participation_count(&event, Some(&election))
            .await?,
        3,
        "flags stay for a pending and a later-rejected ballot"
    );
    let mut flagged = store.participating_voters(&event, Some(&election)).await?;
    flagged.sort();
    assert_eq!(flagged, ["pending", "rejected-later", "revoter"]);

    store.purge_voter_pseudonyms(&event).await?;
    assert!(store.identity_mapping_purged(&event).await?);
    assert!(store
        .participating_voters(&event, Some(&election))
        .await?
        .is_empty());
    assert_eq!(
        store
            .participation(&event, Some(&election), None)
            .await?
            .voters,
        1,
        "the ballots outlive the mapping"
    );
    store.drop_ballot_box(&event).await?;
    Ok(())
}
