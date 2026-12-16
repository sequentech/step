// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Ballot database seal (VOTE-FREEZE): one signed hash over the seals of
//! every ballot box of an election event, made once all of them are sealed.
//!
//! The manifest lists each box's seal hash and counts, sorted by election
//! and area. Each box seal covers every ballot of its box, so the two levels
//! together cover every ballot row of the event's database. Its SHA-512 (the
//! database hash) goes to the event's electoral log in a signed
//! `BallotDatabaseSealed` statement.

use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose, Engine as _};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use voting_crypto::hash::{hash_to_array, Hash};
use voting_crypto::signing::VerificationKey;
use voting_crypto::{RecordDeserialize, RecordSerialize};

use crate::messages::message::Message;
use crate::messages::statement::{StatementBody, StatementType};
use crate::seal::{
    check_signatures, fail, format_time, hash_hex, parse_time, verify_record, ExpectedKey,
    SealCheckError, SealCheckStep, SealRecord, SealRecordLogEntry, SealRecordNamed,
};

/// The manifest format this module writes and reads.
pub const DATABASE_SEAL_FORMAT_V1: &str = "step/ballot-database-seal/v1";

/// One sealed ballot box of the event. Boxes are ordered by every field in
/// turn, which is (election, area) first.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    Clone,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
)]
pub struct DatabaseSealBox {
    pub election_id: String,
    pub area_id: String,
    /// The box's seal hash: SHA-512 of its manifest. Hex in JSON.
    #[serde(with = "hash_hex")]
    pub seal_hash: Hash,
    pub ballots_in_box: u64,
    pub ballots_counted: u64,
}

/// The sealed contents of an event's ballot database. Its Borsh bytes are
/// what is hashed and stored; field order is part of the format.
#[derive(BorshSerialize, BorshDeserialize, Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BallotDatabaseSealManifest {
    /// [`DATABASE_SEAL_FORMAT_V1`].
    pub format: String,
    pub tenant_id: String,
    pub election_event_id: String,
    /// Unix seconds.
    pub sealed_at: u64,
    /// Every ballot row of the event, in any status.
    pub ballots_in_database: u64,
    /// One per ballot box seal of the event, empty boxes included. Sorted,
    /// see [`build`].
    pub boxes: Vec<DatabaseSealBox>,
}

impl BallotDatabaseSealManifest {
    /// The boxes' counted ballots, added up.
    pub fn ballots_counted(&self) -> u64 {
        self.boxes
            .iter()
            .fold(0u64, |sum, item| sum.saturating_add(item.ballots_counted))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(self.record_serialize()?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Ok(Self::record_deserialize(bytes)?)
    }
}

/// A manifest with its boxes sorted, its exact bytes and its database hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltDatabaseSeal {
    pub manifest: BallotDatabaseSealManifest,
    pub bytes: Vec<u8>,
    pub hash: Hash,
}

/// SHA-512 of the manifest bytes.
pub fn database_hash(manifest_bytes: &[u8]) -> Result<Hash> {
    Ok(hash_to_array(manifest_bytes)?)
}

/// Sorts the boxes, serializes the manifest and hashes it. The caller sets
/// every other field, the format included.
pub fn build(mut manifest: BallotDatabaseSealManifest) -> Result<BuiltDatabaseSeal> {
    manifest.boxes.sort();
    let bytes = manifest.to_bytes()?;
    let hash = database_hash(&bytes)?;
    Ok(BuiltDatabaseSeal {
        manifest,
        bytes,
        hash,
    })
}

