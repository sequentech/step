// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
#![allow(non_snake_case)]
#![allow(dead_code)]
use crate::encrypt::hash_ballot_style;
use crate::error::BallotError;
use crate::plaintext::{
    DecodedVoteChoice, DecodedVoteContest, PreferencialOrderErrorType,
};
use crate::serialization::base64::{Base64Deserialize, Base64Serialize};
use crate::serialization::deserialize_with_path::deserialize_value;
use crate::services::tally_sheet_validation::effective_max_marks_per_ballot_typed;
use crate::types::ceremonies::TallySessionResolutionData;
use crate::types::ceremonies::{
    CeremoniesPolicy, CountingAlgType, TallyOperation,
};
use crate::types::hasura::core as hasura_core;
use crate::types::hasura::core::{Area, ElectionEvent};
use crate::voter_credential::{VoterCredential, VoterCredentialIssuer};
use ::core::convert::TryInto;
use anyhow::anyhow;
use borsh::{BorshDeserialize, BorshSerialize};
use chrono::DateTime;
use chrono::Utc;
use cryptography::utils::serialization::{Deserializable, Serializable};
use cryptography::Canonical;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_path_to_error::Error;
use std::hash::Hash;
use std::ops::Deref;
use std::{
    collections::{BTreeMap, HashMap},
    default::Default,
};
use strum_macros::{
    AsRefStr, Display, EnumIter, EnumString, IntoStaticStr, VariantNames,
};
use voting_crypto::ballot::BallotCiphertext;
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::voter_key::{VoterSignature, VoterVerificationKey};
use voting_crypto::RecordSerialize;

/// Version of the ballots encrypted by this crate. Their tracker covers the
/// ballot format and the ballot style besides the contests.
pub const TYPES_VERSION: u32 = 3;

/// Version of the ballots whose tracker covers only the issue date and the
/// contests. They are still read, and hashed as they were cast.
pub const LEGACY_TYPES_VERSION: u32 = 2;

pub(crate) fn check_types_version(version: u32) -> Result<u32, BallotError> {
    match version {
        TYPES_VERSION | LEGACY_TYPES_VERSION => Ok(version),
        _ => Err(BallotError::Serialization(format!(
            "Unexpected version {version}, expected {TYPES_VERSION} or \
             {LEGACY_TYPES_VERSION}"
        ))),
    }
}

pub type I18nContent<T = Option<String>> = HashMap<String, T>;

pub type Annotations = HashMap<String, String>;

#[derive(PartialEq, Clone, Canonical)]
pub struct ReplicationChoice {
    pub ciphertext: cryptography::cryptosystem::naoryung::Ciphertext<cryptography::context::RistrettoCtx, 1>,
    pub plaintext: [u8; 30],
    pub randomness: <cryptography::context::RistrettoCtx as cryptography::context::Context>::Scalar,
}

/// Shows the ciphertext only: the plaintext and the randomness reveal the
/// vote.
impl std::fmt::Debug for ReplicationChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplicationChoice")
            .field("ciphertext", &self.ciphertext)
            .field("plaintext", &"<redacted>")
            .field("randomness", &"<redacted>")
            .finish()
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct PublicKeyConfig {
    pub public_key: String,
    pub is_demo: bool,
    /// Keys ceremony UUID, used by the trustees' ballot encryption context.
    #[serde(default)]
    #[borsh(skip)]
    pub keys_ceremony_id: Option<String>,
    /// Immutable wbraid Configuration.id as a decimal u128, preserved on import.
    #[serde(default)]
    #[borsh(skip)]
    pub configuration_id: Option<String>,
}

#[derive(PartialEq, Debug, Clone, Canonical)]
pub struct AuditableBallotContest {
    pub contest_id: String,
    pub choice: ReplicationChoice,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct AuditableBallot {
    pub version: u32,
    pub issue_date: String,
    pub config: BallotStyle,
    pub contests: Vec<String>, // Vec<AuditableBallotContest>,
    pub ballot_hash: String,
    pub voter_signing_pk: Option<String>,
    pub voter_ballot_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voter_credential: Option<VoterCredential>,
}

impl AuditableBallot {
    pub fn deserialize_contests(
        &self,
    ) -> Result<Vec<AuditableBallotContest>, BallotError> {
        self.contests
            .clone()
            .into_iter()
            .map(|auditable_ballot_contest_serialized| {
                Base64Deserialize::deserialize(
                    auditable_ballot_contest_serialized.clone(),
                )
                .map_err(|err| BallotError::Serialization(err.to_string()))
            })
            .collect()
    }

    pub fn serialize_contests(
        contests: &Vec<AuditableBallotContest>,
    ) -> Result<Vec<String>, BallotError> {
        contests
            .clone()
            .into_iter()
            .map(|auditable_ballot_contest| {
                Base64Serialize::serialize(&auditable_ballot_contest)
            })
            .collect::<Vec<Result<String, BallotError>>>()
            .into_iter()
            .collect()
    }
}

pub type HashableBallotContest = BallotCiphertext;

#[derive(
    BorshSerialize, Serialize, Deserialize, PartialEq, Eq, Debug, Clone,
)]
pub struct HashableBallot {
    pub version: u32,
    pub issue_date: String,
    pub contests: Vec<String>, // Vec<HashableBallotContest>,
    pub config: String,
    pub ballot_style_hash: String,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct SignedHashableBallot {
    pub version: u32,
    pub issue_date: String,
    pub contests: Vec<String>,
    pub config: String,
    pub ballot_style_hash: String,
    pub voter_signing_pk: Option<String>,
    pub voter_ballot_signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voter_credential: Option<VoterCredential>,
}

#[derive(PartialEq, Debug, Clone, Canonical)]
pub struct RawHashableBallot {
    pub version: u32,
    pub issue_date: String,
    pub contests: Vec<HashableBallotContest>,
}

/// What the tracker of a ballot of [`TYPES_VERSION`] is the hash of. Besides
/// what [`RawHashableBallot`] covers, it names the ballot format and the
/// ballot style (its id and hash), so the same contests under another format,
/// election, public key or candidate list get another tracker.
#[derive(BorshSerialize, PartialEq, Eq, Debug, Clone)]
pub struct StyleBoundHashableBallot<T> {
    pub version: u32,
    pub format: ContestEncryptionPolicy,
    pub issue_date: String,
    pub config: String,
    pub ballot_style_hash: String,
    pub contests: T,
}

impl HashableBallot {
    pub fn deserialize_contests(
        &self,
    ) -> Result<Vec<HashableBallotContest>, BallotError> {
        self.contests
            .clone()
            .into_iter()
            .map(|hashable_ballot_contest_serialized| {
                Base64Deserialize::deserialize(
                    hashable_ballot_contest_serialized.clone(),
                )
                .map_err(|err| BallotError::Serialization(err.to_string()))
            })
            .collect()
    }

    pub fn serialize_contests(
        contests: &Vec<HashableBallotContest>,
    ) -> Result<Vec<String>, BallotError> {
        contests
            .clone()
            .into_iter()
            .map(|hashable_ballot_contest| {
                Base64Serialize::serialize(&hashable_ballot_contest)
            })
            .collect::<Vec<Result<String, BallotError>>>()
            .into_iter()
            .collect()
    }
}

impl SignedHashableBallot {
    pub fn deserialize_contests(
        &self,
    ) -> Result<Vec<HashableBallotContest>, BallotError> {
        let hashable_ballot = HashableBallot::try_from(self)?;

        hashable_ballot.deserialize_contests()
    }

    pub fn serialize_contests(
        contests: &Vec<HashableBallotContest>,
    ) -> Result<Vec<String>, BallotError> {
        HashableBallot::serialize_contests(contests)
    }
}

impl TryFrom<&HashableBallot> for RawHashableBallot {
    type Error = BallotError;

    fn try_from(value: &HashableBallot) -> Result<Self, Self::Error> {
        let contests = value.deserialize_contests()?;
        Ok(RawHashableBallot {
            version: value.version,
            issue_date: value.issue_date.clone(),
            contests: contests,
        })
    }
}

impl From<&AuditableBallotContest> for HashableBallotContest {
    fn from(value: &AuditableBallotContest) -> HashableBallotContest {
        HashableBallotContest {
            contest_ids: vec![value.contest_id.clone()],
            ciphertext: value.choice.ciphertext.clone(),
        }
    }
}

impl TryFrom<&AuditableBallot> for SignedHashableBallot {
    type Error = BallotError;

