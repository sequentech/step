// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! A trustee runner whose keys are sealed to the HSM registers the public
//! keys of each identity it generates. The trustee and the tenant are the
//! ones its token names; the registration either adds the trustee, replaces
//! its sealed keys, reconciles the same sealed keys (a runner registers its
//! current identity again from time to time, since a tenant reset may have
//! restored older keys), or turns a trustee that held its own keys into one
//! whose keys are sealed, as [`registration_decision`] says. Each accepted
//! registration records the runner's binding: the exact tenant, trustee and
//! public keys it registered, which new keys ceremonies check.

use crate::postgres::trustee::{trustee_custody, TrusteeRunnerBinding, TrusteeRunnerIdentity};
use crate::postgres::{keys_ceremony, tenant_reset, trustee};
use anyhow::{anyhow, bail, Context, Result};
use deadpool_postgres::Transaction;
use protocol_board::sealed_keys::is_sealable_name;
use protocol_board::{Committee, RawTrusteeRecord};
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::ceremonies::{KeysCeremonyExecutionStatus, TrusteeKeysCustody};
use sequent_core::types::hasura::core::{KeysCeremony, Trustee};
use sequent_core::types::trustee_keys::{
    TRUSTEE_KEYS_CUSTODY_ANNOTATION, TRUSTEE_SEALED_KEYS_MARKER_PREFIX,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use tracing::{info, instrument};

/// Why a request about a trustee's sealed keys is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TrusteeKeysError {
    /// The member's sign-in is not a recent step-up for trustee keys.
    #[error("sign in again to use the trustee's sealed keys")]
    StepUp,
    /// The sealed file is not the trustee's for this keys ceremony.
    #[error("the sealed keys file is not the trustee's for this keys ceremony")]
    WrongFile,
    /// The trustee's keys are not kept as the request needs.
    #[error("the trustee's keys are not kept as this request needs")]
    CustodyMismatch,
    /// The trustee's keys for this keys ceremony are not sealed yet.
    #[error("the trustee's keys for this keys ceremony are not sealed yet")]
    SealedKeysPending,
    /// A keys ceremony that is running uses the trustee's keys, and they are
    /// not sealed for it yet.
    #[error("TRUSTEE_KEYS_IN_USE: a running keys ceremony uses the trustee's keys, which are not sealed for it yet")]
    KeysInUse,
    /// The trustee holds its own keys in a keys ceremony.
    #[error("TRUSTEE_CUSTODY_CONFLICT: the trustee holds its own keys in a keys ceremony")]
    CustodyConflict,
    /// An automated keys ceremony has a trustee whose keys are sealed, which
    /// needs its members.
    #[error("SEALED_TRUSTEES_NEED_MEMBERS: a trustee whose keys are sealed to the HSM takes part with its members, so the keys ceremony runs manually")]
    AutomatedCeremony,
    /// A trustee whose keys are sealed has public keys its runner has not
    /// registered (after a tenant reset, until the runner registers again).
    #[error("TRUSTEE_RUNNER_NOT_REGISTERED: the HSM runner of a trustee whose keys are sealed has not registered the public keys the platform holds for it; it registers them again on its own within a few minutes (after a tenant reset, for instance): retry creating the keys ceremony then")]
    RunnerNotRegistered,
    /// The tenant is being reset: nothing about its trustees is written
    /// until the reset finishes.
    #[error("TENANT_RESETTING: the tenant is being reset; retry once the reset finishes")]
    TenantResetting,
}

/// What a registration that took the runner's keys answers.
pub const TRUSTEE_KEYS_REGISTERED: &str = "REGISTERED";

impl TrusteeKeysError {
    /// The status a registration refused for this reason answers with.
    pub fn registration_status(self) -> Option<&'static str> {
        match self {
            Self::KeysInUse => Some("TRUSTEE_KEYS_IN_USE"),
            Self::CustodyConflict => Some("TRUSTEE_CUSTODY_CONFLICT"),
            Self::TenantResetting => Some("TENANT_RESETTING"),
            Self::StepUp
            | Self::WrongFile
            | Self::CustodyMismatch
            | Self::SealedKeysPending
            | Self::AutomatedCeremony
            | Self::RunnerNotRegistered => None,
        }
    }
}

/// What a runner registers: the public keys of its identity, and who holds
/// the secret ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrusteeKeysRegistration {
    pub signing_public_key: String,
    pub share_encryption_public_key: String,
    pub keys_custody: TrusteeKeysCustody,
}