/// The rules every manifest the sealer writes follows: the format, the
/// boxes in (election, area) order with none listed twice, no box counting
/// more ballots than it holds, and the boxes' ballots adding up to the
/// database's.
pub fn check_manifest(manifest: &BallotDatabaseSealManifest) -> Result<(), SealCheckError> {
    if manifest.format != DATABASE_SEAL_FORMAT_V1 {
        return fail(
            SealCheckStep::Format,
            format!("unknown format {}", manifest.format),
        );
    }
    for pair in manifest.boxes.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        let order =
            (&first.election_id, &first.area_id).cmp(&(&second.election_id, &second.area_id));
        match order {
            std::cmp::Ordering::Less => {}
            std::cmp::Ordering::Equal => {
                return fail(
                    SealCheckStep::Entries,
                    format!(
                        "the ballot box of election {} area {} is listed twice",
                        second.election_id, second.area_id
                    ),
                )
            }
            std::cmp::Ordering::Greater => {
                return fail(
                    SealCheckStep::Entries,
                    "the ballot boxes are not sorted by election and area",
                )
            }
        }
    }
    let mut in_boxes = 0u64;
    for item in &manifest.boxes {
        if item.ballots_counted > item.ballots_in_box {
            return fail(
                SealCheckStep::Entries,
                format!(
                    "the ballot box of election {} area {} counts {} of its {} ballots",
                    item.election_id, item.area_id, item.ballots_counted, item.ballots_in_box
                ),
            );
        }
        in_boxes = match in_boxes.checked_add(item.ballots_in_box) {
            Some(sum) => sum,
            None => return fail(SealCheckStep::Entries, "the ballot counts overflow"),
        };
    }
    if in_boxes != manifest.ballots_in_database {
        return fail(
            SealCheckStep::Entries,
            format!(
                "the ballot boxes hold {in_boxes} ballots but the database {}",
                manifest.ballots_in_database
            ),
        );
    }
    Ok(())
}

/// Checks a signed `BallotDatabaseSealed` message against a manifest and its
/// exact bytes: the manifest's own rules ([`check_manifest`]), the hash, the
/// statement's event and counts, and the seal time. Signatures are not
/// checked here. Returns the database hash.
pub fn check_statement(
    message: &Message,
    manifest: &BallotDatabaseSealManifest,
    manifest_bytes: &[u8],
) -> Result<Hash, SealCheckError> {
    check_manifest(manifest)?;
    let hash = database_hash(manifest_bytes)
        .or_else(|error| fail(SealCheckStep::SealHash, error.to_string()))?;
    let StatementBody::BallotDatabaseSealed(signed_hash, boxes, in_database, counted) =
        &message.statement.body
    else {
        return fail(
            SealCheckStep::Statement,
            "the message is not a BallotDatabaseSealed statement",
        );
    };
    if !matches!(
        message.statement.head.kind,
        StatementType::BallotDatabaseSealed
    ) {
        return fail(
            SealCheckStep::Statement,
            "the statement's kind is not BallotDatabaseSealed",
        );
    }
    if signed_hash.to_inner() != hash {
        return fail(
            SealCheckStep::SealHash,
            format!(
                "SHA-512 {} is not the hash in the signed statement ({})",
                hex::encode(hash),
                signed_hash.to_hex()
            ),
        );
    }
    let mut differs = Vec::new();
    if message.statement.head.event.0 != manifest.election_event_id {
        differs.push("election event");
    }
    if *boxes != manifest.boxes.len() as u64 {
        differs.push("ballot boxes");
    }
    if *in_database != manifest.ballots_in_database {
        differs.push("ballots in the database");
    }
    if *counted != manifest.ballots_counted() {
        differs.push("ballots counted");
    }
    if !differs.is_empty() {
        return fail(
            SealCheckStep::Statement,
            format!(
                "the statement's {} differ from the manifest's",
                differs.join(", ")
            ),
        );
    }
    if message.statement.head.timestamp != manifest.sealed_at {
        return fail(
            SealCheckStep::Time,
            format!(
                "the signed statement says {}, the manifest {}",
                message.statement.head.timestamp, manifest.sealed_at
            ),
        );
    }
    Ok(hash)
}

// ---------------------------------------------------------------------------
// Seal record (one JSON file per election event, public or restricted)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct DatabaseSealRecordBallots {
    pub in_the_database: u64,
    pub counted: u64,
}

