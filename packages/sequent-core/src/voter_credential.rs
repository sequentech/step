// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter credentials. Once a voter has signed in, the platform states, for a
//! short time, that a public key is theirs in an election event, and signs
//! that statement with an HSM key whose public key the ballot styles
//! publish. In an event whose voter signing policy is `with-credential`,
//! every ballot carries such a credential next to the voter's signature,
//! and the ballot box takes only ballots whose credential names the event,
//! the voter and the key that signed the ballot.
//!
//! The credential names the voter by [`voter_subject`]: a hash of the
//! identity their ballots are stored under in the event (in a pseudonymous
//! event, their pseudonym), so it says no more than the ballot box already
//! stores.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use voting_crypto::hash::hash_sha256;
use voting_crypto::signing::{Signature, VerificationKey};
use voting_crypto::voter_key::VoterVerificationKey;

/// What a credential's signed message starts with, followed by a zero byte
/// and the SHA-256 of the statement.
pub const VOTER_CREDENTIAL_DOMAIN: &str = "sequent-voter-credential-v1";
const VOTER_SUBJECT_DOMAIN: &str = "sequent-voter-subject-v1";
/// The HSM key that signs voter credentials.
pub const VOTER_CREDENTIAL_ISSUER_KEY_ID: &str = "voter-credential/issuer";
/// What the HSM signs credentials for.
pub const VOTER_CREDENTIAL_PURPOSE: &str = "voter-credential";
/// How long a credential is valid for.
pub const VOTER_CREDENTIAL_LIFETIME_SECONDS: i64 = 1_800;
/// How far ahead of the checker's clock a credential's issue time may be.
pub const VOTER_CREDENTIAL_MAX_SKEW_SECONDS: i64 = 60;

/// The key that signs an event's voter credentials, as ballot styles
/// publish it.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct VoterCredentialIssuer {
    pub key_id: String,
    pub key_version: u32,
    /// Base64 of the raw Ed25519 public key.
    pub public_key: String,
}

/// What a credential states.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct VoterCredentialStatement {
    pub tenant_id: String,
    pub election_event_id: String,
    /// The voter's [`voter_subject`] in the event.
    pub voter_subject: String,
    /// The voter's public key, as their ballots carry it.
    pub voter_signing_pk: String,
    /// Unix time, in seconds.
    pub issued_at: i64,
    /// Unix time, in seconds.
    pub expires_at: i64,
    pub issuer_key_id: String,
    pub issuer_key_version: u32,
}

/// A statement and the issuer's signature over its [`signing_message`].
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct VoterCredential {
    pub statement: VoterCredentialStatement,
    /// Base64 of the issuer's Ed25519 signature.
    pub signature: String,
}

/// What a ballot's credential must match.
#[derive(Debug, Clone)]
pub struct VoterCredentialCheck<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    /// `None` where the voter's identity is not known, as in the ballot
    /// verifier.
    pub voter_subject: Option<&'a str>,
    /// The key that signed the ballot.
    pub voter_signing_pk: &'a str,
    /// Unix time in seconds, or `None` not to check the validity period.
    pub at: Option<i64>,
}

/// Why a credential is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoterCredentialError {
    Missing,
    Malformed(String),
    OtherIssuer,
    BadSignature,
    OtherElectionEvent,
    OtherVoter,
    OtherKey,
    NotYetValid,
    Expired,
}

impl fmt::Display for VoterCredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("The ballot has no voter credential"),
            Self::Malformed(field) => {
                write!(f, "The voter credential's {field} is malformed")
            }
            Self::OtherIssuer => f.write_str(
                "The voter credential is not signed with the published issuer key",
            ),
            Self::BadSignature => {
                f.write_str("The voter credential's signature does not verify")
            }
            Self::OtherElectionEvent => f.write_str(
                "The voter credential is for another election event",
            ),
            Self::OtherVoter => {
                f.write_str("The voter credential is for another voter")
            }
            Self::OtherKey => f.write_str(
                "The voter credential is for another key than the one that signed the ballot",
            ),
            Self::NotYetValid => {
                f.write_str("The voter credential is not valid yet")
            }
            Self::Expired => f.write_str("The voter credential has expired"),
        }
    }
}

impl std::error::Error for VoterCredentialError {}

fn extend_with_field(bytes: &mut Vec<u8>, field: &[u8]) {
    bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
    bytes.extend_from_slice(field);
}