/// What a registration does to the trustee's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationDecision {
    /// No trustee has the name: one is added, with its keys sealed.
    Insert,
    /// The trustee's keys are sealed and are already the registered ones:
    /// no key changes, only the runner's binding is recorded again.
    Reconcile { trustee_id: String },
    /// The trustee's keys are sealed: the new ones replace them.
    Replace { trustee_id: String },
    /// The trustee held its own keys, and no keys ceremony but failed or
    /// cancelled ones lists it: its keys become sealed ones.
    Convert { trustee_id: String },
    /// The registration is refused.
    Refuse(RegistrationRefusal),
}

/// Why a registration is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationRefusal {
    /// [`TrusteeKeysError::KeysInUse`].
    KeysInUse,
    /// [`TrusteeKeysError::CustodyConflict`].
    CustodyConflict,
    /// The HSM service seals no keys for a trustee of this name.
    NameNotSealable,
}

/// What a registration did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrusteeKeysRegistered {
    pub trustee_id: String,
    /// Never [`RegistrationDecision::Refuse`].
    pub decision: RegistrationDecision,
}

/// What registering keys for `trustee_name` does, given the tenant's row of
/// that name, if any, and the keys ceremonies that list it:
///
/// - no row: a new trustee, with its keys sealed;
/// - a row whose keys are sealed and are exactly `keys`: reconciled, in any
///   keys ceremony, since no key changes;
/// - a row whose keys are sealed: its keys are replaced, unless a keys
///   ceremony that is STARTED or IN_PROGRESS lists it and has no
///   `trustee:sealed-keys:<trustee id>` marker (KEYS_IN_USE);
/// - a row that holds its own keys: its keys become sealed ones, unless a
///   keys ceremony that is neither FAILED nor CANCELLED lists it
///   (CUSTODY_CONFLICT).
///
/// A name the HSM service seals no keys for is refused first.
pub fn registration_decision(
    trustee_name: &str,
    keys: &TrusteeKeysRegistration,
    row: Option<&Trustee>,
    ceremonies: &[KeysCeremony],
) -> Result<RegistrationDecision> {
    if !is_sealable_name(trustee_name) {
        return Ok(RegistrationDecision::Refuse(
            RegistrationRefusal::NameNotSealable,
        ));
    }
    let Some(row) = row else {
        return Ok(RegistrationDecision::Insert);
    };
    let listing = ceremonies
        .iter()
        .filter(|ceremony| ceremony.trustee_ids.contains(&row.id));
    match trustee_custody(row)? {
        TrusteeKeysCustody::HSM_SEALED => {
            let same_pair = row.public_key.as_deref() == Some(keys.signing_public_key.as_str())
                && row.share_encryption_public_key.as_deref()
                    == Some(keys.share_encryption_public_key.as_str());
            if same_pair {
                return Ok(RegistrationDecision::Reconcile {
                    trustee_id: row.id.clone(),
                });
            }
            let marker = format!("{TRUSTEE_SEALED_KEYS_MARKER_PREFIX}{}", row.id);
            for ceremony in listing {
                let running = matches!(
                    ceremony.execution_status()?,
                    KeysCeremonyExecutionStatus::STARTED | KeysCeremonyExecutionStatus::IN_PROGRESS
                );
                if running && !has_annotation(ceremony, &marker) {
                    return Ok(RegistrationDecision::Refuse(RegistrationRefusal::KeysInUse));
                }
            }
            Ok(RegistrationDecision::Replace {
                trustee_id: row.id.clone(),
            })
        }
        TrusteeKeysCustody::SELF_HELD => {
            for ceremony in listing {
                let ended = matches!(
                    ceremony.execution_status()?,
                    KeysCeremonyExecutionStatus::FAILED | KeysCeremonyExecutionStatus::CANCELLED
                );
                if !ended {
                    return Ok(RegistrationDecision::Refuse(
                        RegistrationRefusal::CustodyConflict,
                    ));
                }
            }
            Ok(RegistrationDecision::Convert {
                trustee_id: row.id.clone(),
            })
        }
    }
}

fn has_annotation(ceremony: &KeysCeremony, name: &str) -> bool {
    ceremony
        .annotations
        .as_ref()
        .and_then(|annotations| annotations.get(name))
        .is_some_and(|value| !value.is_null())
}

