// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::domain::StoredRecord;
use crate::messages::message::SigningData;
use crate::seal::{
    ballot_hash, build as build_box, BallotBoxSealManifest, SealDisposition, SealEntry,
    SealRecordNames, DEFAULT_SEAL_CHANNEL, SEAL_FORMAT_V2,
};
use voting_crypto::signing::SigningKey;

const TENANT: &str = "tenant";
const EVENT: &str = "event";
const SEALED_AT: u64 = 1_841_396_480;

fn entry(content: &str, id: &str, disposition: SealDisposition, weight: u64) -> SealEntry {
    SealEntry {
        ballot_hash: ballot_hash(content).unwrap(),
        ballot_id: id.to_string(),
        disposition,
        weight,
        channel: DEFAULT_SEAL_CHANNEL.to_string(),
    }
}

fn stored(delivery_id: &str, id: i64) -> StoredRecord {
    StoredRecord {
        delivery_id: delivery_id.to_string(),
        id,
        log_uid: uuid::Uuid::from_u128(7),
        leaf_index: id - 1,
    }
}

/// A box's seal record, signed with `sk` as sender and system.
fn box_record(sk: &SigningKey, election: &str, area: &str, entries: Vec<SealEntry>) -> SealRecord {
    let built = build_box(BallotBoxSealManifest {
        format: SEAL_FORMAT_V2.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        election_id: election.to_string(),
        area_id: area.to_string(),
        closed_at: 1_841_396_472,
        grace_deadline: 1_841_396_472,
        sealed_at: 1_841_396_474,
        close_request_id: None,
        eligible_voters: 10,
        entries,
    })
    .unwrap();
    let signing = SigningData::new(sk.clone(), "", sk.clone());
    let message =
        Message::ballot_box_sealed_message(&built.manifest, built.hash, election, area, &signing)
            .unwrap();
    SealRecord::from_parts(
        &built.bytes,
        &message.record_serialize().unwrap(),
        &VerificationKey::from_sk(sk).unwrap(),
        SealRecordNames {
            election_event: "Overseas Voting".to_string(),
            election: election.to_string(),
            area: area.to_string(),
        },
        None,
        SealRecordLogEntry::sealed(&stored("ballot-box-seal", 10)),
    )
    .unwrap()
}

/// The boxes of the sample event: one with a revote, one empty, one with a
/// voter who is not eligible.
fn box_records(sk: &SigningKey) -> Vec<SealRecord> {
    vec![
        box_record(
            sk,
            "election-b",
            "area-1",
            vec![
                entry("first", "id-1", SealDisposition::Replaced, 0),
                entry("second", "id-2", SealDisposition::Replaced, 0),
                entry("latest", "id-3", SealDisposition::Counted, 1),
            ],
        ),
        box_record(sk, "election-a", "area-2", Vec::new()),
        box_record(
            sk,
            "election-a",
            "area-1",
            vec![
                entry("a", "id-a", SealDisposition::Counted, 1),
                entry("b", "id-b", SealDisposition::NotEligible, 0),
            ],
        ),
    ]
}

fn seal_box_of(record: &SealRecord) -> DatabaseSealBox {
    DatabaseSealBox {
        election_id: record.election.id.clone(),
        area_id: record.area.id.clone(),
        seal_hash: hex::decode(&record.seal_hash).unwrap().try_into().unwrap(),
        ballots_in_box: record.ballots.in_the_box,
        ballots_counted: record.ballots.counted,
    }
}

fn manifest_of(boxes: &[SealRecord]) -> BallotDatabaseSealManifest {
    BallotDatabaseSealManifest {
        format: DATABASE_SEAL_FORMAT_V1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        sealed_at: SEALED_AT,
        ballots_in_database: boxes.iter().map(|record| record.ballots.in_the_box).sum(),
        boxes: boxes.iter().map(seal_box_of).collect(),
    }
}

/// The database record of `manifest`, its message sent by `sender` and
/// signed as system by `sk`.
fn database_record_by(
    sender: &SigningKey,
    sk: &SigningKey,
    manifest: BallotDatabaseSealManifest,
) -> DatabaseSealRecord {
    let built = build(manifest).unwrap();
    let signing = SigningData::new(sender.clone(), "", sk.clone());
    let message =
        Message::ballot_database_sealed_message(&built.manifest, built.hash, &signing).unwrap();
    DatabaseSealRecord::from_parts(
        &built.bytes,
        &message.record_serialize().unwrap(),
        &VerificationKey::from_sk(sk).unwrap(),
        "Overseas Voting".to_string(),
        SealRecordLogEntry::database_sealed(&stored("ballot-database-seal:event", 20)),
    )
    .unwrap()
}

