// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The HSM service's wire for trustee keys: a trustee's runner has its keys
//! sealed to the HSM, and has them opened for a custody check or a tally with
//! the authorization of one of the trustee's members.
//!
//! The types copy the service's own. Requests refuse fields they don't name,
//! as the service does, and [`SealedTrusteeKeys::check`] and
//! [`is_sealable_name`] apply the service's rules before a request is sent.
//!
//! Each action makes one open call. An answer lost on the way may already
//! have used the member's token, so a failed open is reported, not repeated.

use std::fmt;

use anyhow::{anyhow, ensure, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use strum_macros::{Display, EnumIter, EnumString};
use zeroize::{Zeroize, Zeroizing};

/// The format a sealed trustee keys file declares.
pub const SEALED_TRUSTEE_KEYS_FORMAT: &str = "sequent-trustee-keys-v1";
/// The HSM service's path that seals a trustee's keys.
pub const TRUSTEE_KEYS_SEAL_PATH: &str = "/v1/trustee-keys/seal";
/// The HSM service's path that opens sealed trustee keys.
pub const TRUSTEE_KEYS_OPEN_PATH: &str = "/v1/trustee-keys/open";
/// The prefix of the key id a trustee's keys are sealed under:
/// `trustee-keys/<tenant>/<trustee>`.
pub const TRUSTEE_KEYS_KEY_PREFIX: &str = "trustee-keys/";
/// The longest tenant id or trustee name the service seals for, in bytes.
pub const MAX_SEALABLE_NAME_BYTES: usize = 64;
/// The most bytes a sealed file's `sealed` decodes to.
pub const MAX_SEALED_BYTES: usize = 2048;
/// The most bytes of keys the service seals: it seals 1 to this many.
pub const MAX_TRUSTEE_KEYS_BYTES: usize = 1024;

/// The longest election event, keys ceremony or tally session id the service
/// takes, in bytes.
const MAX_ID_BYTES: usize = 128;
/// The longest base64 text of [`MAX_SEALED_BYTES`], so that a longer text is
/// refused before it is decoded.
const MAX_SEALED_BASE64_BYTES: usize = MAX_SEALED_BYTES.div_ceil(3) * 4;

const REDACTED: &str = "<redacted>";

/// A request to seal a trustee's keys, sent to [`TRUSTEE_KEYS_SEAL_PATH`].
/// The service answers with a [`SealedTrusteeKeys`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrusteeKeysSeal {
    pub election_event_id: String,
    pub keys_ceremony_id: String,
    /// The keys to seal, base64 encoded. Overwritten when the request is
    /// dropped.
    pub keys: String,
}

impl fmt::Debug for TrusteeKeysSeal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TrusteeKeysSeal")
            .field("election_event_id", &self.election_event_id)
            .field("keys_ceremony_id", &self.keys_ceremony_id)
            .field("keys", &REDACTED)
            .finish()
    }
}

impl Drop for TrusteeKeysSeal {
    fn drop(&mut self) {
        self.keys.zeroize();
    }
}

impl TrusteeKeysSeal {
    /// The request that seals `keys` for a keys ceremony of an election
    /// event.
    pub fn new(
        election_event_id: String,
        keys_ceremony_id: String,
        keys: &[u8],
    ) -> TrusteeKeysSeal {
        TrusteeKeysSeal {
            election_event_id,
            keys_ceremony_id,
            keys: STANDARD.encode(keys),
        }
    }
}

/// A trustee's keys sealed to the HSM, as the service answers a seal. The
/// platform keeps this file, and a member of the trustee uploads it to have
/// the keys opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedTrusteeKeys {
    /// [`SEALED_TRUSTEE_KEYS_FORMAT`].
    pub format: String,
    pub tenant_id: String,
    pub election_event_id: String,
    /// The trustee's name.
    pub trustee: String,
    pub keys_ceremony_id: String,
    /// `trustee-keys/<tenant>/<trustee>`.
    pub key_id: String,
    /// The version of the key, from 1.
    pub key_version: u32,
    /// When the keys were sealed, as the service wrote it.
    pub sealed_at: String,
    /// The sealed keys, base64 encoded.
    pub sealed: String,
}

/// What a member has a trustee's keys opened for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TrusteeKeysPurpose {
    /// A custody check of the keys ceremony. Braced rather than a unit
    /// variant, so that a check naming a tally session is refused, as the
    /// service refuses it.
    Check {},
    /// A tally with the keys ceremony's key.
    Tally { tally_session_id: String },
}