    fn try_from(value: &AuditableBallot) -> Result<Self, Self::Error> {
        let version = check_types_version(value.version)?;

        let contests = value.deserialize_contests()?;
        let hashable_ballot_contest: Vec<HashableBallotContest> = contests
            .iter()
            .map(|auditable_ballot_contest| {
                let hashable_ballot_contest =
                    HashableBallotContest::from(auditable_ballot_contest);
                hashable_ballot_contest
            })
            .collect();
        let ballot_style_hash =
            hash_ballot_style(&value.config).map_err(|error| {
                BallotError::Serialization(format!(
                    "Failed to hash ballot style: {}",
                    error
                ))
            })?;
        Ok(SignedHashableBallot {
            version,
            issue_date: value.issue_date.clone(),
            contests: HashableBallot::serialize_contests(
                &hashable_ballot_contest,
            )?,
            config: value.config.id.clone(),
            ballot_style_hash: ballot_style_hash,
            voter_signing_pk: value.voter_signing_pk.clone(),
            voter_ballot_signature: value.voter_ballot_signature.clone(),
            voter_credential: value.voter_credential.clone(),
        })
    }
}

impl TryFrom<&SignedHashableBallot> for HashableBallot {
    type Error = BallotError;
    fn try_from(value: &SignedHashableBallot) -> Result<Self, Self::Error> {
        Ok(HashableBallot {
            version: check_types_version(value.version)?,
            issue_date: value.issue_date.clone(),
            contests: value.contests.clone(),
            config: value.config.clone(),
            ballot_style_hash: value.ballot_style_hash.clone(),
        })
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct SignedContent {
    pub public_key: String,
    pub signature: String,
}

pub fn sign_hashable_ballot_with_ephemeral_voter_signing_key(
    ballot_id: &str,
    election_id: &str,
    hashable_ballot: &HashableBallot,
) -> Result<SignedContent, String> {
    let secret_key = SigningKey::generate()
        .map_err(|err| format!("Error generating secret key: {err}"))?;
    sign_hashable_ballot_with_voter_signing_key(
        &secret_key,
        ballot_id,
        election_id,
        hashable_ballot,
    )
}

pub fn sign_hashable_ballot_with_voter_signing_key(
    secret_key: &SigningKey,
    ballot_id: &str,
    election_id: &str,
    hashable_ballot: &HashableBallot,
) -> Result<SignedContent, String> {
    let ballot_bytes =
        ballot_voter_signing_bytes(ballot_id, election_id, hashable_ballot)?;

    let public_key = VerificationKey::from_sk(secret_key)
        .map_err(|err| format!("Error generating public key: {err}"))?;

    let ballot_signature = secret_key
        .sign(&ballot_bytes)
        .map_err(|err| format!("Failed to sign the ballot: {err}"))?;

    let public_key = public_key
        .to_b64_string()
        .map_err(|err| format!("Failed to serialize the public key: {err}"))?;

    let signature = ballot_signature
        .to_b64_string()
        .map_err(|err| format!("Failed to serialize signature: {err}"))?;

    Ok(SignedContent {
        public_key,
        signature,
    })
}

/// What the voter signs for a ballot.
pub fn ballot_voter_signing_bytes(
    ballot_id: &str,
    election_id: &str,
    hashable_ballot: &HashableBallot,
) -> Result<Vec<u8>, String> {
    let content_bytes = hashable_ballot
        .record_serialize()
        .map_err(|err| format!("Error getting signature bytes: {err}"))?;
    Ok(get_ballot_bytes_for_signing(
        ballot_id,
        election_id,
        &content_bytes,
    ))
}

/// Error for a ballot that carries only one of the voter signature and its
/// public key.
pub const INCOMPLETE_BALLOT_SIGNATURE_ERROR: &str =
    "Incomplete ballot signature: public key and signature must both be present";

// Returns Some(Signature) if the signature was verified or None if both
// signature fields were absent. A partial pair is malformed, not unsigned.
pub fn verify_ballot_signature(
    ballot_id: &str,
    election_id: &str,
    signed_hashable_ballot: &SignedHashableBallot,
) -> Result<Option<(VoterVerificationKey, VoterSignature)>, String> {
    let (voter_ballot_signature, voter_signing_pk) =
        if let (Some(voter_ballot_signature), Some(voter_signing_pk)) = (
            signed_hashable_ballot.voter_ballot_signature.clone(),
            signed_hashable_ballot.voter_signing_pk.clone(),
        ) {
            (voter_ballot_signature, voter_signing_pk)
        } else if signed_hashable_ballot.voter_ballot_signature.is_none()
            && signed_hashable_ballot.voter_signing_pk.is_none()
        {
            return Ok(None);
        } else {
            return Err(INCOMPLETE_BALLOT_SIGNATURE_ERROR.into());
        };

    let hashable_ballot: HashableBallot =
        signed_hashable_ballot.try_into().map_err(|err| {
            format!("Failed to convert to hashable ballot: {}", err)
        })?;
    let ballot_bytes =
        ballot_voter_signing_bytes(ballot_id, election_id, &hashable_ballot)?;
    verify_voter_signature(
        &voter_signing_pk,
        &voter_ballot_signature,
        &ballot_bytes,
    )
    .map(Some)
}

/// Checks a voter's signature, both in base64 as ballots carry them, over
/// `message`.
pub fn verify_voter_signature(
    voter_signing_pk: &str,
    voter_ballot_signature: &str,
    message: &[u8],
) -> Result<(VoterVerificationKey, VoterSignature), String> {
    let public_key = VoterVerificationKey::from_b64_string(voter_signing_pk)
        .map_err(|err| {
            format!("Failed to deserialize the voter's public key: {err}")
        })?;
    let signature = VoterSignature::from_b64_string(voter_ballot_signature)
        .map_err(|err| {
            format!("Failed to deserialize the voter's signature: {err}")
        })?;
    public_key
        .verify_b64(voter_ballot_signature, message)
        .map_err(|err| format!("Failed to verify signature: {err}"))?;
    Ok((public_key, signature))
}

pub fn get_ballot_bytes_for_signing(
    ballot_id: &str,
    election_id: &str,
    content: &[u8],
) -> Vec<u8> {
    let mut ret: Vec<u8> = vec![];

    let bytes = ballot_id.as_bytes();
    let length = (bytes.len() as u64).to_le_bytes();
    ret.extend_from_slice(&length);
    ret.extend_from_slice(&bytes);

    let bytes = election_id.as_bytes();
    let length = (bytes.len() as u64).to_le_bytes();
    ret.extend_from_slice(&length);
    ret.extend_from_slice(&bytes);

    let bytes = content;
    let length = (bytes.len() as u64).to_le_bytes();
    ret.extend_from_slice(&length);
    ret.extend_from_slice(&bytes);

    ret
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct CandidateUrl {
    pub url: String,
    pub kind: Option<String>,
    pub title: Option<String>,
    pub is_image: bool,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct CandidatePresentation {
    pub i18n: Option<I18nContent<I18nContent<Option<String>>>>,
    pub is_explicit_invalid: Option<bool>,
    pub is_explicit_blank: Option<bool>,
    pub is_disabled: Option<bool>,
    pub is_category_list: Option<bool>,
    pub invalid_vote_position: Option<String>, // top|bottom
    pub is_write_in: Option<bool>,
    pub sort_order: Option<i64>,
    pub urls: Option<Vec<CandidateUrl>>,
    pub subtype: Option<String>,
}

impl CandidatePresentation {
    pub fn new() -> CandidatePresentation {
        CandidatePresentation {
            i18n: None,
            is_explicit_invalid: Some(false),
            is_explicit_blank: Some(false),
            is_disabled: Some(false),
            is_category_list: Some(false),
            invalid_vote_position: None,
            is_write_in: Some(false),
            sort_order: None,
            urls: None,
            subtype: None,
        }
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct Candidate {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub contest_id: String,
    pub name: Option<String>,
    pub name_i18n: Option<I18nContent>,
    pub description: Option<String>,
    pub description_i18n: Option<I18nContent>,
    pub alias: Option<String>,
    pub alias_i18n: Option<I18nContent>,
    pub candidate_type: Option<String>,
    pub presentation: Option<CandidatePresentation>,
    pub annotations: Option<Annotations>,
}

impl Candidate {
    pub fn is_category_list(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.is_category_list)
            .flatten()
            .unwrap_or(false)
    }

    pub fn is_explicit_invalid(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.is_explicit_invalid)
            .flatten()
            .unwrap_or(false)
    }

    pub fn is_explicit_blank(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.is_explicit_blank)
            .flatten()
            .unwrap_or(false)
    }

    pub fn is_disabled(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.is_disabled)
            .flatten()
            .unwrap_or(false)
    }

    pub fn is_write_in(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.is_write_in)
            .flatten()
            .unwrap_or(false)
    }

    /// Whether this entry represents a candidate elected by acclamation.
    ///
    /// Blank/invalid markers, withdrawn candidates, and empty write-in slots
    /// are ballot configuration artefacts rather than elected candidates.
    pub fn is_acclamation_eligible(&self) -> bool {
        !self.is_explicit_blank()
            && !self.is_explicit_invalid()
            && !self.is_disabled()
            && !self.is_write_in()
    }

    pub fn set_is_write_in(&mut self, is_write_in: bool) {
        let mut presentation =
            self.presentation.clone().unwrap_or(Default::default());
        presentation.is_write_in = Some(is_write_in);
        self.presentation = Some(presentation);
    }
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum CandidatesOrder {
    #[strum(serialize = "random")]
    #[serde(rename = "random")]
    Random,
    #[strum(serialize = "custom")]
    #[serde(rename = "custom")]
    Custom,
    #[strum(serialize = "alphabetical")]
    #[serde(rename = "alphabetical")]
    #[default]
    Alphabetical,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    Copy,
    EnumString,
    Display,
    Default,
)]
pub enum EarlyVotingPolicy {
    #[strum(serialize = "allow_early_voting")]
    #[serde(rename = "allow_early_voting")]
    AllowEarlyVoting,
    #[strum(serialize = "no_early_voting")]
    #[serde(rename = "no_early_voting")]
    #[default]
    NoEarlyVoting,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum ContestsOrder {
    #[strum(serialize = "random")]
    #[serde(rename = "random")]
    Random,
    #[strum(serialize = "custom")]
    #[serde(rename = "custom")]
    Custom,
    #[strum(serialize = "alphabetical")]
    #[serde(rename = "alphabetical")]
    #[default]
    Alphabetical,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum CastVoteGoldLevelPolicy {
    #[strum(serialize = "gold-level")]
    #[serde(rename = "gold-level")]
    GoldLevel,
    #[strum(serialize = "no-gold-level")]
    #[serde(rename = "no-gold-level")]
    #[default]
    NoGoldLevel,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum StartScreenTitlePolicy {
    #[strum(serialize = "election")]
    #[serde(rename = "election")]
    #[default]
    Election,
    #[strum(serialize = "election-event")]
    #[serde(rename = "election-event")]
    ElectionEvent,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum ESecurityConfirmationPolicy {
    #[strum(serialize = "none")]
    #[serde(rename = "none")]
    #[default]
    NONE,
    #[strum(serialize = "mandatory")]
    #[serde(rename = "mandatory")]
    MANDATORY,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum AuditButtonCfg {
    #[strum(serialize = "show")]
    #[serde(rename = "show")]
    #[default]
    SHOW,
    #[strum(serialize = "not-show")]
    #[serde(rename = "not-show")]
    NOT_SHOW,
    #[strum(serialize = "show-in-help")]
    #[serde(rename = "show-in-help")]
    SHOW_IN_HELP,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum ShowCastVoteLogs {
    #[strum(serialize = "show-logs-tab")]
    #[serde(rename = "show-logs-tab")]
    ShowLogsTab,
    #[strum(serialize = "hide-logs-tab")]
    #[serde(rename = "hide-logs-tab")]
    #[default]
    HideLogsTab,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum VotingPortalDateTimeFormat {
    #[strum(serialize = "legacy-gb-24h")]
    #[serde(rename = "legacy-gb-24h")]
    #[default]
    LegacyGb24h,
    #[strum(serialize = "iso-local")]
    #[serde(rename = "iso-local")]
    IsoLocal,
    #[strum(serialize = "us-12h")]
    #[serde(rename = "us-12h")]
    Us12h,
    #[strum(serialize = "locale-medium")]
    #[serde(rename = "locale-medium")]
    LocaleMedium,
    #[strum(serialize = "date-only")]
    #[serde(rename = "date-only")]
    DateOnly,
    /// Operator-supplied pattern using the shared date/time tokens
    /// (`yyyy`, `MM`, `dd`, `HH`, `mm`, `ss`). Serializes as `{"custom": "<pattern>"}`
    /// so it coexists with the preset variants in the same presentation field.
    #[strum(default)]
    #[serde(rename = "custom")]
    Custom(String),
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum ElectionsOrder {
    #[strum(serialize = "random")]
    #[serde(rename = "random")]
    Random,
    #[strum(serialize = "custom")]
    #[serde(rename = "custom")]
    Custom,
    #[strum(serialize = "alphabetical")]
    #[serde(rename = "alphabetical")]
    #[default]
    Alphabetical,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct Election {
    pub id: String,
    pub election_event_id: String,
    pub tenant_id: String,
    pub name: Option<String>,
    pub name_i18n: Option<I18nContent>,
    pub description: Option<String>,
    pub description_i18n: Option<I18nContent>,
    pub alias: Option<String>,
    pub alias_i18n: Option<I18nContent>,
    pub image_document_id: Option<String>,
    pub contests: Vec<Contest>,
    pub presentation: Option<ElectionPresentation>,
    pub annotations: Option<Annotations>,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum InvalidVotePolicy {
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    #[default]
    ALLOWED,
    #[strum(serialize = "warn")]
    #[serde(rename = "warn")]
    WARN,
    #[strum(serialize = "warn-invalid-implicit-and-explicit")]
    #[serde(rename = "warn-invalid-implicit-and-explicit")]
    WARN_INVALID_IMPLICIT_AND_EXPLICIT,
    #[strum(serialize = "not-allowed")]
    #[serde(rename = "not-allowed")]
    NOT_ALLOWED,
    // Same as ALLOWED, except the explicit-invalid marker becomes a
    // mutually exclusive selection: picking it clears any other selected
    // candidates (and vice versa), so it can't be bundled with them. See
    // `ballotSelectionsSlice.ts` for the enforcement, which mirrors how
    // blank vote is already exclusive against other selections.
    #[strum(serialize = "allowed-with-exclusive-explicit")]
    #[serde(rename = "allowed-with-exclusive-explicit")]
    ALLOWED_WITH_EXCLUSIVE_EXPLICIT,
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
)]
pub enum CandidatesSelectionPolicy {
    #[strum(serialize = "radio")]
    #[serde(rename = "radio")]
    RADIO, // if you select one, the previously selected one gets unselected
    #[strum(serialize = "cumulative")]
    #[serde(rename = "cumulative")]
    CUMULATIVE, // default behaviour
}

#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum CandidatesIconCheckboxPolicy {
    #[strum(serialize = "square-checkbox")]
    #[serde(rename = "square-checkbox")]
    #[default]
    SQUARE_CHECKBOX, // Checkbox icon by default
    #[strum(serialize = "round-checkbox")]
    #[serde(rename = "round-checkbox")]
    ROUND_CHECKBOX, // RadioButton icon
}

/// How a contest's candidates are laid out on the ballot screen.
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    Copy,
    EnumString,
    Display,
    Default,
)]
pub enum CandidatesLayout {
    /// One card per candidate, in `columns` columns.
    #[strum(serialize = "list")]
    #[serde(rename = "list")]
    #[default]
    List,
    /// A dense grid of numbered cells with a fill-in circle, filled column
    /// by column, like a printed paper ballot.
    #[strum(serialize = "paper-grid")]
    #[serde(rename = "paper-grid")]
    PaperGrid,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum KeysCeremonyPolicy {
    #[strum(serialize = "ELECTION_EVENT")]
    #[serde(rename = "ELECTION_EVENT")]
    #[default]
    ELECTION_EVENT,
    #[strum(serialize = "ELECTION")]
    #[serde(rename = "ELECTION")]
    ELECTION,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum SupportMaterialsPolicy {
    #[default]
    Off,
    Optional,
    MandatoryForVoting,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct ElectionEventMaterials {
    pub policy: Option<SupportMaterialsPolicy>,
}

impl ElectionEventMaterials {
    pub fn effective_policy(&self) -> SupportMaterialsPolicy {
        self.policy.unwrap_or_default()
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct ElectionEventLanguageConf {
    pub enabled_language_codes: Option<Vec<String>>,
    pub default_language_code: Option<String>,
    pub language_detection_policy: Option<LanguageDetectionPolicy>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ResultsWebsiteStatus {
    Enabled,
    #[default]
    Disabled,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ResultsWebsiteAccess {
    #[default]
    Public,
    Authenticated,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum ResultsWebsiteVisibilityScope {
    #[default]
    FullEvent,
    AreaBased,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct ResultsWebsitePolicy {
    pub status: ResultsWebsiteStatus,
    pub access: ResultsWebsiteAccess,
    pub visibility_scope: ResultsWebsiteVisibilityScope,
}

fn deserialize_optional_json_string<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(value)) => Ok(Some(value)),
        Some(value) => serde_json::to_string(&value)
            .map(Some)
            .map_err(serde::de::Error::custom),
    }
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EChecksPeriodPolicy {
    #[strum(serialize = "unlimited")]
    #[serde(rename = "unlimited")]
    #[default]
    UNLIMITED,
    #[strum(serialize = "until-date")]
    #[serde(rename = "until-date")]
    UNTIL_DATE,
}

/// Whether a voter can still view a cast ballot at a given instant.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ChecksPeriod {
    Unlimited,
    OpenUntil(DateTime<Utc>),
    Ended(DateTime<Utc>),
}

pub const RECEIPTS_PRESENTATION_KEY: &str = "receipts";

#[derive(
    Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone, Default,
)]
pub struct ReceiptsPresentation {
    pub policy: Option<ReceiptsPolicy>,
    pub checks_period_policy: Option<EChecksPeriodPolicy>,
    /// RFC 3339 date and time with its offset. Required with `until-date`.
    pub checks_available_until: Option<String>,
}

impl ReceiptsPresentation {
    pub fn checks_period(
        &self,
        now: DateTime<Utc>,
    ) -> anyhow::Result<ChecksPeriod> {
        match self.checks_period_policy.clone().unwrap_or_default() {
            EChecksPeriodPolicy::UNLIMITED => Ok(ChecksPeriod::Unlimited),
            EChecksPeriodPolicy::UNTIL_DATE => {
                let until = self
                    .checks_available_until
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        anyhow!(
                            "checks_available_until is required with the {} checks period policy",
                            EChecksPeriodPolicy::UNTIL_DATE
                        )
                    })?;
                let until = DateTime::parse_from_rfc3339(until)
                    .map_err(|error| {
                        anyhow!(
                            "checks_available_until is not a date and time with an offset: {error}"
                        )
                    })?
                    .with_timezone(&Utc);
                Ok(if now > until {
                    ChecksPeriod::Ended(until)
                } else {
                    ChecksPeriod::OpenUntil(until)
                })
            }
        }
    }
}

/// Reads only the receipts settings of a stored event presentation, so that
/// an unrelated field that fails to parse does not decide whether voters can
/// view their ballots.
pub fn checks_period_from_presentation(
    presentation: Option<&serde_json::Value>,
    now: DateTime<Utc>,
) -> anyhow::Result<ChecksPeriod> {
    let receipts = presentation
        .and_then(|value| value.get(RECEIPTS_PRESENTATION_KEY))
        .filter(|value| !value.is_null());
    let Some(receipts) = receipts else {
        return Ok(ChecksPeriod::Unlimited);
    };
    serde_json::from_value::<ReceiptsPresentation>(receipts.clone())
        .map_err(|error| anyhow!("invalid receipts settings: {error}"))?
        .checks_period(now)
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct ElectionEventPresentation {
    /// Internal immutable identity mode. Missing values retain historical behavior.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot_identity: Option<crate::types::vote_privacy::BallotIdentity>,
    /// Network data is never part of a privacy ballot or its signed log entry.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network_data_policy:
        Option<crate::types::vote_privacy::NetworkDataPolicy>,
    pub i18n: Option<I18nContent<I18nContent<Option<String>>>>,
    pub materials: Option<ElectionEventMaterials>,
    pub language_conf: Option<ElectionEventLanguageConf>,
    pub logo_url: Option<String>,
    pub redirect_finish_url: Option<String>,
    pub kiosk_redirect_finish_url: Option<String>,
    pub css: Option<String>,
    pub skip_election_list: Option<bool>,
    pub show_user_profile: Option<bool>, // default is true
    pub show_cast_vote_logs: Option<ShowCastVoteLogs>,
    pub elections_order: Option<ElectionsOrder>,
    pub voting_portal_countdown_policy: Option<VotingPortalCountdownPolicy>,
    pub custom_urls: Option<CustomUrls>,
    pub keys_ceremony_policy: Option<KeysCeremonyPolicy>,
    pub contest_encryption_policy: Option<ContestEncryptionPolicy>,
    pub decoded_ballot_inclusion_policy: Option<DecodedBallotsInclusionPolicy>,
    pub locked_down: Option<LockedDown>,
    pub publish_policy: Option<Publish>,
    pub enrollment: Option<Enrollment>,
    pub otp: Option<Otp>,
    pub voter_signing_policy: Option<VoterSigningPolicy>,
    /// Who signs the event's electoral log entries; missing means
    /// [`ElectoralLogSignerPolicy::SOFTWARE`], as before this field existed.
    /// Skipped by Borsh, as `ballot_tracker_policy` is: a positional field
    /// would change `ballot_style_hash` for every election. Not written when
    /// unset, so re-serialized events don't gain the key.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub electoral_log_signer_policy: Option<ElectoralLogSignerPolicy>,
    pub voter_certificate_policy: Option<VoterCertificatePolicy>,
    pub weighted_voting_policy: Option<WeightedVotingPolicy>,
    pub ceremonies_policy: Option<CeremoniesPolicy>,
    pub delegated_voting_policy: Option<DelegatedVotingPolicy>,
    #[borsh(skip)]
    #[serde(default, deserialize_with = "deserialize_optional_json_string")]
    pub results_website: Option<String>,
    pub voting_portal_datetime_format: Option<VotingPortalDateTimeFormat>,
    #[borsh(skip)]
    pub batch_anonymity_policy: Option<BatchAnonymityPolicy>,
    /// Whether the tally converts its reports to PDF; missing means it does,
    /// as before this field existed. Skipped in Borsh so that published ballot
    /// styles keep their hashes, and not written when unset, so re-serialized
    /// events don't gain the key.
    #[borsh(skip)]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_tally_pdf_policy"
    )]
    pub tally_pdf_policy: Option<TallyPdfPolicy>,
    /// Which reports the tally renders; missing means all of them, as before
    /// this field existed. Skipped in Borsh and when unset, as
    /// `tally_pdf_policy` is.
    #[borsh(skip)]
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_tally_reports_policy"
    )]
    pub tally_reports_policy: Option<TallyReportsPolicy>,
    /// Skipped by Borsh for the reason `Contest::is_acclaimed` is: one more
    /// positional field would change `ballot_style_hash` for every election.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipts: Option<ReceiptsPresentation>,
    /// Skipped in Borsh so that published ballot styles keep their hashes.
    #[borsh(skip)]
    pub voter_accessibility_settings_policy:
        Option<VoterAccessibilitySettingsPolicy>,
    /// Skipped in Borsh so that published ballot styles keep their hashes.
    #[borsh(skip)]
    pub audio_instructions_policy: Option<AudioInstructionsPolicy>,
    /// Screen-capture deterrents on the ballot and review screens; read it
    /// through [`ElectionEventPresentation::screen_capture_policy`]. Skipped
    /// in Borsh so that published ballot styles keep their hashes, and not
    /// written when unset, so re-serialized events don't gain the key.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screen_capture_policy: Option<ScreenCapturePolicy>,
    /// The event's configured timezones and its primary one (VOTE-LIFECYCLE).
    /// Display and configuration data only: skipped in Borsh so ballot-style
    /// hashes (and the auditable ballots that carry them) don't change.
    #[borsh(skip)]
    pub timezones: Option<ElectionEventTimeZones>,
    /// Lifecycle decisions that are part of the (signed) configuration. The
    /// configuration approval signs them through the publication digest
    /// (JSON), not through Borsh.
    #[borsh(skip)]
    pub lifecycle_policies: Option<LifecyclePolicies>,
    /// Whether each ballot box is sealed at close (VOTE-FREEZE). Read it
    /// through [`ElectionEventPresentation::ballot_box_seal_policy`]. Skipped
    /// in Borsh so ballot-style hashes don't change.
    #[borsh(skip)]
    #[serde(default)]
    pub ballot_box_seal_policy: Option<BallotBoxSealPolicy>,
    /// Who can download a sealed box's seal record (VOTE-FREEZE). Read it
    /// through [`ElectionEventPresentation::ballot_box_seal_record_policy`].
    /// Skipped in Borsh so ballot-style hashes don't change.
    #[borsh(skip)]
    #[serde(default)]
    pub ballot_box_seal_record_policy: Option<BallotBoxSealRecordPolicy>,
    #[borsh(skip)]
    #[serde(default)]
    pub ballot_tracker_policy: Option<BallotTrackerPolicy>,
    /// File-byte verification is enforced by the import worker. Skipped by
    /// Borsh to preserve existing published ballot-style hashes.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_integrity_policy:
        Option<crate::types::voter_import::FileIntegrityPolicy>,
}

impl ElectionEventPresentation {
    pub fn file_integrity_policy(
        &self,
    ) -> crate::types::voter_import::FileIntegrityPolicy {
        self.file_integrity_policy.unwrap_or_default()
    }

    /// `DO_NOT_SEAL` only when set; unset means `SEAL_AT_CLOSE`.
    pub fn ballot_box_seal_policy(&self) -> BallotBoxSealPolicy {
        self.ballot_box_seal_policy.unwrap_or_default()
    }

    /// `PUBLIC` only when set; unset means `RESTRICTED`.
    pub fn ballot_box_seal_record_policy(&self) -> BallotBoxSealRecordPolicy {
        self.ballot_box_seal_record_policy.unwrap_or_default()
    }

    /// `DISABLED` when unset, as for events made before the policy existed.
    pub fn screen_capture_policy(&self) -> ScreenCapturePolicy {
        self.screen_capture_policy.unwrap_or_default()
    }
}

impl ElectionEventPresentation {
    pub fn receipts_policy(&self) -> ReceiptsPolicy {
        self.receipts
            .as_ref()
            .and_then(|receipts| receipts.policy.clone())
            .unwrap_or_default()
    }
}

/// Which timezone the Logs tab and log exports show.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum LogTimeZonePolicy {
    /// The event's primary timezone for every row.
    #[strum(serialize = "primary")]
    #[serde(rename = "primary")]
    PRIMARY,
    /// Each row's election timezone (the primary for event-wide rows).
    #[default]
    #[strum(serialize = "election")]
    #[serde(rename = "election")]
    ELECTION,
}

/// The timezones an election event works with. Zones are IANA names in
/// their tzdata canonical form (`Asia/Kolkata`, not `Asia/Calcutta`).
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct ElectionEventTimeZones {
    /// At least one; elections choose theirs from this list.
    pub configured: Vec<String>,
    /// One of `configured`: event-wide schedules, reports and elections
    /// without their own timezone use it.
    pub primary: String,
    #[serde(default)]
    pub logs: LogTimeZonePolicy,
}

/// When voting can open with respect to initialization.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum InitializationScope {
    /// A Post opens once it is initialized.
    #[default]
    #[strum(serialize = "post")]
    #[serde(rename = "post")]
    POST,
    /// No Post opens until every Post is initialized.
    #[strum(serialize = "event")]
    #[serde(rename = "event")]
    EVENT,
    /// A Post opens once every country under it is initialized.
    #[strum(serialize = "post-and-country")]
    #[serde(rename = "post-and-country")]
    POST_AND_COUNTRY,
}

/// What a scheduled close does when Close voting needs signatures and the
/// close isn't covered by a signed configuration.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum UnsignedScheduledClosePolicy {
    /// The close doesn't run; the election's signers close it with signatures.
    #[default]
    #[strum(serialize = "refuse")]
    #[serde(rename = "refuse")]
    REFUSE,
    /// The close runs at its deadline, recorded as closed by the schedule
    /// without signatures.
    #[strum(serialize = "run-as-system")]
    #[serde(rename = "run-as-system")]
    RUN_AS_SYSTEM,
}

/// Lifecycle decisions kept in the event presentation, so the configuration
/// approval signs them.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct LifecyclePolicies {
    #[serde(default)]
    pub initialization_scope: InitializationScope,
    #[serde(default)]
    pub unsigned_scheduled_close: UnsignedScheduledClosePolicy,
}

impl ElectionEvent {
    pub fn get_presentation(
        &self,
    ) -> Result<Option<ElectionEventPresentation>, Error<serde_json::Error>>
    {
        self.presentation
            .clone()
            .map(|presentation_value| deserialize_value(presentation_value))
            .transpose()
    }
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
)]
pub enum EGracePeriodPolicy {
    #[strum(serialize = "no-grace-period")]
    #[serde(rename = "no-grace-period")]
    NO_GRACE_PERIOD,
    #[strum(serialize = "grace-period-without-alert")]
    #[serde(rename = "grace-period-without-alert")]
    GRACE_PERIOD_WITHOUT_ALERT,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct VotingPeriodDates {
    pub start_date: Option<String>,
    pub end_date: Option<String>,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
)]
pub enum EInitializeReportPolicy {
    #[strum(serialize = "required")]
    #[serde(rename = "required")]
    REQUIRED,
    #[strum(serialize = "not-required")]
    #[serde(rename = "not-required")]
    NOT_REQUIRED,
}

impl Default for EInitializeReportPolicy {
    fn default() -> Self {
        EInitializeReportPolicy::NOT_REQUIRED
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct VotingPortalCountdownPolicy {
    pub policy: Option<ECountdownPolicy>,
    pub countdown_anticipation_secs: Option<u64>,
    pub countdown_alert_anticipation_secs: Option<u64>,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Clone,
    EnumString,
    Display,
)]
pub enum ECountdownPolicy {
    NO_COUNTDOWN,
    COUNTDOWN,
    COUNTDOWN_WITH_ALERT,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EUnderVotePolicy {
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    #[default]
    ALLOWED,
    #[strum(serialize = "warn")]
    #[serde(rename = "warn")]
    WARN,
    #[strum(serialize = "warn-only-in-review")]
    #[serde(rename = "warn-only-in-review")]
    WARN_ONLY_IN_REVIEW,
    #[strum(serialize = "warn-and-alert")]
    #[serde(rename = "warn-and-alert")]
    WARN_AND_ALERT,
    #[strum(serialize = "warn-and-confirm-in-review")]
    #[serde(rename = "warn-and-confirm-in-review")]
    WARN_AND_CONFIRM_IN_REVIEW,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EBlankVotePolicy {
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    #[default]
    ALLOWED,
    #[strum(serialize = "warn")]
    #[serde(rename = "warn")]
    WARN,
    #[strum(serialize = "warn-only-in-review")]
    #[serde(rename = "warn-only-in-review")]
    WARN_ONLY_IN_REVIEW,
    #[strum(serialize = "not-allowed")]
    #[serde(rename = "not-allowed")]
    NOT_ALLOWED,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EOverVotePolicy {
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    ALLOWED,
    #[strum(serialize = "allowed-with-msg")]
    #[serde(rename = "allowed-with-msg")]
    ALLOWED_WITH_MSG,
    #[strum(serialize = "allowed-with-msg-and-alert")]
    #[serde(rename = "allowed-with-msg-and-alert")]
    #[default]
    ALLOWED_WITH_MSG_AND_ALERT,
    #[strum(serialize = "not-allowed-with-msg-and-alert")]
    #[serde(rename = "not-allowed-with-msg-and-alert")]
    NOT_ALLOWED_WITH_MSG_AND_ALERT,
    #[strum(serialize = "not-allowed-with-msg-and-disable")]
    #[serde(rename = "not-allowed-with-msg-and-disable")]
    NOT_ALLOWED_WITH_MSG_AND_DISABLE,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EDuplicatedRankPolicy {
    #[strum(serialize = "allowed-warn-and-dialog")]
    #[serde(rename = "allowed-warn-and-dialog")]
    #[default]
    ALLOWED_WARN_AND_DIALOG,
    #[strum(serialize = "not-allowed-warn-and-dialog")]
    #[serde(rename = "not-allowed-warn-and-dialog")]
    NOT_ALLOWED_WARN_AND_DIALOG,
}

#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum EPreferenceGapsPolicy {
    #[strum(serialize = "allowed-warn-and-dialog")]
    #[serde(rename = "allowed-warn-and-dialog")]
    #[default]
    ALLOWED_WARN_AND_DIALOG,
    #[strum(serialize = "not-allowed-warn-and-dialog")]
    #[serde(rename = "not-allowed-warn-and-dialog")]
    NOT_ALLOWED_WARN_AND_DIALOG,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct ElectionPresentation {
    pub i18n: Option<I18nContent<I18nContent<Option<String>>>>,
    pub dates: Option<VotingPeriodDates>,
    pub language_conf: Option<ElectionEventLanguageConf>,
    pub contests_order: Option<ContestsOrder>,
    pub audit_button_cfg: Option<AuditButtonCfg>,
    pub sort_order: Option<i64>,
    pub cast_vote_confirm: Option<bool>,
    pub cast_vote_gold_level: Option<CastVoteGoldLevelPolicy>,
    pub start_screen_title_policy: Option<StartScreenTitlePolicy>,
    pub is_grace_priod: Option<bool>,
    pub grace_period_policy: Option<EGracePeriodPolicy>,
    pub grace_period_secs: Option<u64>,
    pub init_report: Option<InitReport>,
    pub manual_start_voting_period: Option<ManualStartVotingPeriod>,
    pub voting_period_end: Option<VotingPeriodEnd>,
    pub tally: Option<Tally>,
    pub initialization_report_policy: Option<EInitializeReportPolicy>,
    pub security_confirmation_policy: Option<ESecurityConfirmationPolicy>,
    pub consolidated_report_policy: Option<ConsolidatedReportPolicy>,
    /// The policy to determine if the voter can decline to vote for an election level.
    pub decline_to_vote_policy: Option<DeclineToVotePolicy>,
    /// The policy to determine the screen the back button of the voting
    /// screen navigates to. Defaults to the election selection screen for
    /// backwards compatibility.
    pub voting_screen_back_policy: Option<VotingScreenBackPolicy>,
    #[borsh(skip)]
    pub css: Option<String>,
    /// The policy to determine if a ballot blank in every contest is
    /// recorded and reported as a blank ballot at the election level.
    ///
    /// Appended after all pre-existing fields (rather than grouped next to
    /// decline_to_vote_policy) to preserve the Borsh binary layout of
    /// already-serialized ElectionPresentation/BallotStyle payloads.
    pub blank_ballots_policy: Option<BlankBallotsPolicy>,
    /// One of the event's configured timezones; `None` uses the primary.
    /// Every area under the election uses it (VOTE-LIFECYCLE).
    #[borsh(skip)]
    pub timezone: Option<String>,
    /// A planned closing date shown to voters when no close is scheduled
    /// (meta#15607). Display only: nothing is scheduled from it, so the
    /// voting period still ends only when an operator closes it or an
    /// END_VOTING_PERIOD event is scheduled.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_voting_close: Option<PlannedVotingClose>,
}

/// A display-only planned close: an RFC 3339 instant and, optionally, the
/// zone it is read in (one of the event's configured timezones).
#[derive(
    Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone, Default,
)]
pub struct PlannedVotingClose {
    pub scheduled_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
}

impl hasura_core::Election {
    pub fn get_presentation(&self) -> Option<ElectionPresentation> {
        let election_presentation: Option<ElectionPresentation> = self
            .presentation
            .clone()
            .map(|value| deserialize_value(value).ok())
            .flatten();

        election_presentation
    }
}

impl Default for ElectionPresentation {
    fn default() -> ElectionPresentation {
        ElectionPresentation {
            init_report: Some(InitReport::ALLOWED),
            manual_start_voting_period: Some(ManualStartVotingPeriod::ALLOWED),
            voting_period_end: Some(VotingPeriodEnd::DISALLOWED),
            tally: Some(Tally::ALWAYS_ALLOW),
            i18n: None,
            dates: None,
            language_conf: None,
            contests_order: None,
            audit_button_cfg: None,
            sort_order: None,
            cast_vote_confirm: None,
            cast_vote_gold_level: Some(CastVoteGoldLevelPolicy::NoGoldLevel),
            start_screen_title_policy: Some(StartScreenTitlePolicy::Election),
            is_grace_priod: None,
            grace_period_policy: None,
            grace_period_secs: None,
            initialization_report_policy: None,
            security_confirmation_policy: None,
            consolidated_report_policy: Some(
                ConsolidatedReportPolicy::default(),
            ),
            decline_to_vote_policy: Some(DeclineToVotePolicy::default()),
            voting_screen_back_policy: Some(VotingScreenBackPolicy::default()),
            css: None,
            blank_ballots_policy: Some(BlankBallotsPolicy::default()),
            timezone: None,
            planned_voting_close: None,
        }
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct AreaPresentation {
    pub allow_early_voting: Option<EarlyVotingPolicy>,
}

impl AreaPresentation {
    pub fn is_early_voting(&self) -> bool {
        self.allow_early_voting.clone().unwrap_or_default()
            == EarlyVotingPolicy::AllowEarlyVoting
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct SubtypePresentation {
    pub name: Option<String>,
    pub name_i18n: Option<I18nContent<Option<String>>>,
    pub sort_order: Option<i64>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct TypePresentation {
    pub name: Option<String>,
    pub name_i18n: Option<I18nContent<Option<String>>>,
    pub sort_order: Option<i64>,
    pub subtypes_presentation:
        Option<HashMap<String, Option<SubtypePresentation>>>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct ContestPresentation {
    pub i18n: Option<I18nContent<I18nContent<Option<String>>>>,
    pub allow_writeins: Option<bool>,
    pub base32_writeins: Option<bool>,
    pub invalid_vote_policy: Option<InvalidVotePolicy>, /* allowed|warn|warn-invalid-implicit-and-explicit */
    pub under_vote_policy: Option<EUnderVotePolicy>,
    pub blank_vote_policy: Option<EBlankVotePolicy>,
    pub over_vote_policy: Option<EOverVotePolicy>,
    pub duplicated_rank_policy: Option<EDuplicatedRankPolicy>,
    pub preference_gaps_policy: Option<EPreferenceGapsPolicy>,
    pub pagination_policy: Option<String>,
    pub cumulative_number_of_checkboxes: Option<u64>,
    pub shuffle_categories: Option<bool>,
    pub shuffle_category_list: Option<Vec<String>>,
    pub show_points: Option<bool>,
    pub enable_checkable_lists: Option<String>, /* disabled|allow-selecting-candidates-and-lists|allow-selecting-candidates|allow-selecting-lists */
    pub collapsible_lists: Option<String>, /* disabled|enabled-expanded|enabled-collapsed */
    pub candidates_order: Option<CandidatesOrder>,
    pub candidates_selection_policy: Option<CandidatesSelectionPolicy>,
    pub candidates_icon_checkbox_policy: Option<CandidatesIconCheckboxPolicy>,
    pub max_selections_per_type: Option<u64>,
    pub types_presentation: Option<HashMap<String, Option<TypePresentation>>>,
    pub sort_order: Option<i64>,
    pub columns: Option<u64>,
    /// Skipped in Borsh so that published ballot styles keep their hashes.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates_layout: Option<CandidatesLayout>,
}

impl ContestPresentation {
    pub fn new() -> ContestPresentation {
        ContestPresentation {
            i18n: None,
            allow_writeins: Some(true),
            base32_writeins: Some(true),
            invalid_vote_policy: Some(InvalidVotePolicy::ALLOWED),
            blank_vote_policy: Some(EBlankVotePolicy::ALLOWED),
            over_vote_policy: Some(EOverVotePolicy::ALLOWED),
            pagination_policy: Some("".to_owned()),
            cumulative_number_of_checkboxes: None,
            shuffle_categories: Some(false),
            shuffle_category_list: None,
            show_points: Some(false),
            enable_checkable_lists: None,
            collapsible_lists: None,
            candidates_order: None,
            candidates_selection_policy: None,
            candidates_icon_checkbox_policy: None,
            max_selections_per_type: None,
            types_presentation: None,
            sort_order: None,
            under_vote_policy: Some(EUnderVotePolicy::ALLOWED),
            duplicated_rank_policy: Some(EDuplicatedRankPolicy::default()),
            preference_gaps_policy: Some(EPreferenceGapsPolicy::default()),
            columns: None,
            candidates_layout: None,
        }
    }
}

impl Default for ContestPresentation {
    fn default() -> Self {
        ContestPresentation::new()
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct Contest {
    pub id: String,
    /// Stable CSS identifier, included in the signed ballot-style bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub name: Option<String>,
    pub name_i18n: Option<I18nContent>,
    pub description: Option<String>,
    pub description_i18n: Option<I18nContent>,
    pub alias: Option<String>,
    pub alias_i18n: Option<I18nContent>,
    pub max_votes: i64,
    pub min_votes: i64,
    pub winning_candidates_num: i64,
    pub voting_type: Option<String>,
    pub counting_algorithm: Option<CountingAlgType>, /* plurality-at-large|borda-nauru|borda|borda-mas-madrid|desborda3|desborda2|desborda|cumulative */
    pub is_encrypted: bool,
    /// Whether this contest was decided by acclamation. `None` on ballot
    /// styles published before the field existed, which is why every read
    /// goes through [`Contest::is_acclaimed`].
    ///
    /// Skipped by Borsh, which is positional: serializing it would add a
    /// byte to every contest and so change `ballot_style_hash` for every
    /// election, including ones with no acclaimed contest. That hash is part
    /// of what the voter's key signs, so previously cast ballots would stop
    /// verifying in the ballot verifier.
    ///
    /// The cost is that no signature or hash notices if a ballot style's
    /// acclaimed set changes after ballots were cast, even though that
    /// changes which contests are encoded. What catches it instead is
    /// `check_ballot_contests_match_style`, which compares the contests a
    /// ballot names against the ones its style encodes. That covers ballots
    /// carrying their own config - the verifier and the portal - but not the
    /// tally, which decodes bare plaintexts against the ballot style it is
    /// handed. Changing this flag after publication has to stay an
    /// administrative prohibition.
    #[borsh(skip)]
    pub is_acclaimed: Option<bool>,
    pub candidates: Vec<Candidate>,
    pub presentation: Option<ContestPresentation>,
    pub created_at: Option<String>,
    pub annotations: Option<Annotations>,
    pub tie_breaking_policy: Option<TieBreakingPolicy>,
}

impl Contest {
    /// An acclaimed contest is displayed to the voter but never encoded into
    /// the ballot: it has no selectable options and no recorded votes.
    pub fn is_acclaimed(&self) -> bool {
        self.is_acclaimed.unwrap_or(false)
    }

    pub fn allow_writeins(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.allow_writeins)
            .flatten()
            .unwrap_or(false)
    }

    pub fn get_counting_algorithm(&self) -> CountingAlgType {
        self.counting_algorithm.unwrap_or_default()
    }

    /// Maximum number of candidate marks one non-blank ballot can
    /// legitimately contribute in this contest. Delegates to
    /// `effective_max_marks_per_ballot_typed`, which shares its computation
    /// with the string-keyed variant the Hasura `Contest` representation
    /// uses, so the two cannot disagree about the same contest.
    pub fn max_marks_per_ballot(&self) -> u64 {
        let cumulative_number_of_checkboxes =
            self.presentation.as_ref().and_then(|presentation| {
                presentation.cumulative_number_of_checkboxes
            });
        effective_max_marks_per_ballot_typed(
            Some(self.max_votes),
            self.get_counting_algorithm(),
            cumulative_number_of_checkboxes,
        )
    }

    pub fn base32_writeins(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.base32_writeins)
            .flatten()
            .unwrap_or(true)
    }

    /// Get the invalid vote policy configuration value from the presentation.
    /// If the value or the parent object is not set, return the default value.
    pub fn get_invalid_vote_policy(&self) -> InvalidVotePolicy {
        match self
            .presentation
            .as_ref()
            .map(|presentation| &presentation.invalid_vote_policy)
        {
            Some(policy) => policy.clone().unwrap_or_default(),
            _ => InvalidVotePolicy::default(),
        }
    }

    pub fn cumulative_number_of_checkboxes(&self) -> u64 {
        self.presentation
            .as_ref()
            .map(|presentation| {
                presentation.cumulative_number_of_checkboxes.unwrap_or(1)
            })
            .unwrap_or(1)
    }

    pub fn show_points(&self) -> bool {
        self.presentation
            .as_ref()
            .map(|presentation| presentation.show_points)
            .flatten()
            .unwrap_or(false)
    }

    pub fn get_invalid_candidate_ids(&self) -> Vec<String> {
        self.candidates
            .iter()
            .filter(|candidate| candidate.is_explicit_invalid())
            .collect::<Vec<&Candidate>>()
            .iter()
            .map(|candidate| candidate.id.clone())
            .collect()
    }

    /// Get the tie-breaking policy configuration value.
    /// If the value is not set, return the default value (RANDOM).
    pub fn get_tie_breaking_policy(&self) -> TieBreakingPolicy {
        self.tie_breaking_policy.clone().unwrap_or_default()
    }

    /// Get per-round tie resolutions from contest annotations.
    pub fn get_tie_resolutions(&self) -> Vec<TallySessionResolutionData> {
        self.annotations
            .as_ref()
            .and_then(|annotations| annotations.get("tie_resolutions"))
            .and_then(|json_str| {
                // Since Annotations stores strings, we just parse the string directly into our Vec
                serde_json::from_str::<Vec<TallySessionResolutionData>>(
                    json_str,
                )
                .ok()
            })
            .unwrap_or_default()
    }

    pub fn insert_tie_resolutions(
        contest: &mut Contest,
        contest_tie_resolutions: &Vec<TallySessionResolutionData>,
    ) -> anyhow::Result<()> {
        // Only inject if there is actually data to add
        if !contest_tie_resolutions.is_empty() {
            // Serialize the data back into a JSON string
            let tie_res_json_string =
                serde_json::to_string(&contest_tie_resolutions)?;

            // Clone existing annotations or create a new map if it's None
            let mut annotations =
                contest.annotations.clone().unwrap_or_default();

            // Insert the stringified JSON into the annotations map
            annotations
                .insert("tie_resolutions".to_string(), tie_res_json_string);

            contest.annotations = Some(annotations);
        }

        Ok(())
    }
}

/// Which ballots a cast vote is accepted with. A ballot of [`TYPES_VERSION`]
/// must always name the ballot style published for the voter's area and
/// election. A ballot of [`LEGACY_TYPES_VERSION`], whose tracker does not
/// cover the ballot style, is only accepted with `ALLOW_LEGACY`.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum BallotTrackerPolicy {
    #[default]
    #[strum(serialize = "style-bound")]
    #[serde(rename = "style-bound")]
    STYLE_BOUND,
    #[strum(serialize = "allow-legacy")]
    #[serde(rename = "allow-legacy")]
    ALLOW_LEGACY,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum Enrollment {
    #[default]
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    ENABLED,
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum Otp {
    #[default]
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    ENABLED,
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum DecodedBallotsInclusionPolicy {
    #[strum(serialize = "included")]
    #[serde(rename = "included")]
    INCLUDED,
    #[default]
    #[strum(serialize = "not-included")]
    #[serde(rename = "not-included")]
    NOT_INCLUDED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum ContestEncryptionPolicy {
    #[strum(serialize = "multiple-contests")]
    #[serde(rename = "multiple-contests")]
    MULTIPLE_CONTESTS,
    #[default]
    #[strum(serialize = "single-contest")]
    #[serde(rename = "single-contest")]
    SINGLE_CONTEST,
}

/// Who holds the keys that sign an election event's electoral log.
#[allow(non_camel_case_types)]
#[derive(
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    JsonSchema,
)]
pub enum ElectoralLogSignerPolicy {
    /// The platform's own keys, kept in its vault (the behaviour of every
    /// event created before this setting existed).
    #[default]
    #[strum(serialize = "software")]
    #[serde(rename = "software")]
    SOFTWARE,
    /// A signer the installation provides, whose keys are held outside the
    /// platform. An event that asks for it is refused, never signed with
    /// software keys, where none is installed.
    #[strum(serialize = "external")]
    #[serde(rename = "external")]
    EXTERNAL,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum VoterSigningPolicy {
    #[default]
    #[strum(serialize = "no-signature")]
    #[serde(rename = "no-signature")]
    NO_SIGNATURE,
    #[strum(serialize = "with-signature")]
    #[serde(rename = "with-signature")]
    WITH_SIGNATURE,
    /// Each ballot is signed with a key the browser keeps, and carries the
    /// platform's credential binding that key to the voter in the event
    /// (`crate::voter_credential`). The ballot box refuses ballots without
    /// both.
    #[strum(serialize = "with-credential")]
    #[serde(rename = "with-credential")]
    WITH_CREDENTIAL,
}

impl VoterSigningPolicy {
    /// Whether voters sign their ballots.
    pub fn signs_ballots(&self) -> bool {
        match self {
            Self::NO_SIGNATURE => false,
            Self::WITH_SIGNATURE | Self::WITH_CREDENTIAL => true,
        }
    }

    /// Whether ballots must carry a voter credential.
    pub fn requires_credential(&self) -> bool {
        match self {
            Self::NO_SIGNATURE | Self::WITH_SIGNATURE => false,
            Self::WITH_CREDENTIAL => true,
        }
    }
}

/// Whether the ballot box receives and signs a ballot at review, so that its
/// Ballot ID is proof of storage.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum ReceiptsPolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
    #[strum(serialize = "signed-by-ballot-box")]
    #[serde(rename = "signed-by-ballot-box")]
    SIGNED_BY_BALLOT_BOX,
}
/// The ballot box's public key, as published to voters' devices.
#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
pub struct BallotBoxKey {
    pub key_id: String,
    /// Base64 of the DER SubjectPublicKeyInfo.
    pub public_key: String,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum VoterCertificatePolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    ENABLED,
}

/// Whether the Voting Portal offers the voter its display settings: text size,
/// contrast, text spacing and motion.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum VoterAccessibilitySettingsPolicy {
    #[default]
    Disabled,
    Enabled,
}

/// Whether each Voting Portal screen offers spoken instructions, and where
/// the audio may come from: only the event's uploaded recordings, or the
/// browser's speech synthesis where a screen has no recording.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum AudioInstructionsPolicy {
    #[default]
    Disabled,
    Recorded,
    RecordedOrSynthesized,
}

/// The key of [`ScreenCapturePolicy`] in an event's presentation.
pub const SCREEN_CAPTURE_POLICY_KEY: &str = "screen_capture_policy";

/// The screen-capture deterrents the Voting Portal shows on the ballot and
/// review screens. A web page cannot stop the operating system or another
/// device from capturing the screen; these make capture visible and harder.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Default,
    EnumString,
    Display,
    VariantNames,
)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ScreenCapturePolicy {
    /// None of the deterrents.
    #[default]
    Disabled,
    /// A notice, reminders and a watermark saying the ballot is secret.
    Warn,
    /// As `Warn`, and the ballot is covered while the page is hidden or
    /// unfocused, and does not print.
    WarnAndMask,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum LockedDown {
    #[strum(serialize = "locked-down")]
    #[serde(rename = "locked-down")]
    LOCKED_DOWN,
    #[default]
    #[strum(serialize = "not-locked-down")]
    #[serde(rename = "not-locked-down")]
    NOT_LOCKED_DOWN,
}

/// Whether each ballot box (an election's area) is sealed when voting
/// closes: a signed hash of its ballots goes to the electoral log, its
/// ballots can no longer change and voting cannot open again (VOTE-FREEZE).
/// Sealing is the default; only an explicit `DO_NOT_SEAL` turns it off.
/// Locked once voting has opened.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    JsonSchema,
)]
pub enum BallotBoxSealPolicy {
    #[strum(serialize = "do-not-seal")]
    #[serde(rename = "do-not-seal")]
    DO_NOT_SEAL,
    #[default]
    #[strum(serialize = "seal-at-close")]
    #[serde(rename = "seal-at-close")]
    SEAL_AT_CLOSE,
}

/// Who can download the seal record of a sealed ballot box: the record lists
/// each ballot's hash, Ballot ID, disposition, weight and channel
/// (VOTE-FREEZE). Restricted keeps it a private event document that
/// administrators download and share; Public puts it in the public bucket,
/// readable without signing in. Locked once voting has opened on an event
/// that seals at close.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    JsonSchema,
)]
pub enum BallotBoxSealRecordPolicy {
    #[default]
    #[strum(serialize = "restricted")]
    #[serde(rename = "restricted")]
    RESTRICTED,
    #[strum(serialize = "public")]
    #[serde(rename = "public")]
    PUBLIC,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum Publish {
    #[default]
    #[strum(serialize = "always")]
    #[serde(rename = "always")]
    ALWAYS,
    #[strum(serialize = "after-lockdown")]
    #[serde(rename = "after-lockdown")]
    AFTER_LOCKDOWN,
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
#[serde(default)]
pub struct ElectionEventStatus {
    pub is_published: Option<bool>,
    pub voting_status: VotingStatus,
    pub kiosk_voting_status: VotingStatus,
    pub early_voting_status: VotingStatus,
    pub telephone_voting_status: VotingStatus,
    pub voting_period_dates: PeriodDates,
    pub kiosk_voting_period_dates: PeriodDates,
    pub early_voting_period_dates: PeriodDates,
    pub telephone_voting_period_dates: PeriodDates,
}

impl Default for ElectionEventStatus {
    fn default() -> Self {
        ElectionEventStatus {
            is_published: Some(false),
            voting_status: VotingStatus::NOT_STARTED,
            kiosk_voting_status: VotingStatus::NOT_STARTED,
            early_voting_status: VotingStatus::NOT_STARTED,
            telephone_voting_status: VotingStatus::NOT_STARTED,
            voting_period_dates: Default::default(),
            kiosk_voting_period_dates: Default::default(),
            early_voting_period_dates: Default::default(),
            telephone_voting_period_dates: Default::default(),
        }
    }
}

impl ElectionEventStatus {
    pub fn status_by_channel(
        &self,
        channel: VotingStatusChannel,
    ) -> VotingStatus {
        match channel {
            VotingStatusChannel::ONLINE => self.voting_status.clone(),
            VotingStatusChannel::KIOSK => self.kiosk_voting_status.clone(),
            VotingStatusChannel::EARLY_VOTING => {
                self.early_voting_status.clone()
            }
            VotingStatusChannel::TELEPHONE => {
                self.telephone_voting_status.clone()
            }
        }
    }

    /// Close EARLY_VOTING channel's status automatically if the new online
    /// status is OPEN or CLOSED
    pub fn close_early_voting_if_online_status_change(
        &mut self,
        channel: VotingStatusChannel,
        new_status: VotingStatus,
    ) {
        let should_close_early_voting = channel == VotingStatusChannel::ONLINE
            && (new_status == VotingStatus::OPEN
                || new_status == VotingStatus::CLOSED);

        if should_close_early_voting
            && self.status_by_channel(VotingStatusChannel::EARLY_VOTING)
                != VotingStatus::NOT_STARTED
        {
            self.set_status_by_channel(
                VotingStatusChannel::EARLY_VOTING,
                VotingStatus::CLOSED,
            );
        }
    }

    pub fn set_status_by_channel(
        &mut self,
        channel: VotingStatusChannel,
        new_status: VotingStatus,
    ) {
        let mut period_dates = match channel {
            VotingStatusChannel::ONLINE => {
                self.voting_status = new_status.clone();
                &mut self.voting_period_dates
            }
            VotingStatusChannel::KIOSK => {
                self.kiosk_voting_status = new_status.clone();
                &mut self.kiosk_voting_period_dates
            }
            VotingStatusChannel::EARLY_VOTING => {
                self.early_voting_status = new_status.clone();
                &mut self.early_voting_period_dates
            }
            VotingStatusChannel::TELEPHONE => {
                self.telephone_voting_status = new_status.clone();
                &mut self.telephone_voting_period_dates
            }
        };
        period_dates.update_period_dates(&new_status);
    }
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Default,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    Copy,
    EnumString,
    JsonSchema,
    IntoStaticStr,
)]
pub enum VotingStatus {
    #[default]
    NOT_STARTED,
    OPEN,
    PAUSED,
    CLOSED,
}

impl VotingStatus {
    pub fn is_not_started(&self) -> bool {
        match self {
            VotingStatus::NOT_STARTED => true,
            VotingStatus::OPEN => false,
            VotingStatus::PAUSED => false,
            VotingStatus::CLOSED => false,
        }
    }

    pub fn is_started(&self) -> bool {
        !self.is_not_started()
    }

    pub fn is_open(&self) -> bool {
        match self {
            VotingStatus::NOT_STARTED => false,
            VotingStatus::OPEN => true,
            VotingStatus::PAUSED => true,
            VotingStatus::CLOSED => false,
        }
    }

    pub fn is_paused(&self) -> bool {
        match self {
            VotingStatus::NOT_STARTED => false,
            VotingStatus::OPEN => false,
            VotingStatus::PAUSED => true,
            VotingStatus::CLOSED => false,
        }
    }

    pub fn is_closed(&self) -> bool {
        match self {
            VotingStatus::NOT_STARTED => false,
            VotingStatus::OPEN => false,
            VotingStatus::PAUSED => false,
            VotingStatus::CLOSED => true,
        }
    }

    pub fn is_closed_or_never_started(&self) -> bool {
        match self {
            VotingStatus::NOT_STARTED => true,
            VotingStatus::OPEN => false,
            VotingStatus::PAUSED => false,
            VotingStatus::CLOSED => true,
        }
    }
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
    IntoStaticStr,
)]
pub enum AllowTallyStatus {
    #[default]
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    ALLOWED,
    #[strum(serialize = "disallowed")]
    #[serde(rename = "disallowed")]
    DISALLOWED,
    #[strum(serialize = "requires-voting-period-end")]
    #[serde(rename = "requires-voting-period-end")]
    REQUIRES_VOTING_PERIOD_END,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Hash,
    Clone,
    Copy,
    EnumString,
    JsonSchema,
    IntoStaticStr,
    AsRefStr,
)]
pub enum VotingStatusChannel {
    ONLINE,
    KIOSK,
    EARLY_VOTING,
    TELEPHONE,
}

impl VotingStatusChannel {
    pub fn channel_from(
        &self,
        channels: &hasura_core::VotingChannels,
    ) -> Option<bool> {
        match self {
            &VotingStatusChannel::ONLINE => channels.online.clone(),
            &VotingStatusChannel::KIOSK => channels.kiosk.clone(),
            &VotingStatusChannel::EARLY_VOTING => channels.early_voting.clone(),
            &VotingStatusChannel::TELEPHONE => channels.telephone.clone(),
        }
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct ElectionEventStatistics {
    pub num_emails_sent: Option<i64>,
    pub num_sms_sent: Option<i64>,
}

impl Default for ElectionEventStatistics {
    fn default() -> Self {
        ElectionEventStatistics {
            num_emails_sent: Some(0),
            num_sms_sent: Some(0),
        }
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct ElectionStatistics {
    pub num_emails_sent: Option<i64>,
    pub num_sms_sent: Option<i64>,
}

impl Default for ElectionStatistics {
    fn default() -> Self {
        ElectionStatistics {
            num_emails_sent: Some(0),
            num_sms_sent: Some(0),
        }
    }
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum InitReport {
    #[default]
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    ALLOWED,
    #[strum(serialize = "disallowed")]
    #[serde(rename = "disallowed")]
    DISALLOWED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum ManualStartVotingPeriod {
    #[default]
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    ALLOWED,
    #[strum(serialize = "only-when-initialization-report-has-been-performed")]
    #[serde(rename = "only-when-initialization-report-has-been-performed")]
    ONLY_WHEN_INITIALIZATION_REPORT_HAS_BEEN_PERFORMED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum VotingPeriodEnd {
    #[default]
    #[strum(serialize = "allowed")]
    #[serde(rename = "allowed")]
    ALLOWED,
    #[strum(serialize = "disallowed")]
    #[serde(rename = "disallowed")]
    DISALLOWED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum Tally {
    #[default]
    #[strum(serialize = "always-allow")]
    #[serde(rename = "always-allow")]
    ALWAYS_ALLOW,
    #[strum(serialize = "allow-when-voting-period-ends")]
    #[serde(rename = "allow-when-voting-period-ends")]
    ONLY_WHEN_VOTING_PERIOD_ENDS,
}

#[derive(
    Serialize, Deserialize, PartialEq, Eq, JsonSchema, Debug, Clone, Default,
)]
pub struct PeriodDates {
    pub first_started_at: Option<DateTime<Utc>>,
    pub last_started_at: Option<DateTime<Utc>>,
    pub first_paused_at: Option<DateTime<Utc>>,
    pub last_paused_at: Option<DateTime<Utc>>,
    pub first_stopped_at: Option<DateTime<Utc>>,
    pub last_stopped_at: Option<DateTime<Utc>>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Debug,
    Clone,
    Default,
)]
pub struct StringifiedPeriodDates {
    pub first_started_at: Option<String>,
    pub last_started_at: Option<String>,
    pub first_paused_at: Option<String>,
    pub last_paused_at: Option<String>,
    pub first_stopped_at: Option<String>,
    pub last_stopped_at: Option<String>,
    pub scheduled_event_dates: Option<HashMap<String, ScheduledEventDates>>,
}

#[derive(
    Serialize, Deserialize, PartialEq, Eq, JsonSchema, Debug, Clone, Default,
)]
pub struct ReportDates {
    pub start_date: String,
    pub end_date: String,
    pub election_date: String,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Debug,
    Clone,
    Default,
)]
pub struct ScheduledEventDates {
    pub scheduled_at: Option<String>,
    pub stopped_at: Option<String>,
    /// The IANA zone the date was set in (`cron_config.timezone`), so
    /// screens can show it in that zone (VOTE-LIFECYCLE). Display only:
    /// skipped in Borsh so ballot-style hashes don't change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[borsh(skip)]
    pub timezone: Option<String>,
}

impl PeriodDates {
    fn update_period_dates(&mut self, new_status: &VotingStatus) {
        let (first, last) = match new_status {
            VotingStatus::NOT_STARTED => {
                // nothing to do
                return;
            }
            VotingStatus::OPEN => {
                (&mut self.first_started_at, &mut self.last_started_at)
            }
            VotingStatus::PAUSED => {
                (&mut self.first_paused_at, &mut self.last_paused_at)
            }
            VotingStatus::CLOSED => {
                (&mut self.first_stopped_at, &mut self.last_stopped_at)
            }
        };
        *last = Some(Utc::now());
        if first.is_none() {
            *first = last.clone();
        }
    }

    pub fn to_string_fields(&self) -> StringifiedPeriodDates {
        StringifiedPeriodDates {
            first_started_at: format_date_opt(&self.first_started_at),
            last_started_at: format_date_opt(&self.last_started_at),
            first_paused_at: format_date_opt(&self.first_paused_at),
            last_paused_at: format_date_opt(&self.last_paused_at),
            first_stopped_at: format_date_opt(&self.first_stopped_at),
            last_stopped_at: format_date_opt(&self.last_stopped_at),
            scheduled_event_dates: Default::default(),
        }
    }
}

// Helper method to format the date or return "-"
pub fn format_date(date: &Option<DateTime<Utc>>, default: &str) -> String {
    date.map_or(default.to_string(), |d| d.to_rfc3339())
}

pub fn format_date_opt(date: &Option<DateTime<Utc>>) -> Option<String> {
    date.map(|d| d.to_rfc3339())
}

#[derive(Serialize, Deserialize, JsonSchema, PartialEq, Eq, Debug, Clone)]
#[serde(default)]
pub struct ElectionStatus {
    pub is_published: Option<bool>,
    pub voting_status: VotingStatus,
    pub init_report: InitReport,
    pub kiosk_voting_status: VotingStatus,
    pub early_voting_status: VotingStatus,
    pub telephone_voting_status: VotingStatus,
    pub voting_period_dates: PeriodDates,
    pub kiosk_voting_period_dates: PeriodDates,
    pub early_voting_period_dates: PeriodDates,
    pub telephone_voting_period_dates: PeriodDates,
    pub allow_tally: AllowTallyStatus,
    /// The scheduled lifecycle windows of the election (VOTE-LIFECYCLE).
    /// What each window enables belongs to readiness and test voting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lifecycle_windows:
        Option<BTreeMap<LifecycleWindow, LifecycleWindowState>>,
}

/// A window the schedule opens and closes for an election.
#[allow(non_camel_case_types)]
#[derive(
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Clone,
    Copy,
    Display,
    EnumString,
)]
pub enum LifecycleWindow {
    /// Election Readiness Test.
    READINESS_TEST,
    /// Final Testing and Lockdown.
    FINAL_TESTING,
    TEST_VOTING,
}

#[allow(non_camel_case_types)]
#[derive(
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Display,
    EnumString,
)]
pub enum LifecycleWindowState {
    OPEN,
    CLOSED,
}

impl Default for ElectionStatus {
    fn default() -> Self {
        ElectionStatus {
            is_published: Some(false),
            voting_status: VotingStatus::NOT_STARTED,
            init_report: InitReport::ALLOWED,
            kiosk_voting_status: VotingStatus::NOT_STARTED,
            early_voting_status: VotingStatus::NOT_STARTED,
            telephone_voting_status: VotingStatus::NOT_STARTED,
            voting_period_dates: Default::default(),
            kiosk_voting_period_dates: Default::default(),
            early_voting_period_dates: Default::default(),
            telephone_voting_period_dates: Default::default(),
            allow_tally: Default::default(),
            lifecycle_windows: None,
        }
    }
}

impl ElectionStatus {
    pub fn status_by_channel(
        &self,
        channel: VotingStatusChannel,
    ) -> VotingStatus {
        match channel {
            VotingStatusChannel::ONLINE => self.voting_status.clone(),
            VotingStatusChannel::KIOSK => self.kiosk_voting_status.clone(),
            VotingStatusChannel::EARLY_VOTING => {
                self.early_voting_status.clone()
            }
            VotingStatusChannel::TELEPHONE => {
                self.telephone_voting_status.clone()
            }
        }
    }

