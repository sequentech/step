// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What the ballot box signs when it receives a ballot and when that ballot is
//! cast, and the keys and IDs that follow from the first.
//!
//! The ballot box signs only what it stores, so a Received or a Cast receipt
//! signature that verifies against the published ballot box key is proof of
//! storage. Two IDs name a received ballot:
//!
//! - The **Tracking ID** is what voters see and what the Vitrine `ballots`
//!   log holds as `ballot_id`. Version 3 (`tracking_v3`) is
//!   `H(ballot-id/v3, c, r)`: `c` commits to the encrypted ballot's hash, the
//!   voter's public key and a log head the device verified, and `r` is the
//!   ballot box's VRF output over `c` (`crate::vrf`). The device shows it only
//!   once it has checked the VRF proof. Version 2 (`tracking_id`, a digest of
//!   the ballot hash and the voter's key) stays for ballots stored before v3.
//! - The **receipt key** (`ReceivedBallot::ballot_id`) is the ballot box's
//!   own key for the stored ballot: a hash of the voter-signed ballot and of
//!   the Received signature. It is free of collisions, which a 40-bit Tracking
//!   ID prefix is not, and the voter casts by signing it with the key that
//!   signed the ballot. It is internal: no screen shows it.

use crate::ballot::BallotBoxKey;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use voting_crypto::hash::{hash_sha256, hash_to_array};
use voting_crypto::signing::{Signature, SigningKey, VerificationKey};

const RECEIVED_STATEMENT_DOMAIN: &str = "step/ballot-received/v1";
const BALLOT_ID_DOMAIN: &str = "step/ballot-id/v1";
const TRACKING_ID_DOMAIN: &str = "step/ballot-id/v2";
const CAST_STATEMENT_DOMAIN: &str = "step/ballot-cast/v1";
const CAST_RECEIPT_DOMAIN: &str = "step/ballot-cast-receipt/v1";

const KEY_ID_BYTES: usize = 8;
const BALLOT_ID_BYTES: usize = 5;
const BALLOT_ID_CHARACTERS: usize = 8;
const BALLOT_ID_GROUP: usize = 4;
const BALLOT_ID_SEPARATOR: char = '-';
/// The Tracking ID digest is the first 32 bytes of SHA-512.
pub const TRACKING_ID_BYTES: usize = 32;
/// 256 bits take 52 characters of five bits, the last one padded with zeros.
const TRACKING_ID_CHARACTERS: usize = 52;
/// The short Tracking ID is the first 40 bits: 8 characters.
pub const SHORT_TRACKING_ID_CHARACTERS: usize = BALLOT_ID_CHARACTERS;
/// Crockford's base32: no I, L, O or U.
const BALLOT_ID_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

quick_error! {
    #[derive(Debug, PartialEq, Eq)]
    pub enum BallotReceiptError {
        Malformed(message: String) {
            display("Malformed ballot receipt: {}", message)
        }
        UnknownKey {
            display("The receipt was not signed with the published ballot box key")
        }
        InvalidSignature {
            display("The ballot box signature does not verify")
        }
        BallotIdMismatch {
            display("The Ballot ID does not follow from the receipt")
        }
        InvalidCastSignature {
            display("The voter's cast signature does not verify")
        }
        VoterKeyNotKept {
            display("The key that signed the ballot is no longer in memory")
        }
    }
}

/// What the ballot box states about a ballot it has stored.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct ReceivedStatement {
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    /// The hash of the encrypted ballot, as `encrypt::hash_ballot` gives it.
    pub ballot_hash: String,
    pub voter_signing_pk: String,
    pub voter_ballot_signature: String,
    /// UTC, RFC 3339 with milliseconds: 2028-05-08T03:00:00.000Z.
    pub received_at: String,
    pub key_id: String,
}

/// A Received statement with the ballot box's signature over it.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct ReceivedBallot {
    #[serde(flatten)]
    pub statement: ReceivedStatement,
    pub received_signature: String,
    pub ballot_id: String,
}

fn malformed<E: std::fmt::Display>(
    field: &'static str,
) -> impl FnOnce(E) -> BallotReceiptError {
    move |error| BallotReceiptError::Malformed(format!("{field}: {error}"))
}

/// Length-prefixed like `ballot::get_ballot_bytes_for_signing`, so that no two
/// lists of fields share their bytes.
fn extend_with_field(bytes: &mut Vec<u8>, field: &[u8]) {
    bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
    bytes.extend_from_slice(field);
}