fn database_record(sk: &SigningKey, boxes: &[SealRecord]) -> DatabaseSealRecord {
    database_record_by(sk, sk, manifest_of(boxes))
}

fn step_of(result: Result<DatabaseSealCheck, SealCheckError>) -> SealCheckStep {
    result.expect_err("the record must be refused").step
}

#[test]
fn build_sorts_the_boxes_by_election_and_area() {
    let sk = SigningKey::generate().unwrap();
    let built = build(manifest_of(&box_records(&sk))).unwrap();
    let order: Vec<(&str, &str)> = built
        .manifest
        .boxes
        .iter()
        .map(|item| (item.election_id.as_str(), item.area_id.as_str()))
        .collect();
    assert_eq!(
        order,
        [
            ("election-a", "area-1"),
            ("election-a", "area-2"),
            ("election-b", "area-1")
        ]
    );
    assert_eq!(built.bytes, built.manifest.to_bytes().unwrap());
    assert_eq!(built.hash, database_hash(&built.bytes).unwrap());
    assert_eq!(
        BallotDatabaseSealManifest::from_bytes(&built.bytes).unwrap(),
        built.manifest
    );
}

#[test]
fn the_record_with_its_boxes_verifies_and_counts_every_ballot() {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);
    assert_eq!(record.ballots.in_the_database, 5);
    assert_eq!(record.ballots.counted, 2);
    assert_eq!(record.log_entry.statement_kind, "BallotDatabaseSealed");
    let check = verify_database_with_boxes(&record, &boxes, None).unwrap();
    assert_eq!(check.manifest.boxes.len(), 3);
    assert_eq!(check.message.statement.head.timestamp, SEALED_AT);
    assert_eq!(check.message.election_id, None);
    assert_eq!(check.message.area_id, None);
    assert_eq!(
        check.message.statement.head.description,
        "Ballot database sealed: 5 ballots in 3 ballot boxes, 2 counted."
    );
    let key = ExpectedKey::PublicKey(VerificationKey::from_sk(&sk).unwrap());
    verify_database_record(&record, Some(&key)).unwrap();

    let json = serde_json::to_string(&record).unwrap();
    let read: DatabaseSealRecord = serde_json::from_str(&json).unwrap();
    verify_database_with_boxes(&read, &boxes, None).unwrap();
}

#[test]
fn an_empty_box_is_one_of_the_sealed_boxes() {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);
    let empty = record
        .boxes
        .iter()
        .find(|item| item.area_id == "area-2")
        .unwrap();
    assert_eq!((empty.ballots_in_box, empty.ballots_counted), (0, 0));

    let without_empty: Vec<SealRecord> = boxes
        .iter()
        .filter(|item| item.area.id != "area-2")
        .cloned()
        .collect();
    assert_eq!(
        step_of(verify_database_with_boxes(&record, &without_empty, None)),
        SealCheckStep::Entries
    );

    let only_empty = vec![box_record(&sk, "election-a", "area-2", Vec::new())];
    let record = database_record(&sk, &only_empty);
    assert_eq!(record.ballots.in_the_database, 0);
    verify_database_with_boxes(&record, &only_empty, None).unwrap();
}

#[test]
fn a_box_with_revotes_counts_every_ballot_and_only_the_latest() {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);
    let revoted = record
        .boxes
        .iter()
        .find(|item| item.election_id == "election-b")
        .unwrap();
    assert_eq!((revoted.ballots_in_box, revoted.ballots_counted), (3, 1));

    let mut manifest = manifest_of(&boxes);
    manifest.ballots_in_database -= 2;
    assert_eq!(
        check_manifest(&build(manifest).unwrap().manifest)
            .unwrap_err()
            .step,
        SealCheckStep::Entries
    );
}

#[test]
fn a_changed_ballot_fails_verification() {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);

    // The box sealed again with one ballot changed: its seal verifies, but
    // its hash is not the one the database seal signed.
    let mut changed = boxes.clone();
    changed[0] = box_record(
        &sk,
        "election-b",
        "area-1",
        vec![
            entry("first", "id-1", SealDisposition::Replaced, 0),
            entry("second", "id-2", SealDisposition::Replaced, 0),
            entry("changed", "id-3", SealDisposition::Counted, 1),
        ],
    );
    verify_record(&changed[0], None).unwrap();
    let error = verify_database_with_boxes(&record, &changed, None).unwrap_err();
    assert_eq!(error.step, SealCheckStep::Entries);

    // The box record's ballot changed without a new seal.
    let mut edited = boxes.clone();
    edited[0].entries[0].ballot_hash = ballot_hash("changed").unwrap();
    edited[0].entries.sort();
    let error = verify_database_with_boxes(&record, &edited, None).unwrap_err();
    assert_eq!(error.step, SealCheckStep::Manifest);
    assert!(error.reason.contains("election-b area area-1"), "{error}");

    // The database record's box hash changed.
    let mut tampered = record.clone();
    tampered.boxes[0].seal_hash = ballot_hash("changed").unwrap();
    assert_eq!(
        step_of(verify_database_record(&tampered, None)),
        SealCheckStep::Manifest
    );
}

