// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The election event's ballot box key. It signs what voters send, so it is
//! kept apart from the protocol manager key that signs the event's log.

use crate::services::election_event_board::get_election_event_board;
use crate::services::vault;
use anyhow::{anyhow, bail, Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::ballot::{BallotBoxKey, ReceiptsPolicy};
use sequent_core::ballot_receipt::ballot_box_key;
use sequent_core::types::hasura::core::ElectionEvent;
use sequent_core::vrf::VrfSecretKey;
use tracing::instrument;
use voting_crypto::signing::{SigningKey, VerificationKey};

pub fn get_ballot_box_secret_path(board_name: &str) -> String {
    format!("boards/{board_name}/ballot-box")
}

fn event_board_name(election_event: &ElectionEvent) -> Result<String> {
    get_election_event_board(election_event.bulletin_board_reference.clone())
        .with_context(|| "missing bulletin board")
}

pub fn receipts_policy(election_event: &ElectionEvent) -> Result<ReceiptsPolicy> {
    Ok(election_event
        .get_presentation()
        .map_err(|err| anyhow!("Error parsing election event presentation: {err}"))?
        .unwrap_or_default()
        .receipts_policy())
}

#[instrument(skip(hasura_transaction), err)]
pub async fn get_ballot_box_signing_key(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<Option<SigningKey>> {
    let secret_path = get_ballot_box_secret_path(&event_board_name(election_event)?);
    vault::read_secret(
        hasura_transaction,
        &election_event.tenant_id,
        Some(&election_event.id),
        &secret_path,
    )
    .await?
    .map(|der| {
        SigningKey::from_b64_string(&der)
            .map_err(|err| anyhow!("Error reading the ballot box key: {err}"))
    })
    .transpose()
}

/// Returns the event's ballot box key, creating it the first time. The secret
/// key is unique, so of two concurrent creations one fails and neither
/// overwrites a key that has already signed.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_or_create_ballot_box_signing_key(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<SigningKey> {
    if let Some(signing_key) =
        get_ballot_box_signing_key(hasura_transaction, election_event).await?
    {
        return Ok(signing_key);
    }

    let signing_key = SigningKey::generate()
        .map_err(|err| anyhow!("Error generating the ballot box key: {err}"))?;
    let der = signing_key
        .to_b64_string()
        .map_err(|err| anyhow!("Error serializing the ballot box key: {err}"))?;
    vault::save_secret(
        hasura_transaction,
        &election_event.tenant_id,
        Some(&election_event.id),
        &get_ballot_box_secret_path(&event_board_name(election_event)?),
        &der,
    )
    .await?;
    Ok(signing_key)
}

pub fn published_key(signing_key: &SigningKey) -> Result<BallotBoxKey> {
    let public_key = VerificationKey::from_sk(signing_key)
        .map_err(|err| anyhow!("Error deriving the ballot box public key: {err}"))?;
    ballot_box_key(&public_key).map_err(|err| anyhow!("{err}"))
}

/// What a ballot publication tells voters' devices about the ballot box key:
/// nothing unless the event's receipts are signed by the ballot box.
#[instrument(skip(hasura_transaction), err)]
pub async fn ballot_box_key_for_publication(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<Option<BallotBoxKey>> {
    match receipts_policy(election_event)? {
        ReceiptsPolicy::DISABLED => Ok(None),
        ReceiptsPolicy::SIGNED_BY_BALLOT_BOX => {
            let signing_key =
                get_or_create_ballot_box_signing_key(hasura_transaction, election_event).await?;
            published_key(&signing_key).map(Some)
        }
    }
}

/// Development preview only: a file holding the VRF secret key in hex, used
/// instead of the vault (`vitrine-log keygen-vrf` writes one). Honoured only
/// with `VITRINE_DEV_PREVIEW=1`; set without it, every VRF key read fails.
pub const VRF_KEY_FILE_ENV: &str = "VITRINE_VRF_KEY_FILE";
/// The explicit development flag `VRF_KEY_FILE_ENV` needs: `1`.
pub const DEV_PREVIEW_ENV: &str = "VITRINE_DEV_PREVIEW";

/// Where the event's `ballots` log VRF key lives: the ballot box proves each
/// received ballot's Tracking ID v3 with it.
pub fn get_vrf_secret_path(board_name: &str) -> String {
    format!("boards/{board_name}/vrf")
}

fn vrf_key_from_file(path: &str) -> Result<VrfSecretKey> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("Error reading {path}"))?;
    VrfSecretKey::from_hex(text.trim())
        .map_err(|err| anyhow!("{VRF_KEY_FILE_ENV}: not a VRF secret key: {err}"))
}