fn voter_key_bytes(
    statement: &ReceivedStatement,
) -> Result<Vec<u8>, BallotReceiptError> {
    VerificationKey::from_b64_string(&statement.voter_signing_pk)
        .and_then(|key| key.to_der())
        .map_err(malformed("voter_signing_pk"))
}

fn voter_signature_bytes(
    statement: &ReceivedStatement,
) -> Result<[u8; 64], BallotReceiptError> {
    Signature::from_b64_string(&statement.voter_ballot_signature)
        .map(|signature| signature.to_bytes())
        .map_err(malformed("voter_ballot_signature"))
}

impl ReceivedStatement {
    pub fn bytes_for_signing(&self) -> Result<Vec<u8>, BallotReceiptError> {
        let mut bytes = vec![];
        extend_with_field(&mut bytes, RECEIVED_STATEMENT_DOMAIN.as_bytes());
        extend_with_field(&mut bytes, self.tenant_id.as_bytes());
        extend_with_field(&mut bytes, self.election_event_id.as_bytes());
        extend_with_field(&mut bytes, self.election_id.as_bytes());
        extend_with_field(&mut bytes, self.ballot_hash.as_bytes());
        extend_with_field(&mut bytes, &voter_key_bytes(self)?);
        extend_with_field(&mut bytes, &voter_signature_bytes(self)?);
        extend_with_field(&mut bytes, self.received_at.as_bytes());
        extend_with_field(&mut bytes, self.key_id.as_bytes());
        Ok(bytes)
    }
}

/// The published form of a ballot box key: the first 8 bytes of SHA-256 of
/// its standard SubjectPublicKeyInfo encoding name it.
pub fn ballot_box_key(
    public_key: &VerificationKey,
) -> Result<BallotBoxKey, BallotReceiptError> {
    public_key
        .to_der()
        .and_then(|der| hash_sha256(&der))
        .and_then(|digest| {
            let key_id: Vec<u8> =
                digest.into_iter().take(KEY_ID_BYTES).collect();
            public_key.to_b64_string().map(|public_key| BallotBoxKey {
                key_id: hex::encode(key_id),
                public_key,
            })
        })
        .map_err(malformed("public_key"))
}

/// Writes 40 bits as two groups of four characters: FTBE-MHRX.
pub fn format_ballot_id(bytes: &[u8; BALLOT_ID_BYTES]) -> String {
    let bits = bytes
        .iter()
        .fold(0u64, |bits, byte| (bits << 8) | u64::from(*byte));
    let mut id = String::with_capacity(BALLOT_ID_CHARACTERS + 1);
    for position in 0..BALLOT_ID_CHARACTERS {
        if position == BALLOT_ID_GROUP {
            id.push(BALLOT_ID_SEPARATOR);
        }
        let shift = 5 * (BALLOT_ID_CHARACTERS - 1 - position);
        let index = ((bits >> shift) & 0x1f) as usize;
        id.push(char::from(BALLOT_ID_ALPHABET[index]));
    }
    id
}

/// Reads a typed Ballot ID: any case, with or without the separator, O as 0,
/// I and L as 1. `None` when it cannot be a Ballot ID.
pub fn normalize_ballot_id(typed: &str) -> Option<String> {
    let characters = typed
        .chars()
        .filter(|character| {
            *character != BALLOT_ID_SEPARATOR && !character.is_whitespace()
        })
        .map(|character| match character.to_ascii_uppercase() {
            'O' => Some('0'),
            'I' | 'L' => Some('1'),
            upper
                if upper.is_ascii()
                    && BALLOT_ID_ALPHABET.contains(&(upper as u8)) =>
            {
                Some(upper)
            }
            _ => None,
        })
        .collect::<Option<Vec<char>>>()?;
    if characters.len() != BALLOT_ID_CHARACTERS {
        return None;
    }

    let (first, second) = characters.split_at(BALLOT_ID_GROUP);
    Some(
        first
            .iter()
            .chain(std::iter::once(&BALLOT_ID_SEPARATOR))
            .chain(second)
            .collect(),
    )
}