    pub fn dates_by_channel(
        &self,
        channel: VotingStatusChannel,
    ) -> PeriodDates {
        match channel {
            VotingStatusChannel::ONLINE => self.voting_period_dates.clone(),
            VotingStatusChannel::KIOSK => {
                self.kiosk_voting_period_dates.clone()
            }
            VotingStatusChannel::EARLY_VOTING => {
                self.early_voting_period_dates.clone()
            }
            VotingStatusChannel::TELEPHONE => {
                self.telephone_voting_period_dates.clone()
            }
        }
    }

    /// Close EARLY_VOTING channel's status automatically if the new online
    /// status is OPEN or CLOSED
    pub fn close_early_voting_if_online_status_change(
        &mut self,
        channel: VotingStatusChannel,
        new_status: VotingStatus,
    ) {
        let should_close_early_voting = channel == VotingStatusChannel::ONLINE
            && matches!(new_status, VotingStatus::OPEN | VotingStatus::CLOSED);

        if should_close_early_voting
            && self
                .status_by_channel(VotingStatusChannel::EARLY_VOTING)
                .is_started()
        {
            self.set_status_by_channel(
                VotingStatusChannel::EARLY_VOTING,
                VotingStatus::CLOSED,
            );
        }
    }

    pub fn set_status_by_channel(
        &mut self,
        channel: VotingStatusChannel,
        new_status: VotingStatus,
    ) {
        let period_dates = match channel {
            VotingStatusChannel::ONLINE => {
                self.voting_status = new_status.clone();
                &mut self.voting_period_dates
            }
            VotingStatusChannel::KIOSK => {
                self.kiosk_voting_status = new_status.clone();
                &mut self.kiosk_voting_period_dates
            }
            VotingStatusChannel::EARLY_VOTING => {
                self.early_voting_status = new_status.clone();
                &mut self.early_voting_period_dates
            }
            VotingStatusChannel::TELEPHONE => {
                self.telephone_voting_status = new_status.clone();
                &mut self.telephone_voting_period_dates
            }
        };
        period_dates.update_period_dates(&new_status);
    }
}

/// How multi-contest ballots lay out each contest's choice slots.
#[allow(non_camel_case_types)]
#[derive(
    Debug,
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    JsonSchema,
    Copy,
    Clone,
    EnumString,
    Display,
    Default,
)]
pub enum MultiContestEncodingMode {
    /// One slot per `contest.max_votes`.
    #[strum(serialize = "legacy")]
    #[serde(rename = "legacy")]
    #[default]
    LEGACY,
    /// One slot per ordinary candidate, to allow over-voting.
    #[strum(serialize = "expanded-capacity")]
    #[serde(rename = "expanded-capacity")]
    EXPANDED_CAPACITY,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    PartialEq,
    Eq,
    Debug,
    Clone,
)]
pub struct BallotStyle {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub num_allowed_revotes: Option<i64>,
    pub description: Option<String>,
    pub public_key: Option<PublicKeyConfig>,
    pub area_id: String,
    pub area_presentation: Option<AreaPresentation>,
    pub contests: Vec<Contest>,
    pub election_event_presentation: Option<ElectionEventPresentation>,
    pub election_presentation: Option<ElectionPresentation>,
    pub election_dates: Option<StringifiedPeriodDates>,
    pub election_event_annotations: Option<HashMap<String, String>>,
    pub election_annotations: Option<HashMap<String, String>>,
    pub area_annotations: Option<AreaAnnotations>,
    /// Absent means `MultiContestEncodingMode::LEGACY`.
    pub multi_contest_encoding_mode: Option<MultiContestEncodingMode>,
    /// Absent when the event's receipts are not signed by the ballot box.
    /// Skipped by Borsh so that publishing the key leaves
    /// `ballot_style_hash` as it was.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot_box_key: Option<BallotBoxKey>,
    /// Absent unless the event's voter signing policy is `with-credential`.
    /// Skipped by Borsh, as `ballot_box_key` is.
    #[borsh(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voter_credential_issuer: Option<VoterCredentialIssuer>,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    Debug,
    Clone,
    Default,
)]
pub struct CustomUrls {
    pub login: Option<String>,
    pub enrollment: Option<String>,
    pub saml: Option<String>,
}