/// The key file of a development preview: refused outside one, so that a
/// stray variable can't replace an event's VRF key in production.
fn vrf_key_override_with(
    file: Option<String>,
    dev_preview: Option<String>,
) -> Result<Option<VrfSecretKey>> {
    let Some(path) = file.filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    if dev_preview.as_deref() != Some("1") {
        bail!("{VRF_KEY_FILE_ENV} is set but {DEV_PREVIEW_ENV} is not 1: refusing a VRF key file outside a development preview");
    }
    vrf_key_from_file(&path).map(Some)
}

fn vrf_key_override() -> Result<Option<VrfSecretKey>> {
    vrf_key_override_with(
        std::env::var(VRF_KEY_FILE_ENV).ok(),
        std::env::var(DEV_PREVIEW_ENV).ok(),
    )
}

/// The event's VRF key, if it has one.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_vrf_key(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<Option<VrfSecretKey>> {
    if let Some(key) = vrf_key_override()? {
        return Ok(Some(key));
    }
    let secret_path = get_vrf_secret_path(&event_board_name(election_event)?);
    vault::read_secret(
        hasura_transaction,
        &election_event.tenant_id,
        Some(&election_event.id),
        &secret_path,
    )
    .await?
    .map(|hex| {
        VrfSecretKey::from_hex(hex.trim())
            .map_err(|err| anyhow!("Error reading the VRF key: {err}"))
    })
    .transpose()
}

/// Returns the event's VRF key, creating it the first time. As with the
/// ballot box key, of two concurrent creations one fails and neither
/// overwrites a key that has already proved a Tracking ID.
#[instrument(skip(hasura_transaction), err)]
pub async fn get_or_create_vrf_key(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<VrfSecretKey> {
    if let Some(key) = get_vrf_key(hasura_transaction, election_event).await? {
        return Ok(key);
    }
    let key = VrfSecretKey::generate()
        .map_err(|err| anyhow!("Error generating the VRF key: {err}"))?;
    vault::save_secret(
        hasura_transaction,
        &election_event.tenant_id,
        Some(&election_event.id),
        &get_vrf_secret_path(&event_board_name(election_event)?),
        &key.to_hex(),
    )
    .await?;
    Ok(key)
}

/// The VRF public key as the policy's `vrf <log> bls12-381 <key>` line
/// writes it: standard base64 of the 48-byte compressed G1 point.
pub fn vrf_policy_key(key: &VrfSecretKey) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    STANDARD.encode(key.public_key())
}