/// The first 32 bytes of SHA-512 over the length-prefixed domain
/// `step/ballot-id/v2`, the ballot hash as `encrypt::hash_ballot` writes it,
/// and the voter's public key as DER, or nothing when the voter did not sign.
///
/// It covers neither the ballot box's signature, nor the voter's signature,
/// nor the time the ballot is received, so a client computes it before the
/// ballot box has answered and a retry gets the same one.
pub fn tracking_id_digest(
    ballot_hash: &str,
    voter_signing_pk: Option<&str>,
) -> Result<[u8; TRACKING_ID_BYTES], BallotReceiptError> {
    let voter_key = match voter_signing_pk {
        Some(key) => VerificationKey::from_b64_string(key)
            .and_then(|key| key.to_der())
            .map_err(malformed("voter_signing_pk"))?,
        None => vec![],
    };

    let mut bytes = vec![];
    extend_with_field(&mut bytes, TRACKING_ID_DOMAIN.as_bytes());
    extend_with_field(&mut bytes, ballot_hash.as_bytes());
    extend_with_field(&mut bytes, &voter_key);

    let digest = hash_to_array(&bytes).map_err(malformed("digest"))?;
    let mut tracking_id = [0u8; TRACKING_ID_BYTES];
    tracking_id.copy_from_slice(&digest[..TRACKING_ID_BYTES]);
    Ok(tracking_id)
}

/// Writes a digest in Crockford base32, most significant bit first, in groups
/// of four joined by `-`: `FTBE-MHRX-...`, 52 characters. The first two
/// groups are the short Tracking ID.
pub fn format_tracking_id(digest: &[u8; TRACKING_ID_BYTES]) -> String {
    let mut id = String::with_capacity(TRACKING_ID_CHARACTERS + 12);
    let mut bits: u32 = 0;
    let mut held = 0;
    let mut written = 0;
    let mut push = |index: u32, id: &mut String| {
        if written > 0 && written % BALLOT_ID_GROUP == 0 {
            id.push(BALLOT_ID_SEPARATOR);
        }
        id.push(char::from(BALLOT_ID_ALPHABET[index as usize]));
        written += 1;
    };
    for byte in digest {
        bits = (bits << 8) | u32::from(*byte);
        held += 8;
        while held >= 5 {
            held -= 5;
            push((bits >> held) & 0x1f, &mut id);
        }
        bits &= (1 << held) - 1;
    }
    if held > 0 {
        push((bits << (5 - held)) & 0x1f, &mut id);
    }
    id
}

/// The full Tracking ID of a ballot, from what the ballot box stores of it.
pub fn tracking_id(
    ballot_hash: &str,
    voter_signing_pk: Option<&str>,
) -> Result<String, BallotReceiptError> {
    tracking_id_digest(ballot_hash, voter_signing_pk)
        .map(|digest| format_tracking_id(&digest))
}

/// The short form of a Tracking ID, its first 40 bits: `FTBE-MHRX`.
pub fn short_tracking_id(tracking_id: &str) -> String {
    tracking_id
        .chars()
        .filter(|character| *character != BALLOT_ID_SEPARATOR)
        .take(SHORT_TRACKING_ID_CHARACTERS)
        .enumerate()
        .fold(String::new(), |mut id, (position, character)| {
            if position == BALLOT_ID_GROUP {
                id.push(BALLOT_ID_SEPARATOR);
            }
            id.push(character);
            id
        })
}

/// Reads a typed Tracking ID, or the start of one: any case, with or without
/// separators, O as 0, I and L as 1. The start is at least the 8 characters of
/// the short form and at most all 52. Gives the characters in groups of four.
/// `None` for anything else, a voter pseudonym (`FTBE:MHRX`) among it.
pub fn normalize_tracking_id(typed: &str) -> Option<String> {
    let characters = typed
        .chars()
        .filter(|character| {
            *character != BALLOT_ID_SEPARATOR && !character.is_whitespace()
        })
        .map(|character| match character.to_ascii_uppercase() {
            'O' => Some('0'),
            'I' | 'L' => Some('1'),
            upper
                if upper.is_ascii()
                    && BALLOT_ID_ALPHABET.contains(&(upper as u8)) =>
            {
                Some(upper)
            }
            _ => None,
        })
        .collect::<Option<Vec<char>>>()?;
    if !(SHORT_TRACKING_ID_CHARACTERS..=TRACKING_ID_CHARACTERS)
        .contains(&characters.len())
    {
        return None;
    }
    Some(
        characters
            .chunks(BALLOT_ID_GROUP)
            .map(|group| group.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(&BALLOT_ID_SEPARATOR.to_string()),
    )
}

/// Whether the Tracking ID starts with what was typed, both as
/// `normalize_tracking_id` and `tracking_id` give them.
pub fn tracking_id_starts_with(tracking_id: &str, typed: &str) -> bool {
    let plain = |id: &str| -> String {
        id.chars()
            .filter(|character| *character != BALLOT_ID_SEPARATOR)
            .collect()
    };
    plain(tracking_id).starts_with(&plain(typed))
}

/// What a voter typed in the search box of the public ballot-box log, read as the
/// start of a voter pseudonym, of a Tracking ID, or of both.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BallotLogSearch {
    /// The start of a pseudonym as it is stored: `K7QM-2X`.
    pub pseudonym: Option<String>,
    /// The start of a Tracking ID as `normalize_tracking_id` gives it: at least
    /// the 8 characters of the short form.
    pub tracking_id: Option<String>,
}

