// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Receipt audit/cast exclusion and atomic receive attribution on disposable PostgreSQL.
use anyhow::Result;
use chrono::Utc;
use electoral_log::adapters::ballot_box::{
    AcceptBallot, AcceptOutcome, AcceptReceived, BallotStatus, VitrineQueue,
};
use electoral_log::adapters::ballot_box_received::{
    AuditOutcome, AuditedMatch, ReceiveBallot, ReceiveOutcome, ReceivedLimit, ReceivedNetwork,
    ReceivedSignature, StoredTracking,
};
use electoral_log::vitrine::{HeadZero, ReceivedProof};
use electoral_log::adapters::postgres::PostgresStore;
use electoral_log::adapters::privacy::{BallotIdentity, ReceivedEvidenceKind};
use uuid::Uuid;

struct Fixture {
    store: PostgresStore,
    event: String,
    election: String,
    area: String,
    pseudonym: String,
}
impl Fixture {
    async fn new() -> Result<Self> {
        Self::with_identity(BallotIdentity::Pseudonym).await
    }
    async fn with_identity(identity: BallotIdentity) -> Result<Self> {
        let store = PostgresStore::new(std::env::var("ELECTORAL_LOG_TEST_DATABASE_URL")?.parse()?)?;
        store.initialize().await?;
        let event = Uuid::new_v4().to_string();
        store.create_ballot_box(&event).await?;
        let pseudonym = if identity == BallotIdentity::Pseudonym {
            store.set_ballot_identity(&event, identity).await?;
            store
                .allocate_voter_pseudonyms(&event, &["synthetic-voter".into()])
                .await?;
            store
                .voter_pseudonym(&event, "synthetic-voter")
                .await?
                .unwrap()
        } else {
            "synthetic-voter".into()
        };
        Ok(Self {
            store,
            event,
            election: Uuid::new_v4().to_string(),
            area: Uuid::new_v4().to_string(),
            pseudonym,
        })
    }
    fn ballot(&self) -> ReceiveBallot<'_> {
        ReceiveBallot {
            election_event_id: &self.event,
            election_id: &self.election,
            area_id: &self.area,
            voter_id: &self.pseudonym,
            ballot_hash: "synthetic-hash",
            content: "encrypted",
            voter_signing_pk: "synthetic-public-key",
            voter_ballot_signature: "synthetic-signature",
            vitrine: None,
            tracking: None,
            max_received: None,
            tracking_required: false,
        }
    }
    async fn cleanup(self) -> Result<()> {
        self.store.drop_ballot_box(&self.event).await?;
        Ok(())
    }
}
fn signature(_: chrono::DateTime<Utc>) -> Result<ReceivedSignature> {
    Ok(ReceivedSignature {
        ballot_id: "ABCD-1234".into(),
        key_id: "synthetic-key".into(),
        received_signature: "synthetic-receipt".into(),
    })
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn authenticated_receipt_lookup_keeps_the_mapping_inside_its_query() -> Result<()> {
    for mode in [BallotIdentity::VoterId, BallotIdentity::Pseudonym] {
        let f = Fixture::with_identity(mode).await?;
        f.store
            .receive_ballot(&f.ballot(), Utc::now(), signature)
            .await?;
        // The legacy fixture deliberately never creates an identity-policy row.
        let owned = f
            .store
            .received_ballot_for_owner(
                &f.event,
                &f.election,
                &f.area,
                "synthetic-voter",
                "ABCD-1234",
                mode,
            )
            .await?
            .unwrap();
        assert_eq!(owned.voter_id, f.pseudonym);
        for (event, election, area, voter) in [
            (
                Uuid::new_v4().to_string(),
                f.election.clone(),
                f.area.clone(),
                "synthetic-voter",
            ),
            (
                f.event.clone(),
                Uuid::new_v4().to_string(),
                f.area.clone(),
                "synthetic-voter",
            ),
            (
                f.event.clone(),
                f.election.clone(),
                Uuid::new_v4().to_string(),
                "synthetic-voter",
            ),
            (
                f.event.clone(),
                f.election.clone(),
                f.area.clone(),
                "another-voter",
            ),
        ] {
            assert!(f
                .store
                .received_ballot_for_owner(&event, &election, &area, voter, "ABCD-1234", mode)
                .await?
                .is_none());
        }
        if mode == BallotIdentity::Pseudonym {
            assert!(f
                .store
                .received_ballot_for_owner(
                    &f.event,
                    &f.election,
                    &f.area,
                    &f.pseudonym,
                    "ABCD-1234",
                    mode
                )
                .await?
                .is_none());
            f.store
                .allocate_voter_pseudonyms(&f.event, &["000-first".into()])
                .await?;
            assert_eq!(f.store.purge_voter_pseudonyms_batch(&f.event, 1).await?, 1);
            assert!(f
                .store
                .voter_pseudonym(&f.event, "synthetic-voter")
                .await?
                .is_some());
            assert!(f
                .store
                .received_ballot_for_owner(
                    &f.event,
                    &f.election,
                    &f.area,
                    "synthetic-voter",
                    "ABCD-1234",
                    mode
                )
                .await?
                .is_none());
        }
        f.cleanup().await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn audit_is_owned_idempotent_and_excludes_concurrent_cast() -> Result<()> {
    let f = Fixture::new().await?;
    let received = f
        .store
        .receive_ballot(&f.ballot(), Utc::now(), signature)
        .await?;
    let ReceiveOutcome::Received(received) = received else {
        panic!("new receipt expected")
    };
    assert_eq!(
        f.store
            .audit_received_ballot(
                &f.event,
                &f.election,
                &f.area,
                "someone-else",
                &received.ballot_id
            )
            .await?,
        AuditOutcome::NotFound
    );
    let hash = [1; 64];
    let cast = AcceptBallot {
        election_event_id: &f.event,
        election_id: &f.election,
        area_id: &f.area,
        voter_id: &f.pseudonym,
        ballot_id: "synthetic-hash",
        format: "hashable-ballot",
        content: "encrypted",
        voter_signature: None,
        pseudonym_hash: &hash,
        ballot_hash: &hash,
        voting_channel: "ONLINE",
        status: BallotStatus::Valid,
        voter_ip: None,
        voter_country: None,
        username: Some(&f.pseudonym),
        allowed_votes: 1,
        vitrine: None,
        head_note: None,
    };
    let cast_receipt = AcceptReceived {
        ballot_id: &received.ballot_id,
        cast_at: Utc::now(),
        cast_signature: "cast",
        cast_receipt_signature: "receipt",
    };
    let (audited, casted) = tokio::join!(
        f.store.audit_received_ballot(
            &f.event,
            &f.election,
            &f.area,
            &f.pseudonym,
            &received.ballot_id
        ),
        f.store.accept_received_ballot(&cast, &cast_receipt)
    );
    match (audited?, casted?) {
        (AuditOutcome::Audited, AcceptOutcome::NotReceivable) => {
            assert_eq!(
                f.store
                    .audit_received_ballot(
                        &f.event,
                        &f.election,
                        &f.area,
                        &f.pseudonym,
                        &received.ballot_id
                    )
                    .await?,
                AuditOutcome::Audited
            );
            let evidence = f.store.pending_received_ballots(&f.event, 10).await?;
            assert_eq!(
                evidence
                    .iter()
                    .filter(|p| p.kind == ReceivedEvidenceKind::Audited)
                    .count(),
                1
            );
        }
        (AuditOutcome::AlreadyCast, AcceptOutcome::Accepted { .. }) => {
            assert_eq!(
                f.store
                    .audit_received_ballot(
                        &f.event,
                        &f.election,
                        &f.area,
                        &f.pseudonym,
                        &received.ballot_id
                    )
                    .await?,
                AuditOutcome::AlreadyCast
            );
        }
        outcomes => panic!("audit and cast must be exclusive: {outcomes:?}"),
    }
    f.cleanup().await?;
    // Exercise the audit winner regardless of the scheduler's race result.
    let f = Fixture::new().await?;
    f.store
        .receive_ballot(&f.ballot(), Utc::now(), signature)
        .await?;
    for _ in 0..2 {
        assert_eq!(
            f.store
                .audit_received_ballot(&f.event, &f.election, &f.area, &f.pseudonym, "ABCD-1234")
                .await?,
            AuditOutcome::Audited
        );
    }
    let evidence = f.store.pending_received_ballots(&f.event, 10).await?;
    assert_eq!(
        evidence
            .iter()
            .filter(|p| p.kind == ReceivedEvidenceKind::Audited)
            .count(),
        1
    );
    let ballot = f
        .store
        .received_ballot(&f.event, &f.election, &f.pseudonym, "synthetic-hash")
        .await?
        .unwrap();
    assert_eq!(
        ballot.status,
        electoral_log::adapters::ballot_box_received::ReceivedStatus::Audited
    );
    f.cleanup().await
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn receive_attribution_rolls_back_together_and_retries_preserve_original_network(
) -> Result<()> {
    let f = Fixture::new().await?;
    let name = format!("privacy_receive_failure_{}", Uuid::new_v4().simple());
    let connection = f.store.client().await?;
    connection.batch_execute(&format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic_forensic_failure'; END $$;
         CREATE TRIGGER {name} BEFORE INSERT ON sequent_backend.forensic_network_record FOR EACH ROW
         WHEN (NEW.election_event_id = '{}'::uuid) EXECUTE FUNCTION {name}();", f.event)).await?;
    let original = ReceivedNetwork {
        ip: "192.0.2.10",
        country: Some("XX"),
        user_agent: Some("original-device"),
    };
    let failed = f
        .store
        .receive_ballot_with_network(&f.ballot(), Utc::now(), Some(&original), signature)
        .await;
    connection.batch_execute(&format!("DROP TRIGGER {name} ON sequent_backend.forensic_network_record; DROP FUNCTION {name}();")).await?;
    let failed = failed.expect_err("injected attribution failure must reach caller");
    assert_eq!(
        failed
            .downcast_ref::<tokio_postgres::Error>()
            .and_then(|error| error.as_db_error())
            .map(|error| error.message()),
        Some("synthetic_forensic_failure")
    );
    assert!(
        f.store
            .received_ballot(&f.event, &f.election, &f.pseudonym, "synthetic-hash")
            .await?
            .is_none(),
        "failed attribution must not leave a received ballot"
    );
    assert!(
        f.store
            .pending_received_ballots(&f.event, 10)
            .await?
            .is_empty(),
        "failed attribution must not queue evidence"
    );
    let first = f
        .store
        .receive_ballot_with_network(&f.ballot(), Utc::now(), Some(&original), signature)
        .await?;
    assert!(matches!(first, ReceiveOutcome::Received(_)));
    let retry = ReceivedNetwork {
        ip: "203.0.113.77",
        country: Some("YY"),
        user_agent: Some("retry-device"),
    };
    assert!(matches!(
        f.store
            .receive_ballot_with_network(&f.ballot(), Utc::now(), Some(&retry), signature)
            .await?,
        ReceiveOutcome::AlreadyReceived(_)
    ));
    let records = connection.query("SELECT ip,country,user_agent FROM sequent_backend.forensic_network_record WHERE election_event_id=$1::text::uuid", &[&f.event]).await?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].get::<_, String>(0), original.ip);
    assert_eq!(records[0].get::<_, String>(1), "XX");
    assert_eq!(records[0].get::<_, String>(2), "original-device");
    drop(connection);
    f.cleanup().await
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn cast_attribution_failure_rolls_back_receipt_and_vote_side_effects() -> Result<()> {
    use electoral_log::adapters::privacy::ForensicNetworkRecord;
    let f = Fixture::new().await?;
    f.store
        .receive_ballot(&f.ballot(), Utc::now(), signature)
        .await?;
    let hash = [1; 64];
    let cast = AcceptBallot {
        election_event_id: &f.event,
        election_id: &f.election,
        area_id: &f.area,
        voter_id: &f.pseudonym,
        ballot_id: "synthetic-hash",
        format: "hashable-ballot",
        content: "encrypted",
        voter_signature: None,
        pseudonym_hash: &hash,
        ballot_hash: &hash,
        voting_channel: "ONLINE",
        status: BallotStatus::Valid,
        voter_ip: None,
        voter_country: None,
        username: Some(&f.pseudonym),
        allowed_votes: 1,
        vitrine: None,
        head_note: None,
    };
    let receipt = AcceptReceived {
        ballot_id: "ABCD-1234",
        cast_at: Utc::now(),
        cast_signature: "cast",
        cast_receipt_signature: "receipt",
    };
    let record = ForensicNetworkRecord {
        election_event_id: &f.event,
        election_id: Some(&f.election),
        area_id: Some(&f.area),
        event_kind: "cast",
        delivery_id: "cast-with-forensics",
        pseudonym: &f.pseudonym,
        ballot_id: Some(receipt.ballot_id),
        ip: "192.0.2.25",
        country: Some("XX"),
        user_agent: Some("synthetic-device"),
        recorded_at: receipt.cast_at,
    };
    let name = format!("privacy_cast_failure_{}", Uuid::new_v4().simple());
    let connection = f.store.client().await?;
    connection.batch_execute(&format!(
        "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic_forensic_failure'; END $$;
         CREATE TRIGGER {name} BEFORE INSERT ON sequent_backend.forensic_network_record FOR EACH ROW
         WHEN (NEW.election_event_id = '{}'::uuid) EXECUTE FUNCTION {name}();", f.event)).await?;
    let failed = f
        .store
        .accept_received_ballot_with_forensics(&cast, &receipt, &record)
        .await;
    connection.batch_execute(&format!("DROP TRIGGER {name} ON sequent_backend.forensic_network_record; DROP FUNCTION {name}();")).await?;
    let failed = failed.expect_err("injected attribution failure must reach caller");
    assert_eq!(
        failed
            .downcast_ref::<tokio_postgres::Error>()
            .and_then(|error| error.as_db_error())
            .map(|error| error.message()),
        Some("synthetic_forensic_failure")
    );
    let stored = f
        .store
        .received_ballot(&f.event, &f.election, &f.pseudonym, "synthetic-hash")
        .await?
        .unwrap();
    assert_eq!(
        stored.status,
        electoral_log::adapters::ballot_box_received::ReceivedStatus::Received
    );
    assert!(f
        .store
        .voter_state(&f.event, &f.election, &f.pseudonym)
        .await?
        .is_none());
    assert!(f.store.pending_ballots(&f.event, 10).await?.is_empty());
    assert!(matches!(
        f.store
            .accept_received_ballot_with_forensics(&cast, &receipt, &record)
            .await?,
        AcceptOutcome::Accepted { .. }
    ));
    let records: i64 = connection.query_one("SELECT count(*) FROM sequent_backend.forensic_network_record WHERE election_event_id=$1::text::uuid", &[&f.event]).await?.get(0);
    assert_eq!(records, 1);
    drop(connection);
    f.cleanup().await
}

/// A bounded matched storage comparison. This deliberately excludes crypto,
/// HTTP, registration and summary refresh; it is not an end-to-end SLA test.
#[tokio::test]
#[ignore = "isolated PostgreSQL benchmark; run alone with --nocapture"]
async fn matched_receipt_and_cast_storage_cost() -> Result<()> {
    use electoral_log::adapters::privacy::ForensicNetworkRecord;
    use std::time::Instant;
    const WARMUPS: usize = 2;
    const SAMPLES: usize = 12;
    const BATCH: usize = 8;
    #[derive(Clone, Copy)]
    enum Mode {
        Legacy,
        Private,
        Forensic,
    }
    let modes = [Mode::Legacy, Mode::Private, Mode::Forensic];
    let fixtures = [
        Fixture::with_identity(BallotIdentity::VoterId).await?,
        Fixture::new().await?,
        Fixture::new().await?,
    ];
    let network = ReceivedNetwork {
        ip: "192.0.2.50",
        country: Some("XX"),
        user_agent: Some("matched-storage-benchmark"),
    };
    let mut samples: [Vec<f64>; 3] = std::array::from_fn(|_| Vec::with_capacity(SAMPLES));
    for sample in 0..(WARMUPS + SAMPLES) {
        // Rotate order so later modes do not consistently inherit a warmer DB.
        for offset in 0..modes.len() {
            let index = (sample + offset) % modes.len();
            let mode = modes[index];
            let f = &fixtures[index];
            let started = Instant::now();
            for item in 0..BATCH {
                let sequence = sample * BATCH + item;
                let ballot_hash = format!("matched-ballot-{sequence}");
                let code = format!("0000-{sequence:04X}");
                let mut ballot = f.ballot();
                ballot.ballot_hash = &ballot_hash;
                let received = f
                    .store
                    .receive_ballot_with_network(
                        &ballot,
                        Utc::now(),
                        match mode {
                            Mode::Forensic => Some(&network),
                            _ => None,
                        },
                        |_| {
                            Ok(ReceivedSignature {
                                ballot_id: code.clone(),
                                key_id: "synthetic-key".into(),
                                received_signature: "synthetic-receipt".into(),
                            })
                        },
                    )
                    .await?;
                let ReceiveOutcome::Received(received) = received else {
                    panic!("each benchmark ballot must be new")
                };
                let hash = [1; 64];
                let cast = AcceptBallot {
                    election_event_id: &f.event,
                    election_id: &f.election,
                    area_id: &f.area,
                    voter_id: &f.pseudonym,
                    ballot_id: &ballot_hash,
                    format: "hashable-ballot",
                    content: "encrypted",
                    voter_signature: None,
                    pseudonym_hash: &hash,
                    ballot_hash: &hash,
                    voting_channel: "ONLINE",
                    status: BallotStatus::Valid,
                    voter_ip: None,
                    voter_country: None,
                    username: Some(&f.pseudonym),
                    allowed_votes: 0,
                    vitrine: None,
                    head_note: None,
                };
                let receipt = AcceptReceived {
                    ballot_id: &received.ballot_id,
                    cast_at: Utc::now(),
                    cast_signature: "cast",
                    cast_receipt_signature: "receipt",
                };
                let delivery = format!("cast:{sequence}");
                let outcome = match mode {
                    Mode::Forensic => {
                        f.store
                            .accept_received_ballot_with_forensics(
                                &cast,
                                &receipt,
                                &ForensicNetworkRecord {
                                    election_event_id: &f.event,
                                    election_id: Some(&f.election),
                                    area_id: Some(&f.area),
                                    event_kind: "cast",
                                    delivery_id: &delivery,
                                    pseudonym: &f.pseudonym,
                                    ballot_id: Some(receipt.ballot_id),
                                    ip: network.ip,
                                    country: network.country,
                                    user_agent: network.user_agent,
                                    recorded_at: receipt.cast_at,
                                },
                            )
                            .await?
                    }
                    _ => f.store.accept_received_ballot(&cast, &receipt).await?,
                };
                assert!(matches!(outcome, AcceptOutcome::Accepted { .. }));
            }
            if sample >= WARMUPS {
                samples[index].push(started.elapsed().as_secs_f64() * 1_000.0);
            }
        }
    }
    for (name, batches) in [
        "legacy-signed-receipt",
        "pseudonym-do-not-store",
        "pseudonym-forensic-store",
    ]
    .into_iter()
    .zip(samples)
    {
        let elapsed_ms: f64 = batches.iter().sum();
        let mut per_pair: Vec<_> = batches.iter().map(|ms| ms / BATCH as f64).collect();
        per_pair.sort_by(f64::total_cmp);
        println!("{name}: warmups={WARMUPS} samples={SAMPLES} batch={BATCH} elapsed_ms={elapsed_ms:.3} p50_batch_mean_ms_per_pair={:.3} p95_batch_mean_ms_per_pair={:.3} raw_batch_ms={batches:?}",
            per_pair[(SAMPLES * 50).div_ceil(100) - 1], per_pair[(SAMPLES * 95).div_ceil(100) - 1]);
    }
    for fixture in fixtures {
        fixture.cleanup().await?;
    }
    Ok(())
}

/// The default limit: 20 ballots not cast in 24 hours.
const LIMIT: ReceivedLimit = ReceivedLimit {
    max: 20,
    window_seconds: 86_400,
};

fn tracking(seed: u8) -> StoredTracking {
    StoredTracking {
        tracking_id: [seed; 32],
        proof: ReceivedProof {
            suite: 1,
            commit: [seed.wrapping_add(1); 32],
            head: HeadZero {
                size: 1234,
                root: [3; 32],
                time: 1_793_001_700,
            },
            vrf_proof: [5; 96],
        },
        head_note: format!(
            "example.org/ballots\n1234\nAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM=\n\n\u{2014} example.org/ballots {}\n",
            "A".repeat(3244)
        ),
    }
}

/// A receipt with a Ballot ID of its own on each call.
fn fresh_signature(_: chrono::DateTime<Utc>) -> Result<ReceivedSignature> {
    Ok(ReceivedSignature {
        ballot_id: {
            const CROCKFORD: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
            let bytes = Uuid::new_v4().into_bytes();
            let code: String = bytes[..8]
                .iter()
                .map(|b| CROCKFORD[usize::from(b % 32)] as char)
                .collect();
            format!("{}-{}", &code[..4], &code[4..])
        },
        key_id: "synthetic-key".into(),
        received_signature: "synthetic-receipt".into(),
    })
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn a_retry_answers_with_the_stored_tracking() -> Result<()> {
    let f = Fixture::new().await?;
    let first = ReceiveBallot {
        tracking: Some(tracking(7)),
        ..f.ballot()
    };
    let ReceiveOutcome::Received(stored) = f
        .store
        .receive_ballot(&first, Utc::now(), signature)
        .await?
    else {
        panic!("new receipt expected")
    };
    assert_eq!(stored.tracking, Some(tracking(7)));
    // The device retries with a newer head0: the ballot box answers with the stored ID.
    let retry = ReceiveBallot {
        tracking: Some(tracking(9)),
        ..f.ballot()
    };
    let ReceiveOutcome::AlreadyReceived(again) = f
        .store
        .receive_ballot(&retry, Utc::now(), signature)
        .await?
    else {
        panic!("the stored receipt expected")
    };
    assert_eq!(again.tracking, Some(tracking(7)));
    assert_eq!(again.ballot_id, stored.ballot_id);
    f.cleanup().await
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_received_limit_refuses_the_next_ballot_but_answers_a_retry() -> Result<()> {
    let f = Fixture::new().await?;
    let hashes: Vec<String> = (0..21).map(|i| format!("synthetic-hash-{i}")).collect();
    let ballot = |i: usize| ReceiveBallot {
        ballot_hash: &hashes[i],
        tracking: Some(tracking(i as u8)),
        max_received: Some(LIMIT),
        ..f.ballot()
    };
    for i in 0..20 {
        assert!(matches!(
            f.store.receive_ballot(&ballot(i), Utc::now(), fresh_signature).await?,
            ReceiveOutcome::Received(_)
        ));
    }
    assert_eq!(
        f.store.receive_ballot(&ballot(20), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::TooManyReceived
    );
    // A ballot sent again is answered, not counted.
    assert!(matches!(
        f.store.receive_ballot(&ballot(3), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::AlreadyReceived(_)
    ));
    // Another voter has a limit of their own.
    let other = Fixture::new().await?;
    assert!(matches!(
        other
            .store
            .receive_ballot(
                &ReceiveBallot {
                    max_received: Some(LIMIT),
                    ..other.ballot()
                },
                Utc::now(),
                fresh_signature
            )
            .await?,
        ReceiveOutcome::Received(_)
    ));
    other.cleanup().await?;
    f.cleanup().await
}

#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn an_audited_ballot_shows_its_public_part_and_a_cast_one_nothing() -> Result<()> {
    let f = Fixture::new().await?;
    let ballot = ReceiveBallot {
        tracking: Some(tracking(7)),
        ..f.ballot()
    };
    f.store.receive_ballot(&ballot, Utc::now(), signature).await?;
    let public = |lookup| {
        f.store
            .audited_public_parts(&f.event, &f.election, lookup, 10)
    };
    let range = AuditedMatch::Tracking {
        first: [7; 32],
        last: [7; 32],
    };
    // Not before the audit: a received ballot may still be cast.
    assert!(public(range).await?.is_empty());
    let (outcome, _) = f
        .store
        .audit_received_ballot_with_vitrine(
            &f.event,
            &f.election,
            &f.area,
            &f.pseudonym,
            "ABCD-1234",
            None,
        )
        .await?;
    assert_eq!(outcome, AuditOutcome::Audited);
    let mut prefix_last = [7u8; 32];
    prefix_last[5..].fill(0xff);
    let mut prefix_first = [7u8; 32];
    prefix_first[5..].fill(0);
    for lookup in [
        range,
        AuditedMatch::Tracking {
            first: prefix_first,
            last: prefix_last,
        },
        AuditedMatch::BallotHash("synthetic-hash"),
    ] {
        let found = public(lookup).await?;
        assert_eq!(found.len(), 1, "{lookup:?}");
        assert_eq!(found[0].tracking, tracking(7));
        assert_eq!(found[0].ballot_hash, "synthetic-hash");
        assert_eq!(found[0].voter_signing_pk, "synthetic-public-key");
    }
    assert!(public(AuditedMatch::Tracking {
        first: [8; 32],
        last: [9; 32]
    })
    .await?
    .is_empty());
    // Auditing again changes nothing and logs no second piece of evidence.
    f.store
        .audit_received_ballot(&f.event, &f.election, &f.area, &f.pseudonym, "ABCD-1234")
        .await?;
    let evidence = f.store.pending_received_ballots(&f.event, 10).await?;
    assert_eq!(
        evidence
            .iter()
            .filter(|p| p.kind == ReceivedEvidenceKind::Audited)
            .count(),
        1
    );
    f.cleanup().await?;

    // A cast ballot shows nothing.
    let f = Fixture::new().await?;
    let ReceiveOutcome::Received(received) = f
        .store
        .receive_ballot(
            &ReceiveBallot {
                tracking: Some(tracking(7)),
                ..f.ballot()
            },
            Utc::now(),
            signature,
        )
        .await?
    else {
        panic!("new receipt expected")
    };
    let hash = [1; 64];
    let cast = AcceptBallot {
        election_event_id: &f.event,
        election_id: &f.election,
        area_id: &f.area,
        voter_id: &f.pseudonym,
        ballot_id: "synthetic-hash",
        format: "hashable-ballot",
        content: "encrypted",
        voter_signature: None,
        pseudonym_hash: &hash,
        ballot_hash: &hash,
        voting_channel: "ONLINE",
        status: BallotStatus::Valid,
        voter_ip: None,
        voter_country: None,
        username: Some(&f.pseudonym),
        allowed_votes: 1,
        vitrine: None,
        head_note: None,
    };
    let receipt = AcceptReceived {
        ballot_id: &received.ballot_id,
        cast_at: Utc::now(),
        cast_signature: "cast",
        cast_receipt_signature: "receipt",
    };
    assert!(matches!(
        f.store.accept_received_ballot(&cast, &receipt).await?,
        AcceptOutcome::Accepted { .. }
    ));
    let refused = f
        .store
        .audit_received_ballot(&f.event, &f.election, &f.area, &f.pseudonym, &received.ballot_id)
        .await?;
    assert_eq!(refused, AuditOutcome::AlreadyCast);
    assert!(f
        .store
        .audited_public_parts(&f.event, &f.election, AuditedMatch::BallotHash("synthetic-hash"), 10)
        .await?
        .is_empty());
    let ids = f
        .store
        .stored_tracking_ids(&f.event, &["synthetic-hash".to_string()])
        .await?;
    assert_eq!(ids.get("synthetic-hash"), Some(&[7; 32]));
    f.cleanup().await
}

/// Review item 4: only ballots not cast count, so revoting is never blocked.
#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_received_limit_counts_only_ballots_not_cast() -> Result<()> {
    let f = Fixture::new().await?;
    let hashes: Vec<String> = (0..23).map(|i| format!("synthetic-hash-{i}")).collect();
    let ballot = |i: usize| ReceiveBallot {
        ballot_hash: &hashes[i],
        tracking: Some(tracking(i as u8)),
        max_received: Some(LIMIT),
        ..f.ballot()
    };
    let mut first = None;
    for i in 0..20 {
        let ReceiveOutcome::Received(stored) =
            f.store.receive_ballot(&ballot(i), Utc::now(), fresh_signature).await?
        else {
            panic!("ballot {i} should be received");
        };
        if i == 0 {
            first = Some(stored);
        }
    }
    assert_eq!(
        f.store.receive_ballot(&ballot(20), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::TooManyReceived
    );
    // Casting one frees a place: a cast ballot never counts.
    let first = first.unwrap();
    let hash = [1; 64];
    let cast = AcceptBallot {
        election_event_id: &f.event,
        election_id: &f.election,
        area_id: &f.area,
        voter_id: &f.pseudonym,
        ballot_id: &hashes[0],
        format: "hashable-ballot",
        content: "encrypted",
        voter_signature: None,
        pseudonym_hash: &hash,
        ballot_hash: &hash,
        voting_channel: "ONLINE",
        status: BallotStatus::Valid,
        voter_ip: None,
        voter_country: None,
        username: Some(&f.pseudonym),
        allowed_votes: 5,
        vitrine: None,
        head_note: None,
    };
    let receipt = AcceptReceived {
        ballot_id: &first.ballot_id,
        cast_at: Utc::now(),
        cast_signature: "cast",
        cast_receipt_signature: "receipt",
    };
    assert!(matches!(
        f.store.accept_received_ballot(&cast, &receipt).await?,
        AcceptOutcome::Accepted { .. }
    ));
    assert!(matches!(
        f.store.receive_ballot(&ballot(20), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::Received(_)
    ));
    // The ballots not cast fill the limit again.
    assert_eq!(
        f.store.receive_ballot(&ballot(21), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::TooManyReceived
    );
    // A retry of a held ballot is still answered, over the limit or not.
    assert!(matches!(
        f.store.receive_ballot(&ballot(5), Utc::now(), fresh_signature).await?,
        ReceiveOutcome::AlreadyReceived(_)
    ));
    f.cleanup().await
}

/// Many ballots of one voter at once: exactly the limit is received.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn concurrent_ballots_never_pass_the_received_limit() -> Result<()> {
    let f = Fixture::new().await?;
    let hashes: Vec<String> = (0..32).map(|i| format!("concurrent-hash-{i}")).collect();
    let ballots: Vec<ReceiveBallot<'_>> = hashes
        .iter()
        .enumerate()
        .map(|(i, hash)| ReceiveBallot {
            ballot_hash: hash,
            tracking: Some(tracking(i as u8)),
            max_received: Some(LIMIT),
            ..f.ballot()
        })
        .collect();
    let outcomes = futures_util::future::join_all(
        ballots
            .iter()
            .map(|ballot| f.store.receive_ballot(ballot, Utc::now(), fresh_signature)),
    )
    .await;
    let mut received = 0;
    let mut refused = 0;
    for outcome in outcomes {
        match outcome? {
            ReceiveOutcome::Received(_) => received += 1,
            ReceiveOutcome::TooManyReceived => refused += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((received, refused), (20, 12));
    f.cleanup().await
}

fn queue(accepted_at: i64) -> VitrineQueue {
    VitrineQueue {
        // No such queue: the queue refuses the entry.
        log_id: 987_654_321,
        accepted_at,
        tracking_id: [0; 32],
        received: None,
    }
}

/// A queue of its own that takes entries: the one column the ballot box
/// inserts (Vitrine's real queue is partitioned; see tests/ballot_box.rs).
async fn real_queue(store: &PostgresStore, accepted_at: i64) -> Result<VitrineQueue> {
    let log_id = (Uuid::new_v4().as_u128() % 1_000_000_000) as i64 + 1_000_000_000;
    store
        .client()
        .await?
        .batch_execute(&format!(
            "CREATE SCHEMA IF NOT EXISTS vitrine; \
             CREATE TABLE vitrine.queue_{log_id} (entry bytea NOT NULL)"
        ))
        .await?;
    Ok(VitrineQueue {
        log_id,
        ..queue(accepted_at)
    })
}

async fn queued_entries(store: &PostgresStore, queue: &VitrineQueue) -> Result<i64> {
    Ok(store
        .client()
        .await?
        .query_one(
            &format!("SELECT count(*) FROM vitrine.queue_{}", queue.log_id),
            &[],
        )
        .await?
        .get(0))
}

/// Review item 1: on an event that logs `received` entries, a ballot is never
/// stored without its Tracking ID v3, and one stored without it gets it on a
/// retry, with its entry.
#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn a_ballot_without_its_tracking_id_is_not_stored_and_an_old_one_gets_it() -> Result<()> {
    let f = Fixture::new().await?;
    let required = ReceiveBallot {
        tracking_required: true,
        ..f.ballot()
    };
    assert_eq!(
        f.store.receive_ballot(&required, Utc::now(), signature).await?,
        ReceiveOutcome::TrackingUnavailable
    );
    assert!(f
        .store
        .stored_tracking_ids(&f.event, &["synthetic-hash".to_string()])
        .await?
        .is_empty());
    assert!(f
        .store
        .received_ballot_for_owner(
            &f.event,
            &f.election,
            &f.area,
            &f.pseudonym,
            "ABCD-1234",
            BallotIdentity::Pseudonym
        )
        .await?
        .is_none());

    // A row stored without one (before this check).
    let ReceiveOutcome::Received(old) = f
        .store
        .receive_ballot(&f.ballot(), Utc::now(), signature)
        .await?
    else {
        panic!("new receipt expected")
    };
    assert_eq!(old.tracking, None);
    // A retry that still has no ID is not answered without one.
    assert_eq!(
        f.store.receive_ballot(&required, Utc::now(), signature).await?,
        ReceiveOutcome::TrackingUnavailable
    );
    let at = old.received_at.timestamp() + 3_600;
    // Integrated review item 2: a retry whose entry the queue refuses gives
    // the row nothing.
    let refused = ReceiveBallot {
        tracking: Some(tracking(7)),
        vitrine: Some(queue(at)),
        ..required.clone()
    };
    assert_eq!(
        f.store.receive_ballot(&refused, Utc::now(), signature).await?,
        ReceiveOutcome::TrackingUnavailable
    );
    assert!(f
        .store
        .stored_tracking_ids(&f.event, &["synthetic-hash".to_string()])
        .await?
        .is_empty());
    // Integrated review item 5: a retry under another voter key gets no ID.
    let live = real_queue(&f.store, at).await?;
    let other_key = ReceiveBallot {
        tracking: Some(tracking(7)),
        vitrine: Some(live),
        voter_signing_pk: "another-public-key",
        ..required.clone()
    };
    assert_eq!(
        f.store.receive_ballot(&other_key, Utc::now(), signature).await?,
        ReceiveOutcome::TrackingUnavailable
    );
    assert_eq!(queued_entries(&f.store, &live).await?, 0);
    // A retry with one gives it to the row, with its entry at the retry's time.
    let retry = ReceiveBallot {
        tracking: Some(tracking(7)),
        vitrine: Some(live),
        ..required.clone()
    };
    let ReceiveOutcome::AlreadyReceived(repaired) =
        f.store.receive_ballot(&retry, Utc::now(), signature).await?
    else {
        panic!("the stored receipt expected")
    };
    assert_eq!(repaired.ballot_id, old.ballot_id);
    assert_eq!(repaired.received_at, old.received_at);
    assert_eq!(repaired.tracking, Some(tracking(7)));
    assert_eq!(repaired.tracked_at, Some(at));
    let entry = repaired.vitrine.clone().expect("the received entry");
    assert_eq!(queued_entries(&f.store, &live).await?, 1);
    let decoded = electoral_log::vitrine::ElectionEntry::decode(&entry.entry)?;
    assert_eq!(decoded.accepted_at, u64::try_from(at)?);
    assert_eq!(decoded.ballot_id, [7; 32]);
    // A later retry answers the same ID and the same entry.
    let again = ReceiveBallot {
        tracking: Some(tracking(9)),
        vitrine: Some(queue(at + 60)),
        ..required.clone()
    };
    let ReceiveOutcome::AlreadyReceived(answered) =
        f.store.receive_ballot(&again, Utc::now(), signature).await?
    else {
        panic!("the stored receipt expected")
    };
    assert_eq!(answered.tracking, Some(tracking(7)));
    assert_eq!(answered.vitrine.map(|e| e.leaf_hash), Some(entry.leaf_hash));
    // The voter's stages rebuild the entry at the same time.
    let stages = f.store.voter_ballot_stages(&f.event, &f.pseudonym).await?;
    let received = stages.iter().find(|s| s.stage == "received").unwrap();
    assert_eq!(received.accepted_at, at);
    f.cleanup().await
}

/// Integrated review item 2: a new ballot whose `received` entry the queue
/// refuses is not stored when the event logs `received` entries.
#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn a_refused_received_entry_stores_nothing() -> Result<()> {
    let f = Fixture::new().await?;
    let at = Utc::now().timestamp();
    let refused = ReceiveBallot {
        tracking: Some(tracking(7)),
        vitrine: Some(queue(at)),
        tracking_required: true,
        ..f.ballot()
    };
    assert_eq!(
        f.store.receive_ballot(&refused, Utc::now(), signature).await?,
        ReceiveOutcome::TrackingUnavailable
    );
    assert!(f
        .store
        .received_ballot_for_owner(
            &f.event,
            &f.election,
            &f.area,
            &f.pseudonym,
            "ABCD-1234",
            BallotIdentity::Pseudonym
        )
        .await?
        .is_none());
    // The same ballot, once the queue takes its entry, is stored with it.
    let live = real_queue(&f.store, at).await?;
    let ReceiveOutcome::Received(stored) = f
        .store
        .receive_ballot(
            &ReceiveBallot {
                vitrine: Some(live),
                ..refused.clone()
            },
            Utc::now(),
            signature,
        )
        .await?
    else {
        panic!("new receipt expected")
    };
    assert_eq!(stored.tracking, Some(tracking(7)));
    assert_eq!(queued_entries(&f.store, &live).await?, 1);
    f.cleanup().await
}

/// Integrated review item 3: the limit is a rolling window. Ballots not cast
/// received before the window don't count; audited ones in it do.
#[tokio::test]
#[ignore = "needs isolated ELECTORAL_LOG_TEST_DATABASE_URL"]
async fn the_received_limit_is_a_rolling_window() -> Result<()> {
    let f = Fixture::new().await?;
    let hashes: Vec<String> = (0..24).map(|i| format!("window-hash-{i}")).collect();
    let limit = ReceivedLimit {
        max: 3,
        window_seconds: 3_600,
    };
    let ballot = |i: usize| ReceiveBallot {
        ballot_hash: &hashes[i],
        tracking: Some(tracking(i as u8)),
        max_received: Some(limit),
        ..f.ballot()
    };
    let now = Utc::now();
    let two_hours_ago = now - chrono::Duration::hours(2);
    // Three ballots two hours ago, all audited: they filled the limit then.
    for i in 0..3 {
        let ReceiveOutcome::Received(stored) = f
            .store
            .receive_ballot(&ballot(i), two_hours_ago, fresh_signature)
            .await?
        else {
            panic!("ballot {i} should be received");
        };
        let (outcome, _) = f
            .store
            .audit_received_ballot_with_vitrine(
                &f.event,
                &f.election,
                &f.area,
                &f.pseudonym,
                &stored.ballot_id,
                None,
            )
            .await?;
        assert_eq!(outcome, AuditOutcome::Audited);
    }
    assert_eq!(
        f.store
            .receive_ballot(&ballot(3), two_hours_ago, fresh_signature)
            .await?,
        ReceiveOutcome::TooManyReceived
    );
    // An hour later they are out of the window: the voter can send again.
    for i in 4..7 {
        assert!(matches!(
            f.store.receive_ballot(&ballot(i), now, fresh_signature).await?,
            ReceiveOutcome::Received(_)
        ));
    }
    // Three in the window: the limit holds again.
    assert_eq!(
        f.store.receive_ballot(&ballot(7), now, fresh_signature).await?,
        ReceiveOutcome::TooManyReceived
    );
    // A retry of a held ballot is answered, in the window or not.
    assert!(matches!(
        f.store
            .receive_ballot(&ballot(0), now, fresh_signature)
            .await?,
        ReceiveOutcome::AlreadyReceived(_)
    ));
    f.cleanup().await
}