/// Register the public keys of the identity of the trustee the token names,
/// in the tenant the token names, while no other registration of the
/// tenant's trustees and no keys ceremony start of the tenant runs.
#[instrument(skip(transaction, claims, input), err)]
pub async fn register_trustee_keys(
    transaction: &Transaction<'_>,
    claims: &JwtClaims,
    input: TrusteeKeysRegistration,
) -> Result<TrusteeKeysRegistered> {
    let trustee_name = claims
        .trustee
        .as_deref()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| anyhow!("the token names no trustee"))?;
    let tenant_id = claims.hasura_claims.tenant_id.as_str();
    if tenant_id.is_empty() {
        bail!("the token names no tenant");
    }
    if input.keys_custody != TrusteeKeysCustody::HSM_SEALED {
        return Err(TrusteeKeysError::CustodyMismatch.into());
    }
    Committee::new(&[RawTrusteeRecord {
        name: trustee_name.to_string(),
        signing_public_key: Some(input.signing_public_key.clone()),
        share_encryption_public_key: Some(input.share_encryption_public_key.clone()),
    }])
    .context("the registered public keys can't be read")?;

    // The reset fence comes first, before the trustee registration lock and
    // any row: a reset's claim waits for this transaction, and once the
    // tenant is RESETTING nothing of its trustees is written.
    if tenant_reset::hold_against_reset(transaction, tenant_id).await? {
        return Err(TrusteeKeysError::TenantResetting.into());
    }
    trustee::lock_trustee_registration(transaction, tenant_id).await?;
    let row =
        trustee::get_trustees_by_name(transaction, tenant_id, &vec![trustee_name.to_string()])
            .await?
            .into_iter()
            .next();
    let ceremonies = match &row {
        Some(row) => {
            keys_ceremony::get_keys_ceremonies_of_trustee(transaction, tenant_id, &row.id).await?
        }
        None => Vec::new(),
    };
    let decision = registration_decision(trustee_name, &input, row.as_ref(), &ceremonies)?;
    let trustee_id = match &decision {
        RegistrationDecision::Reconcile { trustee_id }
        | RegistrationDecision::Replace { trustee_id }
        | RegistrationDecision::Convert { trustee_id } => trustee_id.clone(),
        // The new row comes first: the binding references it.
        RegistrationDecision::Insert => {
            let annotations = Value::Object(Map::from_iter([(
                TRUSTEE_KEYS_CUSTODY_ANNOTATION.to_string(),
                Value::String(TrusteeKeysCustody::HSM_SEALED.to_string()),
            )]));
            trustee::insert_trustee(
                transaction,
                tenant_id,
                trustee_name,
                &input.signing_public_key,
                &input.share_encryption_public_key,
                Some(&annotations),
            )
            .await?
        }
        RegistrationDecision::Refuse(refusal) => {
            return Err(match refusal {
                RegistrationRefusal::KeysInUse => TrusteeKeysError::KeysInUse.into(),
                RegistrationRefusal::CustodyConflict => TrusteeKeysError::CustodyConflict.into(),
                RegistrationRefusal::NameNotSealable => {
                    anyhow!("the HSM service seals no keys for a trustee named {trustee_name:?}")
                }
            });
        }
    };
    // What the authenticated runner registered, never read from the row: the
    // ownership marker (kept across a reset) and the binding of its current
    // keys (emptied by a reset), which new keys ceremonies check the row
    // against. Written before the trustee row is updated, in the order a
    // reset deletes them (children, then the trustee).
    trustee::upsert_runner_identity(
        transaction,
        &TrusteeRunnerIdentity {
            tenant_id: tenant_id.to_string(),
            trustee_name: trustee_name.to_string(),
            trustee_id: trustee_id.clone(),
        },
    )
    .await?;
    trustee::upsert_runner_binding(
        transaction,
        &TrusteeRunnerBinding {
            tenant_id: tenant_id.to_string(),
            trustee_id: trustee_id.clone(),
            trustee_name: trustee_name.to_string(),
            signing_public_key: input.signing_public_key.clone(),
            share_encryption_public_key: input.share_encryption_public_key.clone(),
        },
    )
    .await?;
    if let RegistrationDecision::Replace { trustee_id }
    | RegistrationDecision::Convert { trustee_id } = &decision
    {
        trustee::replace_trustee_public_keys(
            transaction,
            tenant_id,
            trustee_id,
            &input.signing_public_key,
            &input.share_encryption_public_key,
            TrusteeKeysCustody::HSM_SEALED,
        )
        .await?;
    }
    info!(
        tenant_id = %tenant_id,
        trustee = %trustee_name,
        trustee_id = %trustee_id,
        decision = ?decision,
        "registered the public keys of a trustee whose keys are sealed to the HSM"
    );
    Ok(TrusteeKeysRegistered {
        trustee_id,
        decision,
    })
}

#[cfg(test)]
#[path = "trustee_registration_tests.rs"]
mod tests;