/// How long a search may be, separators included.
const BALLOT_LOG_SEARCH_CHARACTERS: usize = 80;

/// Reads the text typed in the ballot-box log's search box. A colon means a
/// voter pseudonym (`K7QM:2XWD`) and only pseudonyms are searched; a hyphen
/// means a Tracking ID (`FTBE-MHRX`) and only Tracking IDs are searched; with
/// neither, both are. Case, spaces, and I, L and O as in a Tracking ID.
///
/// `Ok(None)` for a search with nothing in it, and `Err` for text that is no
/// start of either. A search too short or too long for what its separator
/// names (a hyphen and 4 characters) gives a `BallotLogSearch` with nothing to
/// look for: it matches no ballot.
pub fn parse_ballot_log_search(
    typed: &str,
) -> Result<Option<BallotLogSearch>, BallotReceiptError> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    if typed.chars().count() > BALLOT_LOG_SEARCH_CHARACTERS {
        return Err(BallotReceiptError::Malformed("search".into()));
    }
    let (mut colon, mut hyphen) = (false, false);
    let mut compact = String::new();
    for character in typed.chars() {
        match character {
            ':' => colon = true,
            BALLOT_ID_SEPARATOR => hyphen = true,
            _ if character.is_whitespace() => {}
            _ => compact.push(match character.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                upper
                    if upper.is_ascii()
                        && BALLOT_ID_ALPHABET.contains(&(upper as u8)) =>
                {
                    upper
                }
                _ => {
                    return Err(BallotReceiptError::Malformed("search".into()))
                }
            }),
        }
    }
    let pseudonym = ((colon || !hyphen)
        && (1..=BALLOT_ID_CHARACTERS).contains(&compact.len()))
    .then(|| {
        if compact.len() > BALLOT_ID_GROUP {
            format!(
                "{}{}{}",
                &compact[..BALLOT_ID_GROUP],
                BALLOT_ID_SEPARATOR,
                &compact[BALLOT_ID_GROUP..]
            )
        } else {
            compact.clone()
        }
    });
    let tracking_id = if colon {
        None
    } else {
        normalize_tracking_id(&compact)
    };
    Ok(Some(BallotLogSearch {
        pseudonym,
        tracking_id,
    }))
}

/// A Tracking ID without its separators: 52 Crockford characters.
pub fn plain_tracking_id(tracking_id: &str) -> String {
    tracking_id
        .chars()
        .filter(|character| *character != BALLOT_ID_SEPARATOR)
        .collect()
}

/// The short form of a Tracking ID with `characters` characters (8 or 12), in
/// groups of four: `FTBE-MHRX` or `FTBE-MHRX-2K0Y`.
pub fn short_tracking_id_of_len(tracking_id: &str, characters: usize) -> String {
    plain_tracking_id(tracking_id)
        .chars()
        .take(characters)
        .collect::<Vec<_>>()
        .chunks(BALLOT_ID_GROUP)
        .map(|group| group.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(&BALLOT_ID_SEPARATOR.to_string())
}

/// The log head the device committed to (head0): a `ballots` checkpoint's
/// size and root, with its log-time and the log-time cosignature over them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadZero {
    pub size: u64,
    pub root: [u8; 32],
    pub time: u64,
    /// The Ed25519 log-time cosignature of `cosignature/v1`.
    pub sig: [u8; 64],
    /// The log key's Ed25519 signature over the checkpoint body
    /// `<origin>\n<size>\n<base64 root>\n`.
    pub log_sig: [u8; 64],
}

/// A Tracking ID v3 and what it follows from: the device's commitment `c`,
/// head0 and the ballot box's VRF proof over `c`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackingV3 {
    pub suite: u8,
    pub id: [u8; TRACKING_ID_BYTES],
    pub commit: [u8; 32],
    pub head: HeadZero,
    pub proof: [u8; crate::vrf::PROOF_BYTES],
}

