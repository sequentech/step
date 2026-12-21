// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Spawn the shipped CLI on ballot database seal records and the records of
//! their boxes, built with electoral-log's seal modules.

use base64::Engine as _;
use electoral_log::database_seal::{
    build as build_database, BallotDatabaseSealManifest, DatabaseSealBox, DatabaseSealRecord,
    DATABASE_SEAL_FORMAT_V1,
};
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::seal::{
    ballot_hash, build as build_box, fingerprint, BallotBoxSealManifest, SealDisposition,
    SealEntry, SealRecord, SealRecordLogEntry, SealRecordNames, DEFAULT_SEAL_CHANNEL,
    SEAL_FORMAT_V2,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::RecordSerialize;

const TENANT: &str = "tenant";
const EVENT: &str = "event";
const LOG_UID: &str = "6f1c2b9e-4a7d-4e2f-9c3b-1d5e8a0f7b42";
const SEALED_AT: u64 = 1_841_396_480;

fn entry(content: &str, id: char, disposition: SealDisposition, weight: u64) -> SealEntry {
    SealEntry {
        ballot_hash: ballot_hash(content).unwrap(),
        ballot_id: std::iter::repeat(id).take(64).collect(),
        disposition,
        weight,
        channel: DEFAULT_SEAL_CHANNEL.to_string(),
    }
}

/// The seal record of one box, signed with `sk` as sender and system.
fn box_record(
    sk: &SigningKey,
    (election, election_name): (&str, &str),
    (area, area_name): (&str, &str),
    entries: Vec<SealEntry>,
) -> SealRecord {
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
    let message = Message::ballot_box_sealed_message(
        &built.manifest,
        built.hash,
        election_name,
        area_name,
        &signing,
    )
    .unwrap();
    SealRecord::from_parts(
        &built.bytes,
        &message.record_serialize().unwrap(),
        &VerificationKey::from_sk(sk).unwrap(),
        SealRecordNames {
            election_event: "General Election".to_string(),
            election: election_name.to_string(),
            area: area_name.to_string(),
        },
        None,
        SealRecordLogEntry {
            id: 48213,
            statement_kind: "BallotBoxSealed".to_string(),
            delivery_id: Some(format!("ballot-box-seal:{EVENT}:{election}:{area}")),
            log_uid: Some(LOG_UID.to_string()),
            leaf_index: Some(1342),
        },
    )
    .unwrap()
}

/// The ballots of the box of Post B in Area 1, whose voter voted three times.
fn revoted(latest: &str) -> Vec<SealEntry> {
    vec![
        entry("first", '1', SealDisposition::Replaced, 0),
        entry("second", '2', SealDisposition::Replaced, 0),
        entry(latest, '3', SealDisposition::Counted, 1),
    ]
}

/// The boxes of the sample event: one with revotes, one empty, one with a
/// voter who is not eligible.
fn box_records(sk: &SigningKey) -> Vec<SealRecord> {
    vec![
        box_record(
            sk,
            ("election-b", "Post B"),
            ("area-1", "Area 1"),
            revoted("latest"),
        ),
        box_record(
            sk,
            ("election-a", "Post A"),
            ("area-2", "Area 2"),
            Vec::new(),
        ),
        box_record(
            sk,
            ("election-a", "Post A"),
            ("area-1", "Area 1"),
            vec![
                entry("a", 'a', SealDisposition::Counted, 1),
                entry("b", 'b', SealDisposition::NotEligible, 0),
            ],
        ),
    ]
}

fn manifest_of(boxes: &[SealRecord]) -> BallotDatabaseSealManifest {
    BallotDatabaseSealManifest {
        format: DATABASE_SEAL_FORMAT_V1.to_string(),
        tenant_id: TENANT.to_string(),
        election_event_id: EVENT.to_string(),
        sealed_at: SEALED_AT,
        ballots_in_database: boxes.iter().map(|record| record.ballots.in_the_box).sum(),
        boxes: boxes
            .iter()
            .map(|record| DatabaseSealBox {
                election_id: record.election.id.clone(),
                area_id: record.area.id.clone(),
                seal_hash: hex::decode(&record.seal_hash).unwrap().try_into().unwrap(),
                ballots_in_box: record.ballots.in_the_box,
                ballots_counted: record.ballots.counted,
            })
            .collect(),
    }
}

/// The database record of `manifest`, signed with `sk` as sender and system.
fn database_record(sk: &SigningKey, manifest: BallotDatabaseSealManifest) -> DatabaseSealRecord {
    let built = build_database(manifest).unwrap();
    let signing = SigningData::new(sk.clone(), "", sk.clone());
    let message =
        Message::ballot_database_sealed_message(&built.manifest, built.hash, &signing).unwrap();
    DatabaseSealRecord::from_parts(
        &built.bytes,
        &message.record_serialize().unwrap(),
        &VerificationKey::from_sk(sk).unwrap(),
        "General Election".to_string(),
        SealRecordLogEntry {
            id: 48300,
            statement_kind: "BallotDatabaseSealed".to_string(),
            delivery_id: Some(format!("ballot-database-seal:{EVENT}")),
            log_uid: Some(LOG_UID.to_string()),
            leaf_index: Some(1350),
        },
    )
    .unwrap()
}

struct Sealed {
    sk: SigningKey,
    boxes: Vec<SealRecord>,
    record: DatabaseSealRecord,
}

fn sealed() -> Sealed {
    let sk = SigningKey::generate().unwrap();
    let boxes = box_records(&sk);
    let record = database_record(&sk, manifest_of(&boxes));
    Sealed { sk, boxes, record }
}

fn write_json(directory: &Path, name: &str, value: &impl serde::Serialize) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
    path
}