/// The seal record of an event's ballot database, published like the box
/// records, by the event's Seal Record Publication policy.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DatabaseSealRecord {
    pub format: String,
    pub tenant_id: String,
    pub election_event: SealRecordNamed,
    /// RFC 3339 UTC to the second, e.g. `2028-05-08T11:01:12Z`.
    pub sealed_at: String,
    pub ballots: DatabaseSealRecordBallots,
    /// The manifest's boxes, in manifest order.
    pub boxes: Vec<DatabaseSealBox>,
    /// Hex SHA-512 of the manifest.
    pub database_hash: String,
    pub log_entry: SealRecordLogEntry,
    /// Base64 SPKI DER of the key that signs the event's electoral log.
    pub system_public_key: String,
    /// The signed message, readable. Must equal `message_b64` decoded.
    pub message: serde_json::Value,
    /// The signed message's Borsh bytes, base64, exactly as the log stores
    /// them.
    pub message_b64: String,
    /// The manifest's Borsh bytes, base64.
    pub manifest: String,
}

impl DatabaseSealRecord {
    /// Builds the record from the manifest and the signed message, both
    /// exactly as signed, and where the log stores the message.
    pub fn from_parts(
        manifest_bytes: &[u8],
        signed_message: &[u8],
        system_pk: &VerificationKey,
        election_event_name: String,
        log_entry: SealRecordLogEntry,
    ) -> Result<DatabaseSealRecord> {
        let manifest = BallotDatabaseSealManifest::from_bytes(manifest_bytes)
            .context("the manifest does not decode")?;
        let message = Message::record_deserialize(signed_message)
            .map_err(|error| anyhow!("the message does not decode: {error}"))?;
        Ok(DatabaseSealRecord {
            format: manifest.format.clone(),
            tenant_id: manifest.tenant_id.clone(),
            election_event: SealRecordNamed {
                id: manifest.election_event_id.clone(),
                name: election_event_name,
            },
            sealed_at: format_time(manifest.sealed_at)?,
            ballots: DatabaseSealRecordBallots {
                in_the_database: manifest.ballots_in_database,
                counted: manifest.ballots_counted(),
            },
            boxes: manifest.boxes.clone(),
            database_hash: hex::encode(database_hash(manifest_bytes)?),
            log_entry,
            system_public_key: system_pk.to_b64_string()?,
            message: serde_json::to_value(&message)?,
            message_b64: general_purpose::STANDARD.encode(signed_message),
            manifest: general_purpose::STANDARD.encode(manifest_bytes),
        })
    }
}

// ---------------------------------------------------------------------------
// Verification
// ---------------------------------------------------------------------------

/// What a valid database record proves, for the verifier's report.
#[derive(Debug)]
pub struct DatabaseSealCheck {
    pub manifest: BallotDatabaseSealManifest,
    pub message: Message,
    pub database_hash: Hash,
    pub system_key_fingerprint: String,
}