/// The `tracking` of the `receive_ballot` answer, as the device checks it
/// (Vitrine's `BallotTrackingV3`). Only public values: no voter signature,
/// no receipt key.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct BallotTrackingV3 {
    pub suite: u8,
    /// 52 Crockford characters, no separators.
    pub tracking_id: String,
    /// Hex.
    pub commit: String,
    /// Decimal.
    pub head_size: String,
    /// Hex.
    pub head_root: String,
    /// Decimal POSIX seconds.
    pub head_time: String,
    /// Standard base64 of the 64-byte cosignature.
    pub head_sig: String,
    /// Standard base64 of the log's own 64-byte signature over head0.
    pub head_log_sig: String,
    /// Hex of the 96-byte proof.
    pub vrf_proof: String,
    /// 8, or 12 once the log holds 2^20 entries.
    pub short_len: u8,
}

/// The voter's key as the commitment takes it: DER SubjectPublicKeyInfo, or
/// nothing when the voter did not sign.
pub fn voter_key_der(
    voter_signing_pk: Option<&str>,
) -> Result<Vec<u8>, BallotReceiptError> {
    match voter_signing_pk {
        Some(key) => VerificationKey::from_b64_string(key)
            .and_then(|key| key.to_der())
            .map_err(malformed("voter_signing_pk")),
        None => Ok(vec![]),
    }
}

/// The ballot box answers a received ballot: commits to the ballot's public
/// part (suite 1: its hash) and voter key with head0, proves `c` with its VRF
/// key and derives the Tracking ID. A retry with the same ballot and head0
/// gets the same ID: BLS signatures are unique.
pub fn tracking_v3(
    vrf_key: &crate::vrf::VrfSecretKey,
    election_event_id: &str,
    election_id: &str,
    ballot_hash: &str,
    voter_signing_pk: Option<&str>,
    head: &HeadZero,
) -> Result<TrackingV3, BallotReceiptError> {
    use crate::vrf;
    let digest = vrf::suite1_digest(ballot_hash).map_err(malformed("ballot_hash"))?;
    let voter_key = voter_key_der(voter_signing_pk)?;
    let commit = vrf::commit_v3(&vrf::CommitInput {
        event_id: election_event_id,
        election_id,
        suite: vrf::SUITE_1,
        digest: &digest,
        voter_key: &voter_key,
        head_size: head.size,
        head_root: &head.root,
    })
    .map_err(malformed("commit"))?;
    let proof = vrf_key.prove(&commit);
    let id = vrf::tracking_id_v3(&commit, &vrf::output(&proof));
    Ok(TrackingV3 {
        suite: vrf::SUITE_1,
        id,
        commit,
        head: *head,
        proof,
    })
}

impl TrackingV3 {
    /// The full Tracking ID, `DWJY-KC3J-…`.
    pub fn tracking_id(&self) -> String {
        format_tracking_id(&self.id)
    }

    /// Checks the proof under the VRF key and that the ID follows from `c`
    /// and the proof's output.
    pub fn verify(
        &self,
        vrf_public_key: &[u8; crate::vrf::PUBLIC_KEY_BYTES],
    ) -> bool {
        use crate::vrf;
        self.suite == vrf::SUITE_1
            && vrf::verify(vrf_public_key, &self.commit, &self.proof)
            && vrf::tracking_id_v3(&self.commit, &vrf::output(&self.proof))
                == self.id
    }

    pub fn answer(&self) -> BallotTrackingV3 {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        BallotTrackingV3 {
            suite: self.suite,
            tracking_id: plain_tracking_id(&self.tracking_id()),
            commit: hex::encode(self.commit),
            head_size: self.head.size.to_string(),
            head_root: hex::encode(self.head.root),
            head_time: self.head.time.to_string(),
            head_sig: STANDARD.encode(self.head.sig),
            head_log_sig: STANDARD.encode(self.head.log_sig),
            vrf_proof: hex::encode(self.proof),
            short_len: crate::vrf::short_len(self.head.size) as u8,
        }
    }
}