#[test]
fn the_manifest_rules_refuse_what_the_sealer_never_writes() {
    let sk = SigningKey::generate().unwrap();
    let sorted = build(manifest_of(&box_records(&sk))).unwrap().manifest;
    check_manifest(&sorted).unwrap();

    let mut unknown = sorted.clone();
    unknown.format = "step/ballot-database-seal/v0".to_string();
    assert_eq!(
        check_manifest(&unknown).unwrap_err().step,
        SealCheckStep::Format
    );

    let mut unsorted = sorted.clone();
    unsorted.boxes.swap(0, 1);
    assert!(check_manifest(&unsorted)
        .unwrap_err()
        .reason
        .contains("not sorted"));

    let mut twice = sorted.clone();
    twice.boxes[1] = twice.boxes[0].clone();
    twice.ballots_in_database = twice.boxes.iter().map(|item| item.ballots_in_box).sum();
    assert!(check_manifest(&twice)
        .unwrap_err()
        .reason
        .contains("listed twice"));

    let mut over = sorted.clone();
    over.boxes[0].ballots_counted = over.boxes[0].ballots_in_box + 1;
    assert_eq!(
        check_manifest(&over).unwrap_err().step,
        SealCheckStep::Entries
    );

    let mut overflow = sorted.clone();
    overflow.boxes[0].ballots_in_box = u64::MAX;
    overflow.boxes[2].ballots_in_box = 1;
    assert!(check_manifest(&overflow)
        .unwrap_err()
        .reason
        .contains("overflow"));
}

#[test]
fn a_record_is_refused_when_it_was_not_signed_as_it_says() {
    let sk = SigningKey::generate().unwrap();
    let other = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);

    let mut hash = record.clone();
    hash.database_hash = hex::encode(ballot_hash("other").unwrap());
    assert_eq!(
        step_of(verify_database_record(&hash, None)),
        SealCheckStep::SealHash
    );

    let mut counted = record.clone();
    counted.ballots.counted += 1;
    assert_eq!(
        step_of(verify_database_record(&counted, None)),
        SealCheckStep::Manifest
    );

    let mut readable = record.clone();
    readable.message["statement"]["head"]["timestamp"] = serde_json::json!(1);
    assert_eq!(
        step_of(verify_database_record(&readable, None)),
        SealCheckStep::Message
    );

    let mut key = record.clone();
    key.system_public_key = VerificationKey::from_sk(&other)
        .unwrap()
        .to_b64_string()
        .unwrap();
    assert_eq!(
        step_of(verify_database_record(&key, None)),
        SealCheckStep::SystemSignature
    );

    let expected = ExpectedKey::PublicKey(VerificationKey::from_sk(&other).unwrap());
    assert_eq!(
        step_of(verify_database_record(&record, Some(&expected))),
        SealCheckStep::Key
    );

    let not_system = database_record_by(&other, &sk, manifest_of(&boxes));
    assert_eq!(
        step_of(verify_database_record(&not_system, None)),
        SealCheckStep::SenderSignature
    );

    let mut box_message = record.clone();
    box_message.message = boxes[0].message.clone();
    box_message.message_b64 = boxes[0].message_b64.clone();
    assert_eq!(
        step_of(verify_database_record(&box_message, None)),
        SealCheckStep::Message
    );
}

#[test]
fn box_records_of_another_event_or_key_are_refused() {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, &boxes);

    let mut twice = boxes.clone();
    twice.push(boxes[0].clone());
    assert_eq!(
        step_of(verify_database_with_boxes(&record, &twice, None)),
        SealCheckStep::Entries
    );

    let other = SigningKey::generate().unwrap();
    let mut other_key = boxes.clone();
    other_key[1] = box_record(&other, "election-a", "area-2", Vec::new());
    assert_eq!(
        step_of(verify_database_with_boxes(&record, &other_key, None)),
        SealCheckStep::Key
    );
}
