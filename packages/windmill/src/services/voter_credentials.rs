// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Voter credentials (`sequent_core::voter_credential`) in events whose voter
//! signing policy is `with-credential`. A signed-in voter gets one for the
//! key their browser keeps, signed in the installation's HSM by the issuer
//! key, whose public key the event's ballot styles publish. The ballot box
//! takes only ballots signed by that key and carrying the credential.

use crate::postgres::area::get_area_by_id;
use crate::postgres::election_event::get_election_event_by_id;
use crate::services::database::get_hasura_pool;
use crate::services::insert_cast_vote::CastVoteError;
use crate::services::signing::member_keys::{HsmServiceSettings, HttpMemberKeyService};
use anyhow::{anyhow, bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use deadpool_postgres::Client as DbClient;
use sequent_core::ballot::{VoterSigningPolicy, VotingStatusChannel};
use sequent_core::serialization::deserialize_with_path::deserialize_str;
use sequent_core::types::hasura::core::ElectionEvent;
use sequent_core::voter_credential::{
    signing_message, verify_voter_credential, voter_subject, VoterCredential, VoterCredentialCheck,
    VoterCredentialError, VoterCredentialIssuer, VoterCredentialStatement,
    VOTER_CREDENTIAL_ISSUER_KEY_ID, VOTER_CREDENTIAL_LIFETIME_SECONDS, VOTER_CREDENTIAL_PURPOSE,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, OnceLock};
use strum_macros::Display;
use tracing::instrument;
use voting_crypto::signing::VerificationKey;
use voting_crypto::voter_key::{VoterKeyAlgorithm, VoterVerificationKey};

/// The URL of the HSM service that signs voter credentials.
pub const VOTER_CREDENTIAL_HSM_URL: &str = "VOTER_CREDENTIAL_HSM_URL";
/// The PEM file of the CA that issued the service's certificate.
pub const VOTER_CREDENTIAL_HSM_CA: &str = "VOTER_CREDENTIAL_HSM_CA";
/// The PEM file of the platform's client certificate.
pub const VOTER_CREDENTIAL_HSM_CLIENT_CERT: &str = "VOTER_CREDENTIAL_HSM_CLIENT_CERT";
/// The PEM file of the platform's PKCS#8 client key.
pub const VOTER_CREDENTIAL_HSM_CLIENT_KEY: &str = "VOTER_CREDENTIAL_HSM_CLIENT_KEY";

const VOTER_CREDENTIAL_HSM: HsmServiceSettings = HsmServiceSettings {
    url: VOTER_CREDENTIAL_HSM_URL,
    ca: VOTER_CREDENTIAL_HSM_CA,
    client_cert: VOTER_CREDENTIAL_HSM_CLIENT_CERT,
    client_key: VOTER_CREDENTIAL_HSM_CLIENT_KEY,
};

const KEYS_CREATE_PATH: &str = "/v1/keys/create";
const KEYS_DESCRIBE_PATH: &str = "/v1/keys/describe";
const SIGN_PATH: &str = "/v1/sign";
const ISSUER_ALGORITHM: &str = "ed25519";
const ACTIVE_KEY_STATE: &str = "active";

/// What signs voter credentials: the installation's HSM, with the issuer key.
#[async_trait]
pub trait CredentialSigner: Send + Sync {
    /// The issuer key, as ballot styles publish it. It may be the one read
    /// last.
    async fn issuer(&self) -> Result<VoterCredentialIssuer>;
    /// The issuer key as the HSM holds it now, to publish.
    async fn current_issuer(&self) -> Result<VoterCredentialIssuer> {
        self.issuer().await
    }
    /// The issuer key's Ed25519 signature over `message`, made by exactly
    /// the version `issuer` names.
    async fn sign(&self, issuer: &VoterCredentialIssuer, message: &[u8]) -> Result<Vec<u8>>;
}

#[derive(Serialize)]
struct KeyRef<'a> {
    key_id: &'a str,
}

#[derive(Serialize)]
struct CreateKey<'a> {
    key_id: &'a str,
    algorithm: &'a str,
}

/// A key as the HSM service describes it.
#[derive(Deserialize)]
struct KeyRecord {
    versions: Vec<KeyVersion>,
}

#[derive(Deserialize)]
struct KeyVersion {
    version: u32,
    state: String,
    /// Hex of the raw Ed25519 key.
    public_key: String,
}