/// The ballot box's key for a received ballot: the first 40 bits of SHA-512
/// over the voter-signed ballot and the ballot box's signature. Internal; the
/// Tracking ID is what voters see.
pub fn ballot_id(
    statement: &ReceivedStatement,
    received_signature: &str,
) -> Result<String, BallotReceiptError> {
    let received_signature = Signature::from_b64_string(received_signature)
        .map_err(malformed("received_signature"))?;

    let mut bytes = vec![];
    extend_with_field(&mut bytes, BALLOT_ID_DOMAIN.as_bytes());
    extend_with_field(&mut bytes, statement.ballot_hash.as_bytes());
    extend_with_field(&mut bytes, &voter_key_bytes(statement)?);
    extend_with_field(&mut bytes, &voter_signature_bytes(statement)?);
    extend_with_field(&mut bytes, statement.received_at.as_bytes());
    extend_with_field(&mut bytes, statement.key_id.as_bytes());
    extend_with_field(&mut bytes, &received_signature.to_bytes());

    let digest = hash_to_array(&bytes).map_err(malformed("digest"))?;
    let mut prefix = [0u8; BALLOT_ID_BYTES];
    prefix.copy_from_slice(&digest[..BALLOT_ID_BYTES]);
    Ok(format_ballot_id(&prefix))
}

/// Signs the statement with the ballot box key. Callers sign only what they
/// have stored.
pub fn sign_received_ballot(
    ballot_box_sk: &SigningKey,
    statement: ReceivedStatement,
) -> Result<ReceivedBallot, BallotReceiptError> {
    let received_signature = ballot_box_sk
        .sign(&statement.bytes_for_signing()?)
        .and_then(|signature| signature.to_b64_string())
        .map_err(malformed("received_signature"))?;
    let ballot_id = ballot_id(&statement, &received_signature)?;

    Ok(ReceivedBallot {
        statement,
        received_signature,
        ballot_id,
    })
}

/// Checks that the published ballot box key signed this receipt and that its
/// Ballot ID follows from it. Returns the Ballot ID.
pub fn verify_received_ballot(
    key: &BallotBoxKey,
    received: &ReceivedBallot,
) -> Result<String, BallotReceiptError> {
    let public_key = signing_public_key(key, &received.statement.key_id)?;
    let signature = Signature::from_b64_string(&received.received_signature)
        .map_err(malformed("received_signature"))?;
    public_key
        .verify(&signature, &received.statement.bytes_for_signing()?)
        .map_err(|_| BallotReceiptError::InvalidSignature)?;

    let ballot_id =
        ballot_id(&received.statement, &received.received_signature)?;
    if ballot_id != received.ballot_id {
        return Err(BallotReceiptError::BallotIdMismatch);
    }
    Ok(ballot_id)
}

/// The published ballot box key, if it is the one a receipt names.
fn signing_public_key(
    key: &BallotBoxKey,
    key_id: &str,
) -> Result<VerificationKey, BallotReceiptError> {
    let public_key = VerificationKey::from_b64_string(&key.public_key)
        .map_err(malformed("public_key"))?;
    if ballot_box_key(&public_key)?.key_id != key.key_id || key_id != key.key_id
    {
        return Err(BallotReceiptError::UnknownKey);
    }
    Ok(public_key)
}

/// What the voter signs to cast a ballot the ballot box has received.
fn cast_statement_bytes(election_id: &str, ballot_id: &str) -> Vec<u8> {
    let mut bytes = vec![];
    extend_with_field(&mut bytes, CAST_STATEMENT_DOMAIN.as_bytes());
    extend_with_field(&mut bytes, election_id.as_bytes());
    extend_with_field(&mut bytes, ballot_id.as_bytes());
    bytes
}

/// Signs "cast this Ballot ID" with the key that signed the ballot.
pub fn sign_cast_statement(
    voter_sk: &SigningKey,
    election_id: &str,
    ballot_id: &str,
) -> Result<String, BallotReceiptError> {
    voter_sk
        .sign(&cast_statement_bytes(election_id, ballot_id))
        .and_then(|signature| signature.to_b64_string())
        .map_err(malformed("cast_signature"))
}

/// Checks that the key that signed the received ballot asks to cast it.
pub fn verify_cast_signature(
    voter_signing_pk: &str,
    election_id: &str,
    ballot_id: &str,
    cast_signature: &str,
) -> Result<(), BallotReceiptError> {
    let public_key = VerificationKey::from_b64_string(voter_signing_pk)
        .map_err(malformed("voter_signing_pk"))?;
    let signature = Signature::from_b64_string(cast_signature)
        .map_err(malformed("cast_signature"))?;
    public_key
        .verify(&signature, &cast_statement_bytes(election_id, ballot_id))
        .map_err(|_| BallotReceiptError::InvalidCastSignature)
}

