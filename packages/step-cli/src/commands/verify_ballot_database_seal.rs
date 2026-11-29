// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! `step-cli step verify-ballot-database-seal`: checks the seal record of an
//! election event's whole ballot database offline (VOTE-FREEZE) and, given
//! the seal records of its ballot boxes, that they are exactly its boxes.

use super::verify_ballot_box_seal::{
    header, line, log_entry_text, names_are_signed, print_failure, readable_time, thousands, Mark,
    LABEL_WIDTH,
};
use anyhow::{anyhow, Context, Result};
use clap::Args;
use colored::Colorize;
use electoral_log::database_seal::{
    verify_database_record, verify_database_with_boxes, DatabaseSealCheck, DatabaseSealRecord,
};
use electoral_log::seal::{format_time, verify_record, ExpectedKey, SealRecord};
use std::path::Path;

#[derive(Args)]
#[command(about = "Verify a ballot database seal record offline")]
pub struct VerifyBallotDatabaseSeal {
    /// The ballot database seal record (JSON).
    record: String,

    /// The seal records of the event's ballot boxes (JSON). Given, they must
    /// be exactly the database's boxes.
    box_records: Vec<String>,

    /// The key you trust: its base64 public key or its 128-bit fingerprint
    /// (32 hex digits).
    #[arg(long)]
    expected_key: Option<String>,
}

/// A box record and the file it was read from.
struct BoxRecord {
    path: String,
    record: SealRecord,
}