#[derive(Serialize)]
struct SignBody<'a> {
    key_id: &'a str,
    purpose: &'a str,
    message: String,
    key_version: u32,
}

#[derive(Deserialize)]
struct Signed {
    key_version: u32,
    signature: String,
}

/// The issuer key's active version.
fn issuer_of(record: &KeyRecord) -> Result<VoterCredentialIssuer> {
    let version = record
        .versions
        .iter()
        .filter(|version| version.state == ACTIVE_KEY_STATE)
        .max_by_key(|version| version.version)
        .ok_or_else(|| anyhow!("the voter credential issuer key has no active version"))?;
    let public_key: [u8; 32] = hex::decode(&version.public_key)
        .context("the issuer key's public key is not hex")?
        .try_into()
        .map_err(|_| anyhow!("the issuer key is not an Ed25519 key"))?;
    Ok(VoterCredentialIssuer {
        key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID.to_string(),
        key_version: version.version,
        public_key: VerificationKey::from_bytes(public_key)?.to_b64_string()?,
    })
}

/// The HSM service [`VOTER_CREDENTIAL_HSM_URL`] names.
struct HsmCredentialSigner {
    service: HttpMemberKeyService,
    /// The issuer key as read last. A failed signature drops it, so that a
    /// rotated key is read again.
    issuer: Mutex<Option<VoterCredentialIssuer>>,
}

impl HsmCredentialSigner {
    fn remember(&self, issuer: Option<VoterCredentialIssuer>) {
        if let Ok(mut remembered) = self.issuer.lock() {
            *remembered = issuer;
        }
    }

    async fn sign_with(&self, issuer: &VoterCredentialIssuer, message: &[u8]) -> Result<Vec<u8>> {
        let signed: Signed = self
            .service
            .post(
                SIGN_PATH,
                &SignBody {
                    key_id: &issuer.key_id,
                    purpose: VOTER_CREDENTIAL_PURPOSE,
                    message: STANDARD.encode(message),
                    key_version: issuer.key_version,
                },
            )
            .await?;
        if signed.key_version != issuer.key_version {
            bail!("the HSM signed with another version of the issuer key");
        }
        STANDARD
            .decode(signed.signature)
            .context("the HSM's signature is not base64")
    }

    async fn describe(&self) -> Result<KeyRecord> {
        self.service
            .post(
                KEYS_DESCRIBE_PATH,
                &KeyRef {
                    key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID,
                },
            )
            .await
    }

    /// The issuer key, made on first use. Another caller may make it
    /// meanwhile, and then it is described again.
    async fn issuer_record(&self) -> Result<KeyRecord> {
        if let Ok(record) = self.describe().await {
            return Ok(record);
        }
        let created = self
            .service
            .post(
                KEYS_CREATE_PATH,
                &CreateKey {
                    key_id: VOTER_CREDENTIAL_ISSUER_KEY_ID,
                    algorithm: ISSUER_ALGORITHM,
                },
            )
            .await;
        match created {
            Ok(record) => Ok(record),
            Err(_) => self.describe().await,
        }
    }
}

#[async_trait]
impl CredentialSigner for HsmCredentialSigner {
    async fn issuer(&self) -> Result<VoterCredentialIssuer> {
        let remembered = self.issuer.lock().ok().and_then(|issuer| issuer.clone());
        match remembered {
            Some(issuer) => Ok(issuer),
            None => self.current_issuer().await,
        }
    }

    async fn current_issuer(&self) -> Result<VoterCredentialIssuer> {
        let issuer = issuer_of(&self.issuer_record().await?)?;
        self.remember(Some(issuer.clone()));
        Ok(issuer)
    }

    async fn sign(&self, issuer: &VoterCredentialIssuer, message: &[u8]) -> Result<Vec<u8>> {
        let signed = self.sign_with(issuer, message).await;
        if signed.is_err() {
            self.remember(None);
        }
        signed
    }
}

static SIGNER: OnceLock<Arc<HsmCredentialSigner>> = OnceLock::new();

/// The HSM service [`VOTER_CREDENTIAL_HSM_URL`] names, or `None` where it
/// is unset.
pub fn configured_signer() -> Result<Option<Arc<dyn CredentialSigner>>> {
    if let Some(signer) = SIGNER.get() {
        return Ok(Some(signer.clone()));
    }
    let Some(service) = HttpMemberKeyService::from_settings(&VOTER_CREDENTIAL_HSM)? else {
        return Ok(None);
    };
    let signer = SIGNER.get_or_init(|| {
        Arc::new(HsmCredentialSigner {
            service,
            issuer: Mutex::new(None),
        })
    });
    Ok(Some(signer.clone()))
}