/// The VRF public key for the event's policy draft, creating the key the
/// first time.
#[instrument(skip(hasura_transaction), err)]
pub async fn vrf_key_for_publication(
    hasura_transaction: &Transaction<'_>,
    election_event: &ElectionEvent,
) -> Result<String> {
    get_or_create_vrf_key(hasura_transaction, election_event)
        .await
        .map(|key| vrf_policy_key(&key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_vrf_key_has_its_own_secret_and_policy_form() {
        assert_eq!(get_vrf_secret_path("tenant-event"), "boards/tenant-event/vrf");
        // spike/vectors-v43.json: the secret key and the policy line's key.
        let key = VrfSecretKey::from_hex(
            "0643cee9d93b438a2882ec6b92d602fb6477319a5b9ce83bde6db68511dc0246",
        )
        .unwrap();
        assert_eq!(
            vrf_policy_key(&key),
            "jgNsBbt3DgevK1fEpllYQwAnk5CUszJXQgjEMHUKVglVTkrbaD93FYHaFSBOC5Zt"
        );
        let dir = std::env::temp_dir().join(format!("vrf-key-{}", std::process::id()));
        let generated = VrfSecretKey::generate().unwrap();
        std::fs::write(&dir, format!("{}\n", generated.to_hex())).unwrap();
        let read = vrf_key_from_file(dir.to_str().unwrap()).unwrap();
        assert_eq!(read.public_key(), generated.public_key());
        std::fs::write(&dir, "not hex").unwrap();
        assert!(vrf_key_from_file(dir.to_str().unwrap()).is_err());
        std::fs::remove_file(&dir).unwrap();
    }

    #[test]
    fn a_vrf_key_file_is_read_only_in_a_development_preview() {
        let path = std::env::temp_dir().join(format!("vrf-key-dev-{}", std::process::id()));
        let generated = VrfSecretKey::generate().unwrap();
        std::fs::write(&path, generated.to_hex()).unwrap();
        let file = || Some(path.to_str().unwrap().to_string());
        let read = vrf_key_override_with(file(), Some("1".into())).unwrap().unwrap();
        assert_eq!(read.public_key(), generated.public_key());
        for flag in [None, Some("0".to_string()), Some("true".to_string())] {
            let err = vrf_key_override_with(file(), flag).unwrap_err();
            assert!(err.to_string().contains(DEV_PREVIEW_ENV), "{err}");
        }
        // No file: the vault, with or without the flag.
        assert!(vrf_key_override_with(None, None).unwrap().is_none());
        assert!(vrf_key_override_with(Some(String::new()), Some("1".into())).unwrap().is_none());
        std::fs::remove_file(&path).unwrap();
    }

    fn election_event(presentation: Option<serde_json::Value>) -> ElectionEvent {
        ElectionEvent {
            id: "event".into(),
            created_at: None,
            updated_at: None,
            labels: None,
            annotations: None,
            tenant_id: "tenant".into(),
            description: None,
            presentation,
            bulletin_board_reference: None,
            is_archived: false,
            voting_channels: None,
            status: None,
            user_boards: None,
            encryption_protocol: "RSA256".into(),
            is_audit: None,
            audit_election_event_id: None,
            public_key: None,
            statistics: None,
            external_id: None,
        }
    }

    #[test]
    fn the_ballot_box_key_has_its_own_secret() {
        assert_eq!(
            get_ballot_box_secret_path("tenant-event"),
            "boards/tenant-event/ballot-box"
        );
    }

    #[test]
    fn receipts_are_off_unless_the_event_turns_them_on() {
        for presentation in [
            None,
            Some(json!({})),
            Some(json!({"receipts": {}})),
            Some(json!({"receipts": {"policy": "disabled"}})),
        ] {
            assert_eq!(
                receipts_policy(&election_event(presentation)).unwrap(),
                ReceiptsPolicy::DISABLED
            );
        }
        assert_eq!(
            receipts_policy(&election_event(Some(
                json!({"receipts": {"policy": "signed-by-ballot-box"}})
            )))
            .unwrap(),
            ReceiptsPolicy::SIGNED_BY_BALLOT_BOX
        );
    }

    #[test]
    fn an_unknown_receipts_policy_is_an_error_not_disabled() {
        assert!(receipts_policy(&election_event(Some(
            json!({"receipts": {"policy": "sometimes"}})
        )))
        .is_err());
    }

    #[test]
    fn the_published_key_names_the_signing_key() {
        let signing_key = SigningKey::generate().unwrap();
        let key = published_key(&signing_key).unwrap();

        assert_eq!(key.key_id.len(), 16);
        assert_eq!(
            key.public_key,
            VerificationKey::from_sk(&signing_key)
                .unwrap()
                .to_b64_string()
                .unwrap()
        );
    }
}