#[derive(
    PartialEq,
    Eq,
    Debug,
    Clone,
    Copy,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
)]
pub struct Weight(Option<u64>);

impl Default for Weight {
    fn default() -> Self {
        Self { 0: Some(1) } // default weight is 1
    }
}

impl Deref for Weight {
    type Target = Option<u64>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(
    PartialEq,
    Eq,
    Debug,
    Clone,
    Serialize,
    Deserialize,
    BorshSerialize,
    BorshDeserialize,
    Default,
)]
pub struct AreaAnnotations {
    pub weight: Option<Weight>,
    pub tally_operation: Option<TallyOperation>,
}

impl AreaAnnotations {
    pub fn get_weight(&self) -> Weight {
        self.weight.unwrap_or_default()
    }
}

impl Area {
    pub fn read_annotations(
        &self,
    ) -> Result<Option<AreaAnnotations>, Error<serde_json::Error>> {
        self.annotations
            .as_ref()
            .map(|v| {
                deserialize_value::<AreaAnnotations>(v.clone()).map_err(|e| {
                    anyhow!("failed to deserialize AreaAnnotations: error={e} raw={v}");
                    e
                })
            })
            .transpose()
    }
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum WeightedVotingPolicy {
    #[default]
    #[serde(rename = "disabled-weighted-voting")]
    DISABLED_WEIGHTED_VOTING,
    #[serde(rename = "areas-weighted-voting")]
    AREAS_WEIGHTED_VOTING,
    #[serde(rename = "voters-weighted-voting")]
    VOTERS_WEIGHTED_VOTING,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum DelegatedVotingPolicy {
    #[default]
    #[serde(rename = "disabled")]
    DISABLED,
    #[serde(rename = "enabled")]
    ENABLED,
}

/// Whether the tally converts its HTML reports to PDF once it finishes.
/// Events with many areas produce one report per area and contest, and
/// rendering each one in a browser can take longer than the tally itself.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum TallyPdfPolicy {
    #[default]
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    ENABLED,
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    DISABLED,
}

/// Reads the policy without failing the whole presentation or tally
/// configuration: a value this version doesn't know uses the default.
pub fn deserialize_lenient_tally_pdf_policy<'de, D>(
    deserializer: D,
) -> Result<Option<TallyPdfPolicy>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// Which reports the tally renders. Events with many areas produce one
/// report per area and contest, plus one per area, and rendering and
/// storing them all can take longer than the tally itself.
#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum TallyReportsPolicy {
    #[default]
    #[strum(serialize = "all")]
    #[serde(rename = "all")]
    ALL,
    /// Only the per-contest and per-election reports; no report for any
    /// area, contest within an area, or all areas together.
    #[strum(serialize = "no-area-reports")]
    #[serde(rename = "no-area-reports")]
    NO_AREA_REPORTS,
}