/// Writes the database record and the box records, and runs the verifier
/// on them with `args`.
fn verify(record: &DatabaseSealRecord, boxes: &[SealRecord], args: &[&str]) -> (Output, String) {
    let directory = tempfile::tempdir().unwrap();
    let record_path = write_json(directory.path(), "ballot-database.json", record);
    let box_paths: Vec<PathBuf> = boxes
        .iter()
        .enumerate()
        .map(|(index, item)| write_json(directory.path(), &format!("box-{index}.json"), item))
        .collect();
    let output = Command::new(env!("CARGO_BIN_EXE_step-cli"))
        .env("NO_COLOR", "1")
        .args(["step", "verify-ballot-database-seal"])
        .arg(record_path)
        .args(box_paths)
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (output, stdout)
}

fn assert_refused(
    record: &DatabaseSealRecord,
    boxes: &[SealRecord],
    args: &[&str],
    failed_line: &str,
) {
    let (output, stdout) = verify(record, boxes, args);
    assert!(!output.status.success(), "{stdout}");
    assert!(stdout.contains(failed_line), "{stdout}");
    assert!(stdout.trim_end().ends_with("Seal NOT valid"), "{stdout}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("the seal is not valid"),
        "{stdout}"
    );
}

#[test]
fn verify_database_seal_with_its_boxes_reports_each_box_and_exits_zero() {
    let sealed = sealed();
    let key = fingerprint(&VerificationKey::from_sk(&sealed.sk).unwrap()).unwrap();

    let (output, stdout) = verify(&sealed.record, &sealed.boxes, &[]);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains("Event         General Election (name not signed), ID event"));
    assert!(
        stdout.contains("Sealed at     2028-05-08 11:01:20 UTC"),
        "{stdout}"
    );
    assert!(stdout.contains("Ballot boxes  3"));
    assert!(stdout.contains("Ballots       5 in the database, 2 counted"));
    assert!(stdout.contains(&format!(
        "\n{}{}\n",
        " ".repeat(21),
        sealed.record.database_hash
    )));
    assert!(stdout.contains("✓ Ballot box         Post A, Area 2: 0 ballots, 0 counted"));
    assert!(stdout.contains("✓ Ballot box         Post B, Area 1: 3 ballots, 1 counted"));
    assert!(stdout.contains("✓ Ballot box         Post A, Area 1: 2 ballots, 1 counted"));
    assert!(stdout.contains(&format!(
        "- Log entry          leaf 1350 of log {LOG_UID} (not signed)"
    )));
    assert!(stdout.contains("the signed statement says 2028-05-08T11:01:20Z"));
    assert!(stdout.trim_end().ends_with(&format!(
        "Seal valid for key {key} (not checked against a key you trust: pass --expected-key)"
    )));

    let (output, stdout) = verify(&sealed.record, &sealed.boxes, &["--expected-key", &key]);
    assert!(output.status.success(), "{stdout}");
    assert!(stdout.contains(&format!("✓ Expected key       {key} is the key you gave")));
    assert!(stdout.trim_end().ends_with("\nSeal valid"), "{stdout}");
}