/// A member's authorization to open a trustee's keys: the member's step-up
/// token and what it is for. The service checks the token itself.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberAuthorization {
    /// The member's bearer token, as the platform received it.
    pub token: String,
    /// The member who authorizes the open.
    pub member: String,
    pub election_event_id: String,
    pub keys_ceremony_id: String,
    pub purpose: TrusteeKeysPurpose,
}

impl fmt::Debug for MemberAuthorization {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemberAuthorization")
            .field("token", &REDACTED)
            .field("member", &self.member)
            .field("election_event_id", &self.election_event_id)
            .field("keys_ceremony_id", &self.keys_ceremony_id)
            .field("purpose", &self.purpose)
            .finish()
    }
}

/// A request to open sealed trustee keys, sent to [`TRUSTEE_KEYS_OPEN_PATH`]
/// once per action. The service answers with [`OpenedTrusteeKeys`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrusteeKeysOpen {
    pub file: SealedTrusteeKeys,
    pub authorization: MemberAuthorization,
}

/// The service's answer to an open. Fields this copy doesn't know are
/// ignored.
#[derive(Serialize, Deserialize)]
pub struct OpenedTrusteeKeys {
    /// The opened keys, base64 encoded. Overwritten when the answer is
    /// dropped.
    pub keys: String,
}

impl fmt::Debug for OpenedTrusteeKeys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenedTrusteeKeys")
            .field("keys", &REDACTED)
            .finish()
    }
}

impl Drop for OpenedTrusteeKeys {
    fn drop(&mut self) {
        self.keys.zeroize();
    }
}

impl OpenedTrusteeKeys {
    /// The opened keys, decoded into a buffer that is overwritten when it is
    /// dropped. Keys that are not base64, or longer than
    /// [`MAX_TRUSTEE_KEYS_BYTES`], are refused without being quoted.
    pub fn decode(&self) -> Result<Zeroizing<Vec<u8>>> {
        ensure!(
            self.keys.len() <= MAX_TRUSTEE_KEYS_BYTES.div_ceil(3) * 4,
            "the opened keys are too long"
        );
        // Room for the whole decoding, so the buffer is never moved.
        let mut keys =
            Zeroizing::new(Vec::with_capacity(self.keys.len() / 4 * 3 + 3));
        STANDARD
            .decode_vec(&self.keys, &mut *keys)
            .map_err(|_| anyhow!("the opened keys are not base64"))?;
        ensure!(
            keys.len() <= MAX_TRUSTEE_KEYS_BYTES,
            "the opened keys are too long"
        );
        Ok(keys)
    }
}

/// The codes of the service's error answers.
#[derive(
    Display,
    EnumString,
    EnumIter,
    Serialize,
    Deserialize,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum TrusteeKeysErrorCode {
    Forbidden,
    NotFound,
    BadRequest,
    Conflict,
    StepUp,
    Device,
    DeviceError,
    Credentials,
    Audit,
    Startup,
    CallerUnknown,
}

impl TrusteeKeysErrorCode {
    /// The HTTP status the service answers with this code.
    pub fn http_status(self) -> u16 {
        match self {
            TrusteeKeysErrorCode::Forbidden => 403,
            TrusteeKeysErrorCode::NotFound => 404,
            TrusteeKeysErrorCode::BadRequest => 400,
            TrusteeKeysErrorCode::Conflict => 409,
            TrusteeKeysErrorCode::StepUp => 401,
            TrusteeKeysErrorCode::Device => 503,
            TrusteeKeysErrorCode::DeviceError => 500,
            TrusteeKeysErrorCode::Credentials => 500,
            TrusteeKeysErrorCode::Audit => 503,
            TrusteeKeysErrorCode::Startup => 503,
            TrusteeKeysErrorCode::CallerUnknown => 503,
        }
    }
}

/// An error answer of the service. Its `code` may be missing, or one this
/// copy doesn't know; the answer reads either way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl ErrorBody {
    /// The answer's code, if it is one this copy knows.
    pub fn known_code(&self) -> Option<TrusteeKeysErrorCode> {
        self.code.as_deref()?.parse().ok()
    }
}

/// The tenant, election event, trustee and keys ceremony a sealed file must
/// be for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SealedKeysFor<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    pub trustee: &'a str,
    pub keys_ceremony_id: &'a str,
}

/// Why a sealed file is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealedKeysRefusal {
    /// It is not in [`SEALED_TRUSTEE_KEYS_FORMAT`].
    Format,
    /// Its tenant is another, or not a name the service seals for.
    Tenant,
    /// Its election event is another, or not an id the service takes.
    ElectionEvent,
    /// Its trustee is another, or not a name the service seals for.
    Trustee,
    /// Its keys ceremony is another, or not an id the service takes.
    KeysCeremony,
    /// Its key id is not `trustee-keys/<tenant>/<trustee>`.
    KeyId,
    /// Its key version is 0.
    KeyVersion,
    /// Its sealed keys are not base64.
    NotBase64,
    /// Its sealed keys decode to more than [`MAX_SEALED_BYTES`].
    TooLarge,
}