fn malformed(field: &str) -> impl Fn(anyhow::Error) -> VoterCredentialError {
    let field = field.to_string();
    move |_| VoterCredentialError::Malformed(field.clone())
}

fn voter_key_der(encoded: &str) -> Result<Vec<u8>, VoterCredentialError> {
    VoterVerificationKey::from_b64_string(encoded)
        .and_then(|key| key.to_der())
        .map_err(malformed("voter_signing_pk"))
}

/// The voter, as a credential names them: the hex SHA-256 of the identity
/// their ballots are stored under in the event.
pub fn voter_subject(
    tenant_id: &str,
    election_event_id: &str,
    ballot_identity: &str,
) -> Result<String, VoterCredentialError> {
    let mut bytes = vec![];
    extend_with_field(&mut bytes, VOTER_SUBJECT_DOMAIN.as_bytes());
    extend_with_field(&mut bytes, tenant_id.as_bytes());
    extend_with_field(&mut bytes, election_event_id.as_bytes());
    extend_with_field(&mut bytes, ballot_identity.as_bytes());
    hash_sha256(&bytes)
        .map(hex::encode)
        .map_err(malformed("voter subject"))
}

/// What the issuer signs: [`VOTER_CREDENTIAL_DOMAIN`], a zero byte and the
/// SHA-256 of the statement's fields.
pub fn signing_message(
    statement: &VoterCredentialStatement,
) -> Result<Vec<u8>, VoterCredentialError> {
    let mut bytes = vec![];
    extend_with_field(&mut bytes, VOTER_CREDENTIAL_DOMAIN.as_bytes());
    extend_with_field(&mut bytes, statement.tenant_id.as_bytes());
    extend_with_field(&mut bytes, statement.election_event_id.as_bytes());
    extend_with_field(&mut bytes, statement.voter_subject.as_bytes());
    extend_with_field(&mut bytes, &voter_key_der(&statement.voter_signing_pk)?);
    extend_with_field(&mut bytes, &statement.issued_at.to_le_bytes());
    extend_with_field(&mut bytes, &statement.expires_at.to_le_bytes());
    extend_with_field(&mut bytes, statement.issuer_key_id.as_bytes());
    extend_with_field(&mut bytes, &statement.issuer_key_version.to_le_bytes());
    let digest = hash_sha256(&bytes).map_err(malformed("statement"))?;
    Ok([VOTER_CREDENTIAL_DOMAIN.as_bytes(), &[0], &digest].concat())
}

/// Checks the credential's signature against the published `issuer`, and
/// that it names what `check` expects.
pub fn verify_voter_credential(
    credential: &VoterCredential,
    issuer: &VoterCredentialIssuer,
    check: &VoterCredentialCheck<'_>,
) -> Result<(), VoterCredentialError> {
    let statement = &credential.statement;
    if statement.expires_at < statement.issued_at {
        return Err(VoterCredentialError::Malformed(
            "validity period".to_string(),
        ));
    }
    if statement.issuer_key_id != issuer.key_id
        || statement.issuer_key_version != issuer.key_version
    {
        return Err(VoterCredentialError::OtherIssuer);
    }
    let issuer_key = VerificationKey::from_b64_string(&issuer.public_key)
        .map_err(malformed("issuer key"))?;
    let signature = Signature::from_b64_string(&credential.signature)
        .map_err(malformed("signature"))?;
    issuer_key
        .verify(&signature, &signing_message(statement)?)
        .map_err(|_| VoterCredentialError::BadSignature)?;
    if statement.tenant_id != check.tenant_id
        || statement.election_event_id != check.election_event_id
    {
        return Err(VoterCredentialError::OtherElectionEvent);
    }
    if let Some(subject) = check.voter_subject {
        if statement.voter_subject != subject {
            return Err(VoterCredentialError::OtherVoter);
        }
    }
    let ballot_key =
        VoterVerificationKey::from_b64_string(check.voter_signing_pk)
            .and_then(|key| key.to_der())
            .map_err(|_| VoterCredentialError::OtherKey)?;
    if voter_key_der(&statement.voter_signing_pk)? != ballot_key {
        return Err(VoterCredentialError::OtherKey);
    }
    if let Some(at) = check.at {
        if at + VOTER_CREDENTIAL_MAX_SKEW_SECONDS < statement.issued_at {
            return Err(VoterCredentialError::NotYetValid);
        }
        if at > statement.expires_at {
            return Err(VoterCredentialError::Expired);
        }
    }
    Ok(())
}