#[test]
fn verify_database_seal_alone_says_the_boxes_were_not_checked() {
    let sealed = sealed();
    let (output, stdout) = verify(&sealed.record, &[], &[]);
    assert!(output.status.success(), "{stdout}");
    let listed: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("              election "))
        .collect();
    assert_eq!(
        listed,
        [
            "              election election-a, area area-1: 2 ballots, 1 counted, seal hash",
            "              election election-a, area area-2: 0 ballots, 0 counted, seal hash",
            "              election election-b, area area-1: 3 ballots, 1 counted, seal hash",
        ],
        "{stdout}"
    );
    assert!(stdout.contains(&format!(
        "area-2: 0 ballots, 0 counted, seal hash\n                {}\n",
        sealed.boxes[1].seal_hash
    )));
    assert!(stdout.contains("- Ballot boxes       not checked (no box records given)"));
    assert!(stdout.contains("Seal valid for key"));
}

#[test]
fn verify_database_seal_with_a_changed_ballot_fails() {
    let sealed = sealed();

    // The box of Post B sealed again after its latest ballot changed: that
    // seal holds on its own, but it is not the one the database signed.
    let mut resealed = sealed.boxes.clone();
    resealed[0] = box_record(
        &sealed.sk,
        ("election-b", "Post B"),
        ("area-1", "Area 1"),
        revoted("changed"),
    );
    assert_refused(&sealed.record, &resealed, &[], "✗ Entries");

    // The box record's ballot changed without a new seal.
    let mut edited = sealed.boxes.clone();
    edited[0].entries[0].ballot_hash = ballot_hash("changed").unwrap();
    edited[0].entries.sort();
    assert_refused(
        &sealed.record,
        &edited,
        &[],
        "✗ Manifest           the ballot box of election election-b area area-1",
    );
}

#[test]
fn verify_database_seal_without_one_of_its_boxes_fails() {
    let sealed = sealed();
    let without_empty: Vec<SealRecord> = sealed
        .boxes
        .iter()
        .filter(|item| item.area.id != "area-2" || item.election.id != "election-a")
        .cloned()
        .collect();
    assert_refused(
        &sealed.record,
        &without_empty,
        &[],
        "1 of its boxes have no matching record",
    );
}

#[test]
fn verify_database_seal_tampered_record_fails() {
    let sealed = sealed();

    let mut count = sealed.record.clone();
    count.ballots.in_the_database += 1;
    assert_refused(&count, &[], &[], "✗ Entries");

    let mut box_hash = sealed.record.clone();
    box_hash.boxes[0].seal_hash = ballot_hash("changed").unwrap();
    assert_refused(&box_hash, &[], &[], "✗ Manifest");

    // A consistent edit: the boxes, the manifest bytes and the database hash
    // all change, but the signed statement still holds the old hash.
    let mut rebuilt = sealed.record.clone();
    let mut manifest = manifest_of(&sealed.boxes);
    manifest.boxes[0].seal_hash = ballot_hash("changed").unwrap();
    let built = build_database(manifest).unwrap();
    rebuilt.boxes = built.manifest.boxes.clone();
    rebuilt.manifest = base64::engine::general_purpose::STANDARD.encode(&built.bytes);
    rebuilt.database_hash = hex::encode(built.hash);
    assert_refused(&rebuilt, &[], &[], "✗ Seal hash");
}

#[test]
fn verify_database_seal_another_key_fails_the_expected_key() {
    let sealed = sealed();
    let other = VerificationKey::from_sk(&SigningKey::generate().unwrap()).unwrap();
    assert_refused(
        &sealed.record,
        &sealed.boxes,
        &["--expected-key", &fingerprint(&other).unwrap()],
        "✗ Expected key",
    );

    // A box record signed with another key than the database's.
    let mut other_key = sealed.boxes.clone();
    other_key[1] = box_record(
        &SigningKey::generate().unwrap(),
        ("election-a", "Post A"),
        ("area-2", "Area 2"),
        Vec::new(),
    );
    assert_refused(
        &sealed.record,
        &other_key,
        &[],
        "it is signed with another key",
    );
}

#[test]
fn verify_database_seal_box_record_renamed_fails_the_names() {
    let sealed = sealed();
    let mut renamed = sealed.boxes.clone();
    renamed[2].area.name = "Area 9".to_string();
    assert_refused(
        &sealed.record,
        &renamed,
        &[],
        "box-2.json: the record says Post A, Area 9",
    );
}