/// Reads the policy without failing the whole presentation: a value this
/// version doesn't know uses the default.
pub fn deserialize_lenient_tally_reports_policy<'de, D>(
    deserializer: D,
) -> Result<Option<TallyReportsPolicy>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// What extracting the ballots for a tally does with a contest area batch
/// whose decrypted votes would not stay hidden among others: one holding the
/// ballots of fewer than `MIN_WEIGHT_BATCH_ANONYMITY` voters, or one that
/// differs from the ballots another tally session already posted for the same
/// election, area and contest.
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum BatchAnonymityPolicy {
    /// Log a warning and post the batch.
    #[default]
    #[strum(serialize = "warn")]
    #[serde(rename = "warn")]
    WARN,
    /// Refuse the tally without posting the contest area's ballots to the
    /// bulletin board.
    #[strum(serialize = "refuse")]
    #[serde(rename = "refuse")]
    REFUSE,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
pub enum ConsolidatedReportPolicy {
    #[default]
    #[strum(serialize = "do-not-generate")]
    #[serde(rename = "do-not-generate")]
    DO_NOT_GENERATE,
    #[strum(serialize = "generate")]
    #[serde(rename = "generate")]
    GENERATE,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
pub enum TieBreakingPolicy {
    #[default]
    #[strum(serialize = "random")]
    #[serde(rename = "random")]
    RANDOM,
    #[strum(serialize = "external-procedure")]
    #[serde(rename = "external-procedure")]
    EXTERNAL_PROCEDURE,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Default,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    JsonSchema,
)]
/// Language detection policy.
/// Used to determine which language to use initially across all surfaces
pub enum LanguageDetectionPolicy {
    #[default]
    #[strum(serialize = "browser-detect")]
    #[serde(rename = "browser-detect")]
    /// detect user's language through their browser.
    BROWSER_DETECT,
    /// skip browser detection, use default_language_code
    #[strum(serialize = "force-default")]
    #[serde(rename = "force-default")]
    FORCE_DEFAULT,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
/// Used to determine if the user can decline to vote.
pub enum DeclineToVotePolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    /// The user cannot decline to vote.
    DISABLED,
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    /// The user can decline to vote at the election level (for all contests).
    ENABLED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    Default,
    JsonSchema,
)]
/// Used to determine if a ballot on which the voter left every contest
/// blank can be recorded and reported as a blank ballot.
pub enum BlankBallotsPolicy {
    #[default]
    #[strum(serialize = "disabled")]
    #[serde(rename = "disabled")]
    /// Ballots blank in every contest are not tracked as such.
    DISABLED,
    #[strum(serialize = "enabled")]
    #[serde(rename = "enabled")]
    /// Ballots blank in every contest are recorded and reported as blank
    /// ballots, at the election level.
    ENABLED,
}