/// What the ballot box states about a ballot it has stored as cast.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct CastReceiptStatement {
    pub election_event_id: String,
    pub election_id: String,
    pub ballot_id: String,
    /// As in the ballot's `ReceivedStatement`.
    pub received_at: String,
    /// UTC, RFC 3339 with milliseconds.
    pub cast_at: String,
    pub key_id: String,
    /// The voter's signature over the Cast statement.
    pub cast_signature: String,
}

/// A Cast receipt statement with the ballot box's signature over it.
#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct CastReceipt {
    #[serde(flatten)]
    pub statement: CastReceiptStatement,
    pub cast_receipt_signature: String,
}

impl CastReceiptStatement {
    pub fn bytes_for_signing(&self) -> Result<Vec<u8>, BallotReceiptError> {
        let cast_signature = Signature::from_b64_string(&self.cast_signature)
            .map_err(malformed("cast_signature"))?;
        let cast_signature_digest = hash_sha256(&cast_signature.to_bytes())
            .map_err(malformed("cast_signature"))?;

        let mut bytes = vec![];
        extend_with_field(&mut bytes, CAST_RECEIPT_DOMAIN.as_bytes());
        extend_with_field(&mut bytes, self.election_event_id.as_bytes());
        extend_with_field(&mut bytes, self.election_id.as_bytes());
        extend_with_field(&mut bytes, self.ballot_id.as_bytes());
        extend_with_field(&mut bytes, self.received_at.as_bytes());
        extend_with_field(&mut bytes, self.cast_at.as_bytes());
        extend_with_field(&mut bytes, self.key_id.as_bytes());
        extend_with_field(&mut bytes, &cast_signature_digest);
        Ok(bytes)
    }
}

/// Signs the statement with the ballot box key. Callers sign only a cast they
/// store in the same transaction.
pub fn sign_cast_receipt(
    ballot_box_sk: &SigningKey,
    statement: CastReceiptStatement,
) -> Result<CastReceipt, BallotReceiptError> {
    let cast_receipt_signature = ballot_box_sk
        .sign(&statement.bytes_for_signing()?)
        .and_then(|signature| signature.to_b64_string())
        .map_err(malformed("cast_receipt_signature"))?;

    Ok(CastReceipt {
        statement,
        cast_receipt_signature,
    })
}

/// Checks that the published ballot box key signed this cast receipt.
pub fn verify_cast_receipt(
    key: &BallotBoxKey,
    receipt: &CastReceipt,
) -> Result<(), BallotReceiptError> {
    let public_key = signing_public_key(key, &receipt.statement.key_id)?;
    let signature = Signature::from_b64_string(&receipt.cast_receipt_signature)
        .map_err(malformed("cast_receipt_signature"))?;
    public_key
        .verify(&signature, &receipt.statement.bytes_for_signing()?)
        .map_err(|_| BallotReceiptError::InvalidSignature)
}

thread_local! {
    /// The single-use keys that signed the ballots under review, by election.
    /// They live only in this memory: a reload loses them, and the ballot is
    /// then signed and sent again.
    static VOTER_SIGNING_KEYS: RefCell<HashMap<String, SigningKey>> =
        RefCell::new(HashMap::new());
}

/// Keeps the key that signed an election's ballot until that ballot is cast.
/// A new ballot for the election replaces the key of the one before.
pub fn keep_voter_signing_key(election_id: &str, voter_sk: SigningKey) {
    VOTER_SIGNING_KEYS.with(|keys| {
        keys.borrow_mut().insert(election_id.to_string(), voter_sk);
    });
}

pub fn forget_voter_signing_key(election_id: &str) {
    VOTER_SIGNING_KEYS.with(|keys| {
        keys.borrow_mut().remove(election_id);
    });
}

/// Signs the Cast statement with the key kept for the election, if it is the
/// one that signed the received ballot.
pub fn sign_cast_statement_with_kept_key(
    election_id: &str,
    voter_signing_pk: &str,
    ballot_id: &str,
) -> Result<String, BallotReceiptError> {
    VOTER_SIGNING_KEYS.with(|keys| {
        let keys = keys.borrow();
        let voter_sk = keys
            .get(election_id)
            .ok_or(BallotReceiptError::VoterKeyNotKept)?;
        let kept_pk = VerificationKey::from_sk(voter_sk)
            .and_then(|key| key.to_b64_string())
            .map_err(malformed("voter_signing_pk"))?;
        if kept_pk != voter_signing_pk {
            return Err(BallotReceiptError::VoterKeyNotKept);
        }
        sign_cast_statement(voter_sk, election_id, ballot_id)
    })
}