impl VerifyBallotDatabaseSeal {
    /// Prints the report. Any failed check is an error, so the exit status
    /// is nonzero.
    pub fn run(&self) -> Result<()> {
        let text = std::fs::read_to_string(&self.record)
            .with_context(|| format!("cannot read {}", self.record))?;
        let record: DatabaseSealRecord = serde_json::from_str(&text)
            .with_context(|| format!("{} is not a ballot database seal record", self.record))?;
        let boxes = self
            .box_records
            .iter()
            .map(|path| {
                let text =
                    std::fs::read_to_string(path).with_context(|| format!("cannot read {path}"))?;
                let record: SealRecord = serde_json::from_str(&text)
                    .with_context(|| format!("{path} is not a ballot box seal record"))?;
                Ok(BoxRecord {
                    path: path.clone(),
                    record,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let expected_key = self
            .expected_key
            .as_deref()
            .map(ExpectedKey::parse)
            .transpose()
            .context("--expected-key")?;
        let key_was_expected = expected_key.is_some();

        let verified = if boxes.is_empty() {
            verify_database_record(&record, expected_key.as_ref())
        } else {
            let box_records: Vec<SealRecord> = boxes.iter().map(|b| b.record.clone()).collect();
            verify_database_with_boxes(&record, &box_records, expected_key.as_ref())
        };
        let check = match verified {
            Ok(check) => check,
            Err(error) => {
                header(
                    "Record",
                    &format!(
                        "{}: election event {} (not verified)",
                        self.record, record.election_event.id
                    ),
                );
                println!();
                print_failure(&error);
                return not_valid(error.to_string());
            }
        };

        print_header(&record, &check);
        println!();
        print_checks(&record, &check, key_was_expected);
        if !print_boxes(&boxes, expected_key.as_ref()) {
            return not_valid(
                "the names of a ballot box record differ from its signed seal".to_string(),
            );
        }

        println!();
        let verdict = if key_was_expected {
            "Seal valid".to_string()
        } else {
            format!(
                "Seal valid for key {} (not checked against a key you trust: pass --expected-key)",
                check.system_key_fingerprint
            )
        };
        println!("{}", verdict.green().bold());
        Ok(())
    }
}

fn not_valid(reason: String) -> Result<()> {
    println!();
    println!("{}", "Seal NOT valid".red().bold());
    Err(anyhow!("the seal is not valid: {reason}"))
}

fn print_header(record: &DatabaseSealRecord, check: &DatabaseSealCheck) {
    let manifest = &check.manifest;
    header(
        "Event",
        &format!(
            "{} (name not signed), ID {}",
            record.election_event.name, manifest.election_event_id
        ),
    );
    header("Sealed at", &readable_time(manifest.sealed_at));
    header(
        "Ballots",
        &format!(
            "{} in the database, {} counted",
            thousands(manifest.ballots_in_database),
            thousands(manifest.ballots_counted())
        ),
    );
    header("Ballot boxes", &thousands(manifest.boxes.len() as u64));
    for item in &manifest.boxes {
        header(
            "",
            &format!(
                "election {}, area {}: {} ballots, {} counted, seal hash",
                item.election_id,
                item.area_id,
                thousands(item.ballots_in_box),
                thousands(item.ballots_counted)
            ),
        );
        header("", &format!("  {}", hex::encode(item.seal_hash)));
    }
}

/// Prints what a valid record proves. Without an expected key, nothing ties
/// the record's key to the election event.
fn print_checks(record: &DatabaseSealRecord, check: &DatabaseSealCheck, key_was_expected: bool) {
    let manifest = &check.manifest;
    let fingerprint = &check.system_key_fingerprint;
    let indent = " ".repeat(LABEL_WIDTH + 3);

    line(
        Mark::Pass,
        "Entries",
        &format!(
            "{} ballot boxes, sorted by election and area, none twice; their ballots add up to the database's",
            thousands(manifest.boxes.len() as u64)
        ),
    );
    line(
        Mark::Pass,
        "Manifest",
        "rebuilt from the record's fields: the same bytes as the record's",
    );
    line(
        Mark::Pass,
        "Database hash",
        "the SHA-512 of the manifest is the hash in the signed statement:",
    );
    println!("{indent}{}", hex::encode(check.database_hash));
    line(
        Mark::Pass,
        "Statement",
        "names this election event, its ballot boxes and their counts",
    );
    line(
        Mark::Pass,
        "System signature",
        &if key_was_expected {
            format!("Ed25519, election event key {fingerprint}")
        } else {
            format!("Ed25519, signed by the record's key {fingerprint}")
        },
    );
    if key_was_expected {
        line(
            Mark::Pass,
            "Expected key",
            &format!("{fingerprint} is the key you gave"),
        );
    } else {
        line(
            Mark::Warn,
            "Expected key",
            &format!(
                "not checked (no --expected-key): compare {fingerprint} with the key you trust"
            ),
        );
    }
    line(
        Mark::Pass,
        "Sender signature",
        "a system entry: the sender is the same key",
    );
    let signed_time = format_time(check.message.statement.head.timestamp)
        .unwrap_or_else(|_| check.message.statement.head.timestamp.to_string());
    line(
        Mark::Pass,
        "Time",
        &format!("the signed statement says {signed_time}"),
    );
    line(
        Mark::NotChecked,
        "Log entry",
        &format!(
            "{} (not signed): check that the bulletin board's BallotDatabaseSealed entry for this event has this database hash",
            log_entry_text(&record.log_entry)
        ),
    );
}

/// One line per box record: each is one of the database's boxes, with the
/// seal hash and counts the database signed. Returns whether every record's
/// names are those of its signed seal.
fn print_boxes(boxes: &[BoxRecord], expected_key: Option<&ExpectedKey>) -> bool {
    if boxes.is_empty() {
        line(
            Mark::NotChecked,
            "Ballot boxes",
            "not checked (no box records given): pass each box's seal record to check it against the database",
        );
        return true;
    }
    let mut names_ok = true;
    for item in boxes {
        let record = &item.record;
        let file = Path::new(&item.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| item.path.clone());
        let check = match verify_record(record, expected_key) {
            Ok(check) => check,
            Err(error) => {
                line(Mark::Fail, "Ballot box", &format!("{file}: {error}"));
                names_ok = false;
                continue;
            }
        };
        if names_are_signed(record, &check) {
            line(
                Mark::Pass,
                "Ballot box",
                &format!(
                    "{}, {}: {} ballots, {} counted; the seal hash the database signed ({file})",
                    record.election.name,
                    record.area.name,
                    thousands(check.manifest.ballots_in_box()),
                    thousands(check.manifest.ballots_counted())
                ),
            );
        } else {
            line(
                Mark::Fail,
                "Ballot box",
                &format!(
                    "{file}: the record says {}, {}; the signed statement says \"{}\"",
                    record.election.name,
                    record.area.name,
                    check.message.statement.head.description
                ),
            );
            names_ok = false;
        }
    }
    names_ok
}