#[allow(non_camel_case_types)]
#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Serialize,
    Deserialize,
    Debug,
    PartialEq,
    Eq,
    Clone,
    EnumString,
    EnumIter,
    Default,
    JsonSchema,
)]
/// Used to determine the screen the back button of the voting screen
/// navigates to.
///
/// The serialized values must match the `IVotingScreenBackPolicy` TypeScript
/// type exported in `wasm/wasm.rs`.
pub enum VotingScreenBackPolicy {
    #[default]
    #[strum(serialize = "election-selection-screen")]
    #[serde(rename = "election-selection-screen")]
    /// The back button navigates to the election selection screen.
    ELECTION_SELECTION_SCREEN,
    #[strum(serialize = "start-screen")]
    #[serde(rename = "start-screen")]
    /// The back button navigates to the start screen of the election.
    START_SCREEN,
}

#[cfg(test)]
mod voting_screen_back_policy_tests {
    use super::*;

    #[test]
    fn test_default_is_election_selection_screen() {
        assert_eq!(
            VotingScreenBackPolicy::default(),
            VotingScreenBackPolicy::ELECTION_SELECTION_SCREEN
        );
    }

    // Pins the serialized values: they must match the
    // `IVotingScreenBackPolicy` TypeScript type exported in `wasm/wasm.rs`
    #[test]
    fn test_serialized_values() {
        assert_eq!(
            serde_json::to_string(
                &VotingScreenBackPolicy::ELECTION_SELECTION_SCREEN
            )
            .unwrap(),
            "\"election-selection-screen\""
        );
        assert_eq!(
            serde_json::to_string(&VotingScreenBackPolicy::START_SCREEN)
                .unwrap(),
            "\"start-screen\""
        );
    }