fn event_policy(election_event: &ElectionEvent) -> Result<VoterSigningPolicy> {
    Ok(election_event
        .get_presentation()?
        .unwrap_or_default()
        .voter_signing_policy
        .unwrap_or_default())
}

/// Whether the ballot box checks credentials of ballots sent through
/// `channel`. Telephone voting has no voter device to keep a key.
pub fn credential_required(policy: &VoterSigningPolicy, channel: VotingStatusChannel) -> bool {
    policy.requires_credential() && channel != VotingStatusChannel::TELEPHONE
}

/// The issuer key an event's ballot styles publish: none unless the event
/// requires credentials, and then the HSM's, or an error where the platform
/// has no HSM.
#[instrument(skip_all)]
pub async fn issuer_for_publication(
    election_event: &ElectionEvent,
) -> Result<Option<VoterCredentialIssuer>> {
    if !event_policy(election_event)?.requires_credential() {
        return Ok(None);
    }
    let signer = configured_signer()?.ok_or_else(|| {
        anyhow!(
            "The election event's voter signing policy requires voter credentials, which this \
             installation can't issue: it has no HSM service"
        )
    })?;
    signer
        .current_issuer()
        .await
        .map(Some)
        .context("Error reading the voter credential issuer key from the HSM service")
}

/// Who a credential is for, and when it is issued (Unix seconds).
pub struct CredentialRequest<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    /// The identity the voter's ballots are stored under in the event.
    pub ballot_identity: &'a str,
    pub voter_signing_pk: &'a str,
    pub now: i64,
}

#[derive(Debug, Display)]
pub enum IssueError {
    /// Not a credential the platform issues.
    Refused(String),
    /// The platform could not issue it.
    Failed(String),
}

/// A credential for the voter's key, signed by `signer` and checked against
/// the issuer key before it is handed out.
pub async fn issue_credential(
    signer: &dyn CredentialSigner,
    request: &CredentialRequest<'_>,
) -> Result<VoterCredential, IssueError> {
    let key = VoterVerificationKey::from_b64_string(request.voter_signing_pk)
        .map_err(|_| IssueError::Refused("The voter's key is not a public key".to_string()))?;
    if key.algorithm() != VoterKeyAlgorithm::EcdsaP256 {
        return Err(IssueError::Refused(
            "Voter credentials are issued for ECDSA P-256 keys only".to_string(),
        ));
    }
    let failed = |error: &dyn std::fmt::Display| IssueError::Failed(error.to_string());
    let issuer = signer.issuer().await.map_err(|error| failed(&error))?;
    let subject = voter_subject(
        request.tenant_id,
        request.election_event_id,
        request.ballot_identity,
    )
    .map_err(|error| failed(&error))?;
    let statement = VoterCredentialStatement {
        tenant_id: request.tenant_id.to_string(),
        election_event_id: request.election_event_id.to_string(),
        voter_subject: subject.clone(),
        voter_signing_pk: request.voter_signing_pk.to_string(),
        issued_at: request.now,
        expires_at: request.now + VOTER_CREDENTIAL_LIFETIME_SECONDS,
        issuer_key_id: issuer.key_id.clone(),
        issuer_key_version: issuer.key_version,
    };
    let message = signing_message(&statement).map_err(|error| failed(&error))?;
    let signature = signer
        .sign(&issuer, &message)
        .await
        .map_err(|error| failed(&error))?;
    let credential = VoterCredential {
        statement,
        signature: STANDARD.encode(signature),
    };
    verify_voter_credential(
        &credential,
        &issuer,
        &VoterCredentialCheck {
            tenant_id: request.tenant_id,
            election_event_id: request.election_event_id,
            voter_subject: Some(&subject),
            voter_signing_pk: request.voter_signing_pk,
            at: Some(request.now),
        },
    )
    .map_err(|error| {
        IssueError::Failed(format!("The issued credential does not verify: {error}"))
    })?;
    Ok(credential)
}