/// Verifies a database seal record offline: the manifest rebuilt from the
/// record's fields equals its bytes, its hash is the signed one, the
/// statement matches the manifest, both signatures hold, the sender is the
/// system key and, when one is expected, the key is the expected one.
pub fn verify_database_record(
    record: &DatabaseSealRecord,
    expected_key: Option<&ExpectedKey>,
) -> Result<DatabaseSealCheck, SealCheckError> {
    use SealCheckStep as Step;
    if record.format != DATABASE_SEAL_FORMAT_V1 {
        return fail(Step::Format, format!("unknown format {}", record.format));
    }
    let rebuilt = BallotDatabaseSealManifest {
        format: record.format.clone(),
        tenant_id: record.tenant_id.clone(),
        election_event_id: record.election_event.id.clone(),
        sealed_at: parse_time(&record.sealed_at)
            .or_else(|error| fail(Step::Manifest, error.to_string()))?,
        ballots_in_database: record.ballots.in_the_database,
        boxes: record.boxes.clone(),
    };
    check_manifest(&rebuilt)?;
    let rebuilt_bytes = rebuilt
        .to_bytes()
        .or_else(|error| fail(Step::Manifest, error.to_string()))?;
    let record_bytes = general_purpose::STANDARD
        .decode(&record.manifest)
        .or_else(|error| {
            fail(
                Step::Manifest,
                format!("the manifest is not base64: {error}"),
            )
        })?;
    if rebuilt_bytes != record_bytes {
        return fail(
            Step::Manifest,
            "the manifest rebuilt from the record's fields differs from the record's",
        );
    }
    if record.ballots.counted != rebuilt.ballots_counted() {
        return fail(
            Step::Manifest,
            "the record's counted ballots differ from its boxes'",
        );
    }

    let message_bytes = general_purpose::STANDARD
        .decode(&record.message_b64)
        .or_else(|error| fail(Step::Message, format!("the message is not base64: {error}")))?;
    let message = Message::record_deserialize(&message_bytes).or_else(|error| {
        fail(
            Step::Message,
            format!("the message does not decode: {error}"),
        )
    })?;
    let readable =
        serde_json::to_value(&message).or_else(|error| fail(Step::Message, error.to_string()))?;
    if readable != record.message {
        return fail(
            Step::Message,
            "the readable message differs from the signed bytes",
        );
    }
    if message.election_id.is_some() || message.area_id.is_some() {
        return fail(
            Step::Message,
            "the log row of a database seal names an election or an area",
        );
    }

    let hash = check_statement(&message, &rebuilt, &record_bytes)?;
    if hex::encode(hash) != record.database_hash.to_ascii_lowercase() {
        return fail(
            Step::SealHash,
            "the record's database hash is not the manifest's SHA-512",
        );
    }
    let system_key_fingerprint =
        check_signatures(&message, &record.system_public_key, expected_key)?;
    Ok(DatabaseSealCheck {
        manifest: rebuilt,
        message,
        database_hash: hash,
        system_key_fingerprint,
    })
}

/// Verifies a database seal record and the seal records of its boxes: each
/// box record as [`verify_record`] does, of the same tenant and event and
/// signed with the same key, and together exactly the database's boxes,
/// with the same seal hashes and counts.
pub fn verify_database_with_boxes(
    record: &DatabaseSealRecord,
    box_records: &[SealRecord],
    expected_key: Option<&ExpectedKey>,
) -> Result<DatabaseSealCheck, SealCheckError> {
    use SealCheckStep as Step;
    let check = verify_database_record(record, expected_key)?;
    let mut listed = Vec::with_capacity(box_records.len());
    for box_record in box_records {
        let named = |error: SealCheckError| SealCheckError {
            step: error.step,
            reason: format!(
                "the ballot box of election {} area {}: {}",
                box_record.election.id, box_record.area.id, error.reason
            ),
        };
        let box_check = verify_record(box_record, expected_key).map_err(named)?;
        if box_record.tenant_id != record.tenant_id
            || box_record.election_event.id != record.election_event.id
        {
            return Err(named(SealCheckError {
                step: Step::Entries,
                reason: "it is of another election event".to_string(),
            }));
        }
        if box_record.system_public_key != record.system_public_key {
            return Err(named(SealCheckError {
                step: Step::Key,
                reason: "it is signed with another key".to_string(),
            }));
        }
        listed.push(DatabaseSealBox {
            election_id: box_check.manifest.election_id.clone(),
            area_id: box_check.manifest.area_id.clone(),
            seal_hash: box_check.seal_hash,
            ballots_in_box: box_check.manifest.ballots_in_box(),
            ballots_counted: box_check.manifest.ballots_counted(),
        });
    }
    listed.sort();
    if listed != check.manifest.boxes {
        let sealed = &check.manifest.boxes;
        let missing = sealed.iter().filter(|item| !listed.contains(item)).count();
        let extra = listed.iter().filter(|item| !sealed.contains(item)).count();
        return fail(
            Step::Entries,
            format!(
                "the ballot box records are not the database's boxes: {missing} of its boxes \
                 have no matching record, {extra} records match none of its boxes"
            ),
        );
    }
    Ok(check)
}

#[cfg(test)]
#[path = "../tests/support/database_seal_tests.rs"]
mod tests;