    // Election presentations created before this policy existed must
    // deserialize without the field
    #[test]
    fn test_presentation_without_field_is_backwards_compatible() {
        let presentation: ElectionPresentation =
            serde_json::from_str("{}").unwrap();
        assert_eq!(presentation.voting_screen_back_policy, None);
    }
}

#[cfg(test)]
mod acclaimed_candidate_tests {
    use super::*;

    fn candidate(
        configure: impl FnOnce(&mut CandidatePresentation),
    ) -> Candidate {
        let mut presentation = CandidatePresentation::new();
        configure(&mut presentation);
        Candidate {
            presentation: Some(presentation),
            ..Candidate::default()
        }
    }

    #[test]
    fn eligibility_excludes_only_non_candidate_configuration_entries() {
        assert!(candidate(|_| {}).is_acclamation_eligible());
        assert!(!candidate(|presentation| {
            presentation.is_explicit_blank = Some(true);
        })
        .is_acclamation_eligible());
        assert!(!candidate(|presentation| {
            presentation.is_explicit_invalid = Some(true);
        })
        .is_acclamation_eligible());
        assert!(!candidate(|presentation| {
            presentation.is_disabled = Some(true);
        })
        .is_acclamation_eligible());
        assert!(!candidate(|presentation| {
            presentation.is_write_in = Some(true);
        })
        .is_acclamation_eligible());
    }

    #[test]
    fn category_lists_remain_eligible_candidates() {
        assert!(candidate(|presentation| {
            presentation.is_category_list = Some(true);
        })
        .is_acclamation_eligible());
    }
}

#[cfg(test)]
mod presentation_borsh_compat_tests {
    use super::*;

    /// `ballot_style_hash` is part of what the voter's key signs, so a
    /// field that changes `Contest`'s Borsh bytes would invalidate the
    /// signature of every ballot cast before it was added.
    #[test]
    fn acclaimed_flag_does_not_change_contest_borsh_bytes() {
        let contest = Contest::default();
        let contest_bytes = borsh::to_vec(&contest).unwrap();

        for is_acclaimed in [None, Some(false), Some(true)] {
            let contest_with_flag = Contest {
                is_acclaimed,
                ..contest.clone()
            };
            assert_eq!(
                borsh::to_vec(&contest_with_flag).unwrap(),
                contest_bytes,
                "is_acclaimed = {is_acclaimed:?} changed the Borsh bytes"
            );
        }
    }

    #[test]
    fn voter_accessibility_settings_policy_is_optional_and_strict() {
        let parse = |presentation: serde_json::Value| {
            serde_json::from_value::<ElectionEventPresentation>(presentation)
        };
        let legacy = parse(serde_json::json!({})).unwrap();
        assert_eq!(legacy.voter_accessibility_settings_policy, None);
        assert_eq!(
            legacy
                .voter_accessibility_settings_policy
                .unwrap_or_default(),
            VoterAccessibilitySettingsPolicy::Disabled
        );

        let enabled = parse(serde_json::json!({
            "voter_accessibility_settings_policy": "enabled"
        }))
        .unwrap();
        assert_eq!(
            enabled.voter_accessibility_settings_policy,
            Some(VoterAccessibilitySettingsPolicy::Enabled)
        );
        assert_eq!(
            serde_json::to_value(&enabled).unwrap()
                ["voter_accessibility_settings_policy"],
            "enabled"
        );

        assert!(parse(serde_json::json!({
            "voter_accessibility_settings_policy": "sometimes"
        }))
        .is_err());
    }

    #[test]
    fn audio_instructions_policy_is_optional_and_strict() {
        let parse = |presentation: serde_json::Value| {
            serde_json::from_value::<ElectionEventPresentation>(presentation)
        };
        let legacy = parse(serde_json::json!({})).unwrap();
        assert_eq!(legacy.audio_instructions_policy, None);
        assert_eq!(
            legacy.audio_instructions_policy.unwrap_or_default(),
            AudioInstructionsPolicy::Disabled
        );

        let configured = parse(serde_json::json!({
            "audio_instructions_policy": "recorded-or-synthesized"
        }))
        .unwrap();
        assert_eq!(
            configured.audio_instructions_policy,
            Some(AudioInstructionsPolicy::RecordedOrSynthesized)
        );
        assert_eq!(
            serde_json::to_value(&configured).unwrap()
                ["audio_instructions_policy"],
            "recorded-or-synthesized"
        );

        assert!(parse(serde_json::json!({
            "audio_instructions_policy": "autoplay"
        }))
        .is_err());
    }

    #[test]
    fn screen_capture_policy_is_optional_and_strict() {
        let parse = |presentation: serde_json::Value| {
            serde_json::from_value::<ElectionEventPresentation>(presentation)
        };
        let legacy = parse(serde_json::json!({})).unwrap();
        assert_eq!(legacy.screen_capture_policy, None);
        assert_eq!(
            legacy.screen_capture_policy(),
            ScreenCapturePolicy::Disabled
        );
        assert!(serde_json::to_value(&legacy)
            .unwrap()
            .get("screen_capture_policy")
            .is_none());

        for (text, policy) in [
            ("disabled", ScreenCapturePolicy::Disabled),
            ("warn", ScreenCapturePolicy::Warn),
            ("warn-and-mask", ScreenCapturePolicy::WarnAndMask),
        ] {
            let configured =
                parse(serde_json::json!({ "screen_capture_policy": text }))
                    .unwrap();
            assert_eq!(configured.screen_capture_policy(), policy);
            assert_eq!(
                serde_json::to_value(&configured).unwrap()
                    ["screen_capture_policy"],
                text
            );
            assert_eq!(policy.to_string(), text);
            assert_eq!(text.parse::<ScreenCapturePolicy>().unwrap(), policy);
        }

        for text in ["mask", "WARN", "", "true"] {
            assert!(
                parse(serde_json::json!({ "screen_capture_policy": text }))
                    .is_err(),
                "{text}"
            );
        }
        assert!(parse(serde_json::json!({ "screen_capture_policy": true }))
            .is_err());
    }

    #[test]
    fn batch_anonymity_policy_round_trips_through_borsh() {
        for policy in [BatchAnonymityPolicy::WARN, BatchAnonymityPolicy::REFUSE]
        {
            let bytes = borsh::to_vec(&policy).unwrap();
            assert_eq!(
                borsh::from_slice::<BatchAnonymityPolicy>(&bytes).unwrap(),
                policy
            );
        }
        assert!(borsh::from_slice::<BatchAnonymityPolicy>(&[2]).is_err());
    }

    #[test]
    fn json_only_results_fields_do_not_change_borsh_bytes() {
        let event_presentation = ElectionEventPresentation::default();
        let event_bytes = borsh::to_vec(&event_presentation).unwrap();
        let event_with_results = ElectionEventPresentation {
            results_website: Some("enabled".to_string()),
            ..event_presentation.clone()
        };
        assert_eq!(borsh::to_vec(&event_with_results).unwrap(), event_bytes);
        let event_with_batch_policy = ElectionEventPresentation {
            batch_anonymity_policy: Some(BatchAnonymityPolicy::REFUSE),
            ..event_presentation
        };
        assert_eq!(
            borsh::to_vec(&event_with_batch_policy).unwrap(),
            event_bytes
        );

        let event_with_accessibility = ElectionEventPresentation {
            voter_accessibility_settings_policy: Some(
                VoterAccessibilitySettingsPolicy::Enabled,
            ),
            ..ElectionEventPresentation::default()
        };
        assert_eq!(
            borsh::to_vec(&event_with_accessibility).unwrap(),
            event_bytes
        );

        let event_with_audio = ElectionEventPresentation {
            audio_instructions_policy: Some(
                AudioInstructionsPolicy::RecordedOrSynthesized,
            ),
            ..ElectionEventPresentation::default()
        };
        assert_eq!(borsh::to_vec(&event_with_audio).unwrap(), event_bytes);

        let event_with_screen_capture = ElectionEventPresentation {
            screen_capture_policy: Some(ScreenCapturePolicy::WarnAndMask),
            ..ElectionEventPresentation::default()
        };
        assert_eq!(
            borsh::to_vec(&event_with_screen_capture).unwrap(),
            event_bytes
        );

        let election_presentation = ElectionPresentation::default();
        let election_bytes = borsh::to_vec(&election_presentation).unwrap();
        let election_with_css = ElectionPresentation {
            css: Some(".results { color: red; }".to_string()),
            ..election_presentation
        };
        assert_eq!(borsh::to_vec(&election_with_css).unwrap(), election_bytes);
    }

    #[test]
    fn ballot_tracker_policy_does_not_change_borsh_bytes() {
        let event_bytes =
            borsh::to_vec(&ElectionEventPresentation::default()).unwrap();
        let event_with_policy = ElectionEventPresentation {
            ballot_tracker_policy: Some(BallotTrackerPolicy::ALLOW_LEGACY),
            ..ElectionEventPresentation::default()
        };
        assert_eq!(borsh::to_vec(&event_with_policy).unwrap(), event_bytes);
    }
}

#[cfg(test)]
mod tally_pdf_policy_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_presentation_reads_its_tally_pdf_policy() {
        for (code, policy) in [
            ("enabled", TallyPdfPolicy::ENABLED),
            ("disabled", TallyPdfPolicy::DISABLED),
        ] {
            let presentation: ElectionEventPresentation =
                serde_json::from_value(json!({ "tally_pdf_policy": code }))
                    .unwrap();
            assert_eq!(presentation.tally_pdf_policy, Some(policy));
        }
    }

    #[test]
    fn an_older_or_unknown_tally_pdf_policy_reads_as_none() {
        for presentation in [
            json!({"logo_url": null}),
            json!({"tally_pdf_policy": null}),
            json!({"tally_pdf_policy": "a-newer-policy"}),
        ] {
            let presentation: ElectionEventPresentation =
                serde_json::from_value(presentation).unwrap();
            assert_eq!(presentation.tally_pdf_policy, None);
        }
    }

    #[test]
    fn pdfs_are_converted_by_default() {
        assert_eq!(TallyPdfPolicy::default(), TallyPdfPolicy::ENABLED);
    }

    #[test]
    fn the_policy_does_not_change_the_signed_presentation_bytes() {
        let without = ElectionEventPresentation::default();
        let with = ElectionEventPresentation {
            tally_pdf_policy: Some(TallyPdfPolicy::DISABLED),
            ..Default::default()
        };
        assert_eq!(
            borsh::to_vec(&without).unwrap(),
            borsh::to_vec(&with).unwrap()
        );
    }
}