/// A credential for the signed-in voter's key in the event of their area.
#[instrument(skip_all)]
pub async fn issue_for_voter(
    tenant_id: &str,
    voter_id: &str,
    area_id: &str,
    voting_channel: VotingStatusChannel,
    voter_signing_pk: &str,
) -> Result<VoterCredential, IssueError> {
    let failed = |error: anyhow::Error| IssueError::Failed(format!("{error:#}"));
    let election_event = {
        let mut hasura_db_client: DbClient = get_hasura_pool()
            .await
            .get()
            .await
            .map_err(|error| failed(error.into()))?;
        let hasura_transaction = hasura_db_client
            .transaction()
            .await
            .map_err(|error| failed(error.into()))?;
        let area = get_area_by_id(&hasura_transaction, tenant_id, area_id)
            .await
            .map_err(failed)?
            .ok_or_else(|| IssueError::Refused("The voter's area does not exist".to_string()))?;
        get_election_event_by_id(&hasura_transaction, tenant_id, &area.election_event_id)
            .await
            .map_err(failed)?
    };
    let policy = event_policy(&election_event).map_err(failed)?;
    if !credential_required(&policy, voting_channel) {
        return Err(IssueError::Refused(
            "The election event does not use voter credentials".to_string(),
        ));
    }
    let ballot_identity = crate::services::vote_privacy::ballot_identity(&election_event, voter_id)
        .await
        .map_err(failed)?;
    let signer = configured_signer()
        .map_err(failed)?
        .ok_or_else(|| IssueError::Failed("This installation has no HSM service".to_string()))?;
    issue_credential(
        signer.as_ref(),
        &CredentialRequest {
            tenant_id,
            election_event_id: &election_event.id,
            ballot_identity: &ballot_identity,
            voter_signing_pk,
            now: chrono::Utc::now().timestamp(),
        },
    )
    .await
}

/// What a ballot's credential is checked against.
pub struct BallotCredentialScope<'a> {
    pub tenant_id: &'a str,
    pub election_event_id: &'a str,
    /// The identity the ballot is stored under.
    pub ballot_identity: &'a str,
    /// Unix seconds.
    pub now: i64,
}

#[derive(Deserialize)]
struct CredentialEnvelope {
    voter_signing_pk: Option<String>,
    voter_ballot_signature: Option<String>,
    voter_credential: Option<VoterCredential>,
}

/// In an event that requires credentials ([`credential_required`]), a
/// ballot must carry a credential by the published `issuer`, for its voter
/// and the key that signed it, valid now. The caller has checked the
/// ballot's signature.
pub fn check_ballot_credential(
    issuer: Option<&VoterCredentialIssuer>,
    scope: &BallotCredentialScope<'_>,
    ballot_content: &str,
) -> Result<(), CastVoteError> {
    let refused =
        |error: VoterCredentialError| CastVoteError::BallotVoterCredentialFailed(error.to_string());
    let envelope: CredentialEnvelope = deserialize_str(ballot_content)
        .map_err(|error| CastVoteError::DeserializeBallotFailed(error.to_string()))?;
    let (Some(voter_signing_pk), Some(_)) = (
        envelope.voter_signing_pk.as_deref(),
        envelope.voter_ballot_signature.as_deref(),
    ) else {
        return Err(CastVoteError::BallotVoterSignatureRequired);
    };
    let credential = envelope
        .voter_credential
        .ok_or_else(|| refused(VoterCredentialError::Missing))?;
    let issuer = issuer.ok_or_else(|| {
        CastVoteError::BallotVoterCredentialFailed(
            "The ballot style publishes no voter credential issuer".to_string(),
        )
    })?;
    let subject = voter_subject(
        scope.tenant_id,
        scope.election_event_id,
        scope.ballot_identity,
    )
    .map_err(refused)?;
    verify_voter_credential(
        &credential,
        issuer,
        &VoterCredentialCheck {
            tenant_id: scope.tenant_id,
            election_event_id: scope.election_event_id,
            voter_subject: Some(&subject),
            voter_signing_pk,
            at: Some(scope.now),
        },
    )
    .map_err(refused)
}

/// [`check_ballot_credential`] for a ballot sent through `channel`, where
/// the event's `policy` requires credentials.
pub fn check_cast_credential(
    policy: &VoterSigningPolicy,
    channel: VotingStatusChannel,
    issuer: Option<&VoterCredentialIssuer>,
    scope: &BallotCredentialScope<'_>,
    ballot_content: &str,
) -> Result<(), CastVoteError> {
    if credential_required(policy, channel) {
        check_ballot_credential(issuer, scope, ballot_content)
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "voter_credentials_tests.rs"]
mod tests;