impl fmt::Display for SealedKeysRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            SealedKeysRefusal::Format => {
                "the file is not a sealed trustee keys file"
            }
            SealedKeysRefusal::Tenant => "the file is not for this tenant",
            SealedKeysRefusal::ElectionEvent => {
                "the file is not for this election event"
            }
            SealedKeysRefusal::Trustee => "the file is not for this trustee",
            SealedKeysRefusal::KeysCeremony => {
                "the file is not for this keys ceremony"
            }
            SealedKeysRefusal::KeyId => "the file names another key",
            SealedKeysRefusal::KeyVersion => "the file names no key version",
            SealedKeysRefusal::NotBase64 => {
                "the file's sealed keys are not base64"
            }
            SealedKeysRefusal::TooLarge => {
                "the file's sealed keys are too large"
            }
        })
    }
}

impl std::error::Error for SealedKeysRefusal {}

impl SealedTrusteeKeys {
    /// Whether the service would open this file for `expected`: it is in
    /// [`SEALED_TRUSTEE_KEYS_FORMAT`], for exactly that tenant, election
    /// event, trustee and keys ceremony, under the trustee's key id at a
    /// version from 1, and its sealed keys are base64 of at most
    /// [`MAX_SEALED_BYTES`]. The first rule the file breaks is the refusal.
    pub fn check(
        &self,
        expected: &SealedKeysFor<'_>,
    ) -> Result<(), SealedKeysRefusal> {
        if self.format != SEALED_TRUSTEE_KEYS_FORMAT {
            return Err(SealedKeysRefusal::Format);
        }
        if self.tenant_id != expected.tenant_id
            || !is_sealable_name(&self.tenant_id)
        {
            return Err(SealedKeysRefusal::Tenant);
        }
        if self.election_event_id != expected.election_event_id
            || !is_sealable_id(&self.election_event_id)
        {
            return Err(SealedKeysRefusal::ElectionEvent);
        }
        if self.trustee != expected.trustee || !is_sealable_name(&self.trustee)
        {
            return Err(SealedKeysRefusal::Trustee);
        }
        if self.keys_ceremony_id != expected.keys_ceremony_id
            || !is_sealable_id(&self.keys_ceremony_id)
        {
            return Err(SealedKeysRefusal::KeysCeremony);
        }
        let key_id = trustee_keys_key_id(&self.tenant_id, &self.trustee);
        if self.key_id != key_id {
            return Err(SealedKeysRefusal::KeyId);
        }
        if self.key_version == 0 {
            return Err(SealedKeysRefusal::KeyVersion);
        }
        check_sealed(&self.sealed)
    }
}

/// Whether the service seals keys for a tenant id or trustee name `name`: 1
/// to [`MAX_SEALABLE_NAME_BYTES`] bytes, without `/`, `#`, `*` or control
/// characters.
pub fn is_sealable_name(name: &str) -> bool {
    (1..=MAX_SEALABLE_NAME_BYTES).contains(&name.len())
        && !name
            .chars()
            .any(|c| matches!(c, '/' | '#' | '*') || c.is_control())
}

/// Whether the service takes `id` as an election event, keys ceremony or
/// tally session id: 1 to [`MAX_ID_BYTES`] bytes, without `/` or control
/// characters.
fn is_sealable_id(id: &str) -> bool {
    (1..=MAX_ID_BYTES).contains(&id.len())
        && !id.chars().any(|c| c == '/' || c.is_control())
}

/// The key id the service seals `trustee`'s keys under in `tenant_id`:
/// `trustee-keys/<tenant>/<trustee>`.
pub fn trustee_keys_key_id(tenant_id: &str, trustee: &str) -> String {
    format!("{TRUSTEE_KEYS_KEY_PREFIX}{tenant_id}/{trustee}")
}

fn check_sealed(sealed: &str) -> Result<(), SealedKeysRefusal> {
    if sealed.len() > MAX_SEALED_BASE64_BYTES {
        return Err(SealedKeysRefusal::TooLarge);
    }
    let bytes = STANDARD
        .decode(sealed)
        .map_err(|_| SealedKeysRefusal::NotBase64)?;
    if bytes.len() > MAX_SEALED_BYTES {
        return Err(SealedKeysRefusal::TooLarge);
    }
    Ok(())
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;