#[cfg(test)]
mod tally_reports_policy_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_presentation_reads_its_tally_reports_policy() {
        for (code, policy) in [
            ("all", TallyReportsPolicy::ALL),
            ("no-area-reports", TallyReportsPolicy::NO_AREA_REPORTS),
        ] {
            let presentation: ElectionEventPresentation =
                serde_json::from_value(json!({ "tally_reports_policy": code }))
                    .unwrap();
            assert_eq!(presentation.tally_reports_policy, Some(policy));
        }
    }

    #[test]
    fn an_older_or_unknown_tally_reports_policy_reads_as_none() {
        for presentation in [
            json!({"logo_url": null}),
            json!({"tally_reports_policy": null}),
            json!({"tally_reports_policy": "a-newer-policy"}),
            json!({"tally_reports_policy": 1}),
        ] {
            let presentation: ElectionEventPresentation =
                serde_json::from_value(presentation).unwrap();
            assert_eq!(presentation.tally_reports_policy, None);
        }
    }

    #[test]
    fn all_reports_are_rendered_by_default() {
        assert_eq!(TallyReportsPolicy::default(), TallyReportsPolicy::ALL);
    }

    #[test]
    fn the_policy_reads_from_its_code() {
        assert_eq!(
            "no-area-reports".parse::<TallyReportsPolicy>().unwrap(),
            TallyReportsPolicy::NO_AREA_REPORTS
        );
        assert_eq!(TallyReportsPolicy::ALL.to_string(), "all");
        assert!("none".parse::<TallyReportsPolicy>().is_err());
    }

    #[test]
    fn the_policy_does_not_change_the_signed_presentation_bytes() {
        let without = ElectionEventPresentation::default();
        let with = ElectionEventPresentation {
            tally_reports_policy: Some(TallyReportsPolicy::NO_AREA_REPORTS),
            ..Default::default()
        };
        assert_eq!(
            borsh::to_vec(&without).unwrap(),
            borsh::to_vec(&with).unwrap()
        );
    }
}

#[cfg(test)]
mod support_materials_policy_tests {
    use super::*;

    #[test]
    fn test_default_is_off() {
        assert_eq!(
            SupportMaterialsPolicy::default(),
            SupportMaterialsPolicy::Off
        );
    }

    // Pins the serialized values: admin-portal and voting-portal hand-mirror
    // this enum in TypeScript and must stay in sync with these strings.
    #[test]
    fn test_serialized_values() {
        assert_eq!(
            serde_json::to_string(&SupportMaterialsPolicy::Off).unwrap(),
            "\"off\""
        );
        assert_eq!(
            serde_json::to_string(&SupportMaterialsPolicy::Optional).unwrap(),
            "\"optional\""
        );
        assert_eq!(
            serde_json::to_string(&SupportMaterialsPolicy::MandatoryForVoting)
                .unwrap(),
            "\"mandatory_for_voting\""
        );
    }

    #[test]
    fn test_materials_without_policy_defaults_to_off() {
        let materials: ElectionEventMaterials =
            serde_json::from_str("{}").unwrap();
        assert_eq!(materials.policy, None);
        assert_eq!(materials.effective_policy(), SupportMaterialsPolicy::Off);
    }

    #[test]
    fn test_effective_policy_returns_explicit_policy() {
        let materials = ElectionEventMaterials {
            policy: Some(SupportMaterialsPolicy::MandatoryForVoting),
        };
        assert_eq!(
            materials.effective_policy(),
            SupportMaterialsPolicy::MandatoryForVoting
        );
    }
}

#[cfg(test)]
mod ballot_box_seal_record_policy_tests {
    use super::*;

    #[test]
    fn the_default_is_restricted() {
        assert_eq!(
            BallotBoxSealRecordPolicy::default(),
            BallotBoxSealRecordPolicy::RESTRICTED
        );
    }

    #[test]
    fn the_policy_round_trips_through_its_names() {
        for (policy, name) in [
            (BallotBoxSealRecordPolicy::RESTRICTED, "restricted"),
            (BallotBoxSealRecordPolicy::PUBLIC, "public"),
        ] {
            assert_eq!(
                serde_json::to_value(policy).unwrap(),
                serde_json::json!(name)
            );
            assert_eq!(
                serde_json::from_value::<BallotBoxSealRecordPolicy>(
                    serde_json::json!(name)
                )
                .unwrap(),
                policy
            );
            assert_eq!(policy.to_string(), name);
            assert_eq!(
                name.parse::<BallotBoxSealRecordPolicy>().unwrap(),
                policy
            );
        }
        assert!(serde_json::from_value::<BallotBoxSealRecordPolicy>(
            serde_json::json!("PUBLIC")
        )
        .is_err());
    }

    fn presentation(json: serde_json::Value) -> ElectionEventPresentation {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn the_accessor_is_public_only_when_set_to_public() {
        let missing = presentation(serde_json::json!({}));
        assert_eq!(missing.ballot_box_seal_record_policy, None);
        assert_eq!(
            missing.ballot_box_seal_record_policy(),
            BallotBoxSealRecordPolicy::RESTRICTED
        );
        let null = presentation(
            serde_json::json!({"ballot_box_seal_record_policy": null}),
        );
        assert_eq!(
            null.ballot_box_seal_record_policy(),
            BallotBoxSealRecordPolicy::RESTRICTED
        );
        let restricted = presentation(
            serde_json::json!({"ballot_box_seal_record_policy": "restricted"}),
        );
        assert_eq!(
            restricted.ballot_box_seal_record_policy(),
            BallotBoxSealRecordPolicy::RESTRICTED
        );
        let public = presentation(
            serde_json::json!({"ballot_box_seal_record_policy": "public"}),
        );
        assert_eq!(
            public.ballot_box_seal_record_policy(),
            BallotBoxSealRecordPolicy::PUBLIC
        );
    }

    #[test]
    fn a_presentation_without_the_field_still_deserializes() {
        let legacy = presentation(serde_json::json!({
            "ballot_box_seal_policy": "seal-at-close",
            "skip_election_list": true
        }));
        assert_eq!(legacy.ballot_box_seal_record_policy, None);
        // Borsh skips the field, so ballot-style hashes don't change.
        let public = ElectionEventPresentation {
            ballot_box_seal_record_policy: Some(
                BallotBoxSealRecordPolicy::PUBLIC,
            ),
            ..legacy.clone()
        };
        assert_eq!(
            borsh::to_vec(&public).unwrap(),
            borsh::to_vec(&legacy).unwrap()
        );
    }
}

#[cfg(test)]
mod ballot_box_seal_policy_tests {
    use super::*;

    #[test]
    fn the_default_is_seal_at_close() {
        assert_eq!(
            BallotBoxSealPolicy::default(),
            BallotBoxSealPolicy::SEAL_AT_CLOSE
        );
    }

    #[test]
    fn the_policy_round_trips_through_its_names() {
        for (policy, name) in [
            (BallotBoxSealPolicy::DO_NOT_SEAL, "do-not-seal"),
            (BallotBoxSealPolicy::SEAL_AT_CLOSE, "seal-at-close"),
        ] {
            assert_eq!(
                serde_json::to_value(policy).unwrap(),
                serde_json::json!(name)
            );
            assert_eq!(
                serde_json::from_value::<BallotBoxSealPolicy>(
                    serde_json::json!(name)
                )
                .unwrap(),
                policy
            );
            assert_eq!(policy.to_string(), name);
            assert_eq!(name.parse::<BallotBoxSealPolicy>().unwrap(), policy);
        }
        assert!(serde_json::from_value::<BallotBoxSealPolicy>(
            serde_json::json!("SEAL_AT_CLOSE")
        )
        .is_err());
    }

    fn presentation(json: serde_json::Value) -> ElectionEventPresentation {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn the_accessor_seals_unless_set_to_do_not_seal() {
        let missing = presentation(serde_json::json!({}));
        assert_eq!(missing.ballot_box_seal_policy, None);
        assert_eq!(
            missing.ballot_box_seal_policy(),
            BallotBoxSealPolicy::SEAL_AT_CLOSE
        );
        let null =
            presentation(serde_json::json!({"ballot_box_seal_policy": null}));
        assert_eq!(
            null.ballot_box_seal_policy(),
            BallotBoxSealPolicy::SEAL_AT_CLOSE
        );
        let off = presentation(
            serde_json::json!({"ballot_box_seal_policy": "do-not-seal"}),
        );
        assert_eq!(
            off.ballot_box_seal_policy(),
            BallotBoxSealPolicy::DO_NOT_SEAL
        );
        let on = presentation(
            serde_json::json!({"ballot_box_seal_policy": "seal-at-close"}),
        );
        assert_eq!(
            on.ballot_box_seal_policy(),
            BallotBoxSealPolicy::SEAL_AT_CLOSE
        );
    }

    #[test]
    fn a_presentation_without_the_field_still_deserializes() {
        let legacy = presentation(serde_json::json!({
            "locked_down": "not-locked-down",
            "skip_election_list": true
        }));
        assert_eq!(legacy.ballot_box_seal_policy, None);
        assert_eq!(legacy.locked_down, Some(LockedDown::NOT_LOCKED_DOWN));
        // Borsh skips the field, so ballot-style hashes don't change.
        let sealed = ElectionEventPresentation {
            ballot_box_seal_policy: Some(BallotBoxSealPolicy::SEAL_AT_CLOSE),
            ..legacy.clone()
        };
        assert_eq!(
            borsh::to_vec(&sealed).unwrap(),
            borsh::to_vec(&legacy).unwrap()
        );
    }
}

#[cfg(test)]
mod candidates_layout_tests {
    use super::*;

    #[test]
    fn the_default_is_the_list() {
        assert_eq!(CandidatesLayout::default(), CandidatesLayout::List);
    }

    #[test]
    fn the_layout_round_trips_through_its_names() {
        for (layout, name) in [
            (CandidatesLayout::List, "list"),
            (CandidatesLayout::PaperGrid, "paper-grid"),
        ] {
            assert_eq!(
                serde_json::to_value(layout).unwrap(),
                serde_json::json!(name)
            );
            assert_eq!(
                serde_json::from_value::<CandidatesLayout>(serde_json::json!(
                    name
                ))
                .unwrap(),
                layout
            );
            assert_eq!(layout.to_string(), name);
            assert_eq!(name.parse::<CandidatesLayout>().unwrap(), layout);
        }
    }

    #[test]
    fn an_unknown_layout_is_rejected() {
        assert!(
            serde_json::from_value::<CandidatesLayout>(serde_json::json!(
                "grid"
            ))
            .is_err()
        );
        assert!("grid".parse::<CandidatesLayout>().is_err());
    }

    #[test]
    fn a_presentation_without_the_field_has_no_layout() {
        let presentation: ContestPresentation =
            serde_json::from_value(serde_json::json!({"columns": 2})).unwrap();
        assert_eq!(presentation.candidates_layout, None);
        assert_eq!(ContestPresentation::new().candidates_layout, None);
    }

    #[test]
    fn an_absent_layout_is_not_written() {
        let value =
            serde_json::to_value(ContestPresentation::default()).unwrap();
        assert!(value.get("candidates_layout").is_none());
    }

    #[test]
    fn a_presentation_reads_and_writes_the_paper_grid() {
        let presentation: ContestPresentation =
            serde_json::from_value(serde_json::json!({
                "candidates_layout": "paper-grid"
            }))
            .unwrap();
        assert_eq!(
            presentation.candidates_layout,
            Some(CandidatesLayout::PaperGrid)
        );
        assert_eq!(
            serde_json::to_value(&presentation).unwrap()["candidates_layout"],
            serde_json::json!("paper-grid")
        );
    }

    #[test]
    fn the_layout_does_not_change_the_ballot_style_bytes() {
        let legacy = ContestPresentation::default();
        let paper = ContestPresentation {
            candidates_layout: Some(CandidatesLayout::PaperGrid),
            ..ContestPresentation::default()
        };
        assert_eq!(
            borsh::to_vec(&paper).unwrap(),
            borsh::to_vec(&legacy).unwrap()
        );
    }
}

#[cfg(test)]
mod electoral_log_signer_policy_tests {
    use super::*;

    #[test]
    fn events_without_the_setting_keep_software_keys() {
        let presentation: ElectionEventPresentation =
            serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(presentation.electoral_log_signer_policy, None);
        assert_eq!(
            presentation.electoral_log_signer_policy.unwrap_or_default(),
            ElectoralLogSignerPolicy::SOFTWARE
        );
    }

    #[test]
    fn the_setting_does_not_change_borsh_bytes_or_unset_json() {
        let without =
            borsh::to_vec(&ElectionEventPresentation::default()).unwrap();
        let with = ElectionEventPresentation {
            electoral_log_signer_policy: Some(
                ElectoralLogSignerPolicy::EXTERNAL,
            ),
            ..ElectionEventPresentation::default()
        };
        assert_eq!(
            borsh::to_vec(&with).unwrap(),
            without,
            "ballot_style_hash must not change"
        );
        let json =
            serde_json::to_value(ElectionEventPresentation::default()).unwrap();
        assert!(json.get("electoral_log_signer_policy").is_none());
    }

    #[test]
    fn a_borsh_round_trip_drops_the_setting_so_it_is_read_from_json_only() {
        // The consequence of the Borsh skip: a presentation decoded from a
        // ballot style always reads as unset (software). Windmill reads the
        // setting from the event's stored JSON only.
        let with = ElectionEventPresentation {
            electoral_log_signer_policy: Some(
                ElectoralLogSignerPolicy::EXTERNAL,
            ),
            ..ElectionEventPresentation::default()
        };
        let decoded: ElectionEventPresentation =
            borsh::from_slice(&borsh::to_vec(&with).unwrap()).unwrap();
        assert_eq!(decoded.electoral_log_signer_policy, None);
    }

    #[test]
    fn the_setting_reads_and_writes_its_names_and_refuses_others() {
        let presentation: ElectionEventPresentation = serde_json::from_value(
            serde_json::json!({"electoral_log_signer_policy": "external"}),
        )
        .unwrap();
        assert_eq!(
            presentation.electoral_log_signer_policy,
            Some(ElectoralLogSignerPolicy::EXTERNAL)
        );
        let written = serde_json::to_value(&presentation).unwrap();
        assert_eq!(written["electoral_log_signer_policy"], "external");
        assert_eq!(
            "software".parse::<ElectoralLogSignerPolicy>().unwrap(),
            ElectoralLogSignerPolicy::SOFTWARE
        );
        assert!(serde_json::from_value::<ElectionEventPresentation>(
            serde_json::json!({"electoral_log_signer_policy": "other"})
        )
        .is_err());
    }
}