#[cfg(test)]
mod v3_tests {
    use super::*;
    use crate::vrf::VrfSecretKey;
    use base64::Engine as _;

    // spike/vectors-v43.json
    fn head() -> HeadZero {
        HeadZero {
            size: 1234,
            root: hex::decode(
                "95f23ff119d0dd0ad4f0201aa43cd2fe9de892e214e45f6ab2a4cd7f3655b3fd",
            )
            .unwrap()
            .try_into()
            .unwrap(),
            time: 1793001700,
            sig: hex::decode("1e41cba010d81d9b0b9134d778e6fdcc74256b42d9535f3988c87d80d42b37e03f261f613ebbbfce611628cc9fd6f1ba3d69ae0a669362ef470566196a6fc60d").unwrap().try_into().unwrap(),
            log_sig: hex::decode("71004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101").unwrap().try_into().unwrap(),
        }
    }

    fn tracking() -> TrackingV3 {
        let sk = VrfSecretKey::from_hex(
            "0643cee9d93b438a2882ec6b92d602fb6477319a5b9ce83bde6db68511dc0246",
        )
        .unwrap();
        tracking_v3(
            &sk,
            "6f1d2c3b-4a59-4e87-9d10-2b3c4d5e6f70",
            "0a1b2c3d-4e5f-4061-8273-8495a6b7c8d9",
            "42e75541f9c3129cf4294bfa5c67dbad77d9d31176e532517f30523023c02e2f",
            Some("MCowBQYDK2VwAyEA6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw="),
            &head(),
        )
        .unwrap()
    }

    #[test]
    fn the_ballot_box_answer_reproduces_the_vectors() {
        let t = tracking();
        assert_eq!(
            t.tracking_id(),
            "DWJY-KC3J-2K0Y-XC4F-C4DY-M7MD-GCHJ-CNY0-KT3H-PN74-YCXH-5RDM-FE90"
        );
        let answer = t.answer();
        assert_eq!(
            answer.tracking_id,
            "DWJYKC3J2K0YXC4FC4DYM7MDGCHJCNY0KT3HPN74YCXH5RDMFE90"
        );
        assert_eq!(
            answer.commit,
            "f33d64c79be7dd93dcdb6bfeb294ad49ea2b7e49226549e109caa3022255ec2a"
        );
        assert_eq!(answer.vrf_proof, "8ab0970270a6e6fd2cbe168ff9a534eb531ea081aadacb8174d53b9964429d95453d36b10998f7ceb417c9156bc81e071632261f5d2e3d6d5c475e623ff80db4e8722feb5e7bedf31744c080e0f3644132cb8bde0aeec0c6d6c97d233a59f947");
        assert_eq!(answer.head_size, "1234");
        assert_eq!(answer.head_time, "1793001700");
        assert_eq!(answer.short_len, 8);
        assert_eq!(
            hex::encode(
                base64::engine::general_purpose::STANDARD
                    .decode(&answer.head_log_sig)
                    .unwrap()
            ),
            "71004a90daac5d0b586f4689931bd68cf189968f4c5adb14dd93bc316678f74af4f660a60a9edd54067bfa13c8672e27139f96bd291121a0574e33a621879101"
        );
        let pk = hex::decode("8e036c05bb770e07af2b57c4a65958430027939094b332574208c430750a5609554e4adb683f771581da15204e0b966d").unwrap().try_into().unwrap();
        assert!(t.verify(&pk));
        let mut forged = t;
        forged.id[0] ^= 1;
        assert!(!forged.verify(&pk));
        // A retry with the same ballot and head0 gets the same answer.
        assert_eq!(tracking(), t);
    }

    #[test]
    fn short_ids_of_eight_and_twelve_characters() {
        let id = "DWJY-KC3J-2K0Y-XC4F-C4DY-M7MD-GCHJ-CNY0-KT3H-PN74-YCXH-5RDM-FE90";
        assert_eq!(short_tracking_id_of_len(id, 8), "DWJY-KC3J");
        assert_eq!(short_tracking_id_of_len(id, 12), "DWJY-KC3J-2K0Y");
        assert_eq!(short_tracking_id(id), "DWJY-KC3J");
    }
}
