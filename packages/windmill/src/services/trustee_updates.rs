// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! Public ceremony files request server attestations; only the existing,
//! human-authenticated custody routes may complete the ceremony.

use anyhow::{anyhow, ensure, Context, Result};
use chrono::Local;
use deadpool_postgres::Transaction;
use protocol_board::sealed_keys::{
    MemberAuthorization, SealedKeysFor, SealedKeysRefusal, SealedTrusteeKeys, TrusteeKeysPurpose,
};
use protocol_board::{
    BoardName, CustodyRequest, TrusteeAction, TrusteeActionFailure, TrusteeActionKind,
    TrusteeActionOutcome, TrusteeActionResult, TrusteeEventUpdates,
};
use sequent_core::services::jwt::{trustee_keys_step_up_at, JwtClaims};
use sequent_core::types::ceremonies::{
    KeysCeremonyExecutionStatus, TrusteeKeysCustody, TrusteeStatus,
};
use sequent_core::types::hasura::core::KeysCeremony;
use sequent_core::types::permissions::Permissions;
use sequent_core::types::trustee_keys::{
    TRUSTEE_KEYS_MAX_AUTH_AGE_SECONDS, TRUSTEE_SEALED_KEYS_MARKER_PREFIX,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::domain::keys_ceremony::validate_custody_confirmation;
use crate::domain::tally_ceremony::{
    authorizing_trustee, check_custody_authorization_status, tally_execution_status,
};
use crate::postgres::{keys_ceremony, tally_session, tally_session_execution, trustee};
use crate::services::ceremonies::{
    keys_ceremony::custody_request, tally_ceremony::get_tally_ceremony_status,
};
use crate::services::signing::custody_proofs::tally_trustee_signatures;
use crate::services::trustee_registration::TrusteeKeysError;
use crate::services::vault::vault;

const ACTION_PREFIX: &str = "trustee:server-custody:";
/// The id of the action that seals a trustee's keys for a keys ceremony, by
/// the ceremony's id.
const SEAL_ACTION_PREFIX: &str = "seal:";
/// The vault key of a trustee's sealed keys file, by keys ceremony and trustee.
const SEALED_KEYS_VAULT_PREFIX: &str = "trustee-sealed-keys:";
/// The vault key of a pending open's member token and file, by action.
const OPEN_VAULT_PREFIX: &str = "trustee-keys-open:";
/// The trustee annotation that keeps, by member, the sign-in time of the last
/// step-up an upload spent on an open.
const SPENT_STEP_UP_PREFIX: &str = "trustee-keys:spent-step-up:";
const IMPORTED_CEREMONY_ORIGINS: &str = "protocol:imported-ceremony-origins";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CeremonyOriginScope {
    tenant_id: String,
    election_event_id: String,
    keys_ceremony_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportedCeremonyOrigins {
    configuration_hash: String,
    scopes: Vec<CeremonyOriginScope>,
}

fn imported_ceremony_origins(
    annotations: &Option<Value>,
) -> Result<Option<ImportedCeremonyOrigins>> {
    annotations
        .as_ref()
        .and_then(|value| value.get(IMPORTED_CEREMONY_ORIGINS))
        .map(|value| {
            serde_json::from_value(value.clone()).context("Invalid imported ceremony origins")
        })
        .transpose()
}

/// Preserve source IDs before import remaps application metadata. The signed
/// configuration stays immutable, including across repeated imports.
pub fn preserve_imported_ceremony_origins(
    original: &KeysCeremony,
    imported: &mut KeysCeremony,
    configuration: &protocol_board::SignedConfiguration,
) -> Result<()> {
    let mut history = imported_ceremony_origins(&original.annotations)?.unwrap_or_else(|| {
        ImportedCeremonyOrigins {
            configuration_hash: configuration.hash().to_string(),
            scopes: Vec::new(),
        }
    });
    ensure!(
        history.configuration_hash == configuration.hash().as_str(),
        "Imported ceremony origins belong to a different DKG configuration"
    );
    let source = CeremonyOriginScope {
        tenant_id: original.tenant_id.clone(),
        election_event_id: original.election_event_id.clone(),
        keys_ceremony_id: original.id.clone(),
    };
    if !history.scopes.contains(&source) {
        history.scopes.push(source);
    }
    let annotations = imported.annotations.get_or_insert_with(|| json!({}));
    let annotations = annotations
        .as_object_mut()
        .context("Invalid keys ceremony annotations")?;
    annotations.insert(
        IMPORTED_CEREMONY_ORIGINS.into(),
        serde_json::to_value(history)?,
    );
    Ok(())
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RetryPolicy {
    #[default]
    Keep,
    RetryFailed,
}

/// A member's upload: the public custody file of a trustee that keeps its
/// keys, or the sealed keys file of one whose keys are sealed to the HSM.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerCustodyInput {
    pub election_event_id: String,
    pub keys_ceremony_id: Option<String>,
    pub tally_session_id: Option<String>,
    #[serde(default)]
    pub custody_request_json: Option<String>,
    #[serde(default)]
    pub sealed_trustee_keys_json: Option<String>,
    #[serde(default)]
    pub retry_policy: RetryPolicy,
}

/// The file a member uploads.
enum CustodyFile {
    Request(CustodyRequest),
    Sealed(SealedTrusteeKeys),
}

impl ServerCustodyInput {
    fn custody_file(&self) -> Result<CustodyFile> {
        match (&self.custody_request_json, &self.sealed_trustee_keys_json) {
            (Some(text), None) => Ok(CustodyFile::Request(
                serde_json::from_str(text).context("Invalid ceremony file")?,
            )),
            (None, Some(text)) => Ok(CustodyFile::Sealed(
                serde_json::from_str(text).map_err(|_| TrusteeKeysError::WrongFile)?,
            )),
            _ => Err(anyhow!(
                "Upload either a custody request file or a sealed keys file"
            )),
        }
    }
}

/// What a stored action asks of the trustee's runner.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum StoredActionKind {
    #[default]
    CustodyProof,
    OpenTrusteeKeys,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredAction {
    id: String,
    request: CustodyRequest,
    requested_by: String,
    outcome: Option<TrusteeActionOutcome>,
    /// Actions stored before keys could be sealed are custody proofs.
    #[serde(default)]
    kind: StoredActionKind,
    /// The SHA-256 of the sealed file an open was asked with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file_sha256: Option<String>,
    /// When the member's step-up for an open stops authorizing it, in seconds
    /// since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServerCustodyReply {
    Pending,
    Ready {
        custody_proof_json: String,
    },
    Failed {
        detail: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<TrusteeActionFailure>,
    },
}

/// What the vault keeps for an open until the runner answers it.
#[derive(Serialize, Deserialize)]
struct OpenEntry {
    token: String,
    member: String,
    file: SealedTrusteeKeys,
}

/// Why a pending open that waited past its step-up failed.
const OPEN_EXPIRED: &str = "The sign-in expired before the trustee server opened the keys";

/// Why a custody proof action answered with sealed keys is refused, and what
/// one stored anyway replies.
const SEALED_FOR_CUSTODY_PROOF: &str =
    "The trustee answered a custody proof request with sealed keys";

impl StoredAction {
    fn reply(&self) -> ServerCustodyReply {
        match &self.outcome {
            None => ServerCustodyReply::Pending,
            Some(TrusteeActionOutcome::Ready { custody_proof_json }) => ServerCustodyReply::Ready {
                custody_proof_json: custody_proof_json.clone(),
            },
            Some(TrusteeActionOutcome::Failed { detail, code }) => ServerCustodyReply::Failed {
                detail: detail.clone(),
                code: *code,
            },
            // `validate_result` refuses it; one stored anyway fails visibly.
            Some(TrusteeActionOutcome::Sealed { .. }) => ServerCustodyReply::Failed {
                detail: SEALED_FOR_CUSTODY_PROOF.to_string(),
                code: None,
            },
        }
    }

    /// Whether this open's step-up no longer authorizes it at `now`.
    fn expired(&self, now: i64) -> bool {
        self.kind == StoredActionKind::OpenTrusteeKeys
            && self.expires_at.is_none_or(|expires_at| now >= expires_at)
    }
}

fn sealed_keys_vault_key(keys_ceremony_id: &str, trustee_id: &str) -> String {
    format!("{SEALED_KEYS_VAULT_PREFIX}{keys_ceremony_id}:{trustee_id}")
}

/// The sealed keys file of `trustee_id` in a keys ceremony, once its runner
/// has sealed them.
pub async fn sealed_keys_file(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    keys_ceremony_id: &str,
    trustee_id: &str,
) -> Result<Option<String>> {
    vault::read_secret(
        tx,
        tenant,
        Some(event),
        &sealed_keys_vault_key(keys_ceremony_id, trustee_id),
    )
    .await
}

fn open_vault_key(action_id: &str) -> String {
    format!("{OPEN_VAULT_PREFIX}{action_id}")
}

fn sealed_marker_key(trustee_id: &str) -> String {
    format!("{TRUSTEE_SEALED_KEYS_MARKER_PREFIX}{trustee_id}")
}

fn seal_action_id(keys_ceremony_id: &str) -> String {
    format!("{SEAL_ACTION_PREFIX}{keys_ceremony_id}")
}

fn spent_step_up_key(member: &str) -> String {
    format!("{SPENT_STEP_UP_PREFIX}{member}")
}

/// Whether a step-up signed in at `auth_time` may still open keys, when the
/// last one spent was signed in at `spent`.
fn unspent(spent: Option<i64>, auth_time: i64) -> bool {
    spent.is_none_or(|spent| spent < auth_time)
}

/// Spend `member`'s step-up signed in at `auth_time` on one open, or refuse
/// it as [`TrusteeKeysError::StepUp`]. The trustee's row stays locked until
/// the transaction ends, so concurrent uploads can't spend the same sign-in.
async fn spend_step_up(
    tx: &Transaction<'_>,
    tenant: &str,
    trustee_id: &str,
    member: &str,
    auth_time: i64,
) -> Result<()> {
    let tenant = Uuid::parse_str(tenant)?;
    let trustee_id = Uuid::parse_str(trustee_id)?;
    let key = spent_step_up_key(member);
    let row = tx
        .query_opt(
            "SELECT annotations->>($3::text) AS spent FROM sequent_backend.trustee WHERE tenant_id=$1 AND id=$2 FOR UPDATE",
            &[&tenant, &trustee_id, &key],
        )
        .await?
        .ok_or_else(|| anyhow!("No such trustee"))?;
    let spent = row
        .try_get::<_, Option<String>>("spent")?
        .map(|spent| spent.parse::<i64>())
        .transpose()
        .context("Invalid spent step-up")?;
    ensure!(unspent(spent, auth_time), TrusteeKeysError::StepUp);
    let value = json!({ key: auth_time.to_string() });
    tx.execute(
        "UPDATE sequent_backend.trustee SET annotations=COALESCE(annotations,'{}'::jsonb) || $3 WHERE tenant_id=$1 AND id=$2",
        &[&tenant, &trustee_id, &value],
    )
    .await?;
    Ok(())
}

fn has_marker(annotations: &Option<Value>, key: &str) -> bool {
    annotations
        .as_ref()
        .and_then(|annotations| annotations.get(key))
        .is_some_and(|value| !value.is_null())
}

fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Who holds `trustee_name`'s keys in `ceremony`, as its start recorded.
pub fn ceremony_custody(ceremony: &KeysCeremony, trustee_name: &str) -> Result<TrusteeKeysCustody> {
    ceremony
        .status()?
        .trustees
        .iter()
        .find(|trustee| trustee.name == trustee_name)
        .map(|trustee| trustee.keys_custody)
        .ok_or_else(|| anyhow!("The trustee is not in the keys ceremony"))
}

/// A sealed file is the one for `trusted`'s tenant, election event, trustee
/// and keys ceremony, or [`TrusteeKeysError::WrongFile`].
fn validate_sealed_file(file: &SealedTrusteeKeys, trusted: &CustodyRequest) -> Result<()> {
    file.check(&SealedKeysFor {
        tenant_id: &trusted.tenant_id,
        election_event_id: &trusted.election_event_id,
        trustee: &trusted.trustee_name,
        keys_ceremony_id: &trusted.keys_ceremony_id,
    })
    .map_err(|refusal| {
        tracing::warn!(
            "Refused a sealed trustee keys file: {}",
            sealed_refusal_log(refusal, file, trusted)
        );
        TrusteeKeysError::WrongFile
    })?;
    Ok(())
}

/// What the logs say about a refused sealed file: the reason and the ids it
/// was checked against. Ids and names only, never the sealed keys or key id.
fn sealed_refusal_log(
    refusal: SealedKeysRefusal,
    file: &SealedTrusteeKeys,
    trusted: &CustodyRequest,
) -> String {
    format!(
        "reason={refusal:?} ({refusal}); expected trustee={:?} keys_ceremony_id={:?} \
         election_event_id={:?}; file trustee={:?} keys_ceremony_id={:?} \
         election_event_id={:?}",
        trusted.trustee_name,
        trusted.keys_ceremony_id,
        trusted.election_event_id,
        file.trustee,
        file.keys_ceremony_id,
        file.election_event_id,
    )
}

fn validate_file(file: &CustodyRequest, trusted: &CustodyRequest) -> Result<()> {
    let mut expected = trusted.clone();
    expected.tally_session_id = None;
    ensure!(
        file == &expected,
        "The ceremony file does not match this trustee and key ceremony"
    );
    Ok(())
}

async fn validate_saved_file(
    tx: &Transaction<'_>,
    file: &CustodyRequest,
    trusted: &CustodyRequest,
) -> Result<()> {
    if validate_file(file, trusted).is_ok() {
        return Ok(());
    }
    let ceremony = keys_ceremony::get_keys_ceremony_by_id(
        tx,
        &trusted.tenant_id,
        &trusted.election_event_id,
        &trusted.keys_ceremony_id,
    )
    .await?;
    if let Some(history) = imported_ceremony_origins(&ceremony.annotations)? {
        let dkg = crate::services::protocol_board::load_dkg_board(
            tx,
            &trusted.tenant_id,
            &trusted.election_event_id,
            &trusted.keys_ceremony_id,
        )
        .await?;
        ensure!(
            history.configuration_hash == dkg.configuration.hash().as_str(),
            "Imported ceremony origins belong to a different DKG configuration"
        );
        for source in history.scopes {
            let mut expected = trusted.clone();
            expected.tenant_id = source.tenant_id;
            expected.election_event_id = source.election_event_id;
            expected.keys_ceremony_id = source.keys_ceremony_id;
            if validate_file(file, &expected).is_ok() {
                return Ok(());
            }
        }
    }
    validate_file(file, trusted)
}

fn validate_result(
    pending: &StoredAction,
    trusted: &CustodyRequest,
    result: &TrusteeActionResult,
) -> Result<()> {
    ensure!(
        pending.id == result.id && &pending.request == trusted && &result.request == trusted,
        "The result does not match a requested trustee action"
    );
    ensure!(
        !matches!(result.outcome, TrusteeActionOutcome::Sealed { .. }),
        SEALED_FOR_CUSTODY_PROOF
    );
    if let TrusteeActionOutcome::Ready { custody_proof_json } = &result.outcome {
        ensure!(
            trusted.verifies(custody_proof_json)?,
            "Invalid server custody proof"
        );
    }
    if let Some(outcome) = &pending.outcome {
        ensure!(
            outcome == &result.outcome,
            "A completed action cannot be replaced"
        );
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Target<'a> {
    Keys(&'a str),
    Tally(&'a str),
}

impl Target<'_> {
    fn id(&self) -> &str {
        match self {
            Self::Keys(id) | Self::Tally(id) => id,
        }
    }
    fn table(&self) -> &'static str {
        match self {
            Self::Keys(_) => "keys_ceremony",
            Self::Tally(_) => "tally_session",
        }
    }
}

fn target(input: &ServerCustodyInput) -> Result<Target<'_>> {
    match (&input.keys_ceremony_id, &input.tally_session_id) {
        (Some(id), None) => Ok(Target::Keys(id)),
        (None, Some(id)) => Ok(Target::Tally(id)),
        _ => Err(anyhow!("Name either a keys ceremony or a tally session")),
    }
}

fn action_key(trustee_id: &str) -> String {
    format!("{ACTION_PREFIX}{trustee_id}")
}

fn stored(annotations: &Option<Value>, key: &str) -> Result<Option<StoredAction>> {
    annotations
        .as_ref()
        .and_then(|v| v.get(key))
        .map(|value| {
            let text = value
                .as_str()
                .ok_or_else(|| anyhow!("Invalid server custody annotation"))?;
            serde_json::from_str(text).context("Invalid server custody action")
        })
        .transpose()
}

/// Imported annotations may contain unreadable work. Skip it for discovery
/// and let a validated current upload replace it; results still require a
/// readable pending action and its exact canonical request.
fn readable_action(annotations: &Option<Value>, key: &str) -> Option<StoredAction> {
    match stored(annotations, key) {
        Ok(action) => action,
        Err(error) => {
            tracing::debug!(%error, "Skipping unreadable stored trustee action");
            None
        }
    }
}

/// Load only a registered committee member's canonical request, rechecking
/// lifecycle status each time. Callers lock the target before writing.
async fn scope(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event: &str,
    target: Target<'_>,
) -> Result<(CustodyRequest, Option<Value>, TrusteeKeysCustody)> {
    let tenant = &claims.hasura_claims.tenant_id;
    let name = claims
        .trustee
        .as_deref()
        .ok_or_else(|| anyhow!("The token carries no trustee claim"))?;
    let (ceremony, tally_id, annotations) = match target {
        Target::Keys(id) => {
            let ceremony = keys_ceremony::get_keys_ceremony_by_id(tx, tenant, event, id).await?;
            validate_custody_confirmation(&ceremony, name)?;
            let annotations = ceremony.annotations.clone();
            (ceremony, None, annotations)
        }
        Target::Tally(id) => {
            let session = tally_session::get_tally_session_by_id(tx, tenant, event, id).await?;
            check_custody_authorization_status(&tally_execution_status(
                session.execution_status.as_deref(),
            ))?;
            let head =
                tally_session_execution::get_last_tally_session_execution(tx, tenant, event, id)
                    .await?
                    .ok_or_else(|| anyhow!("The tally has no execution"))?;
            let status = get_tally_ceremony_status(head.status)?;
            let signatures = tally_trustee_signatures(tx, tenant, event, id).await?;
            authorizing_trustee(&status, name, &signatures)?;
            let ceremony = keys_ceremony::get_keys_ceremony_by_id(
                tx,
                tenant,
                event,
                &session.keys_ceremony_id,
            )
            .await?;
            (ceremony, Some(id), session.annotations)
        }
    };
    Ok((
        custody_request(tx, tenant, event, name, &ceremony, tally_id).await?,
        annotations,
        ceremony_custody(&ceremony, name)?,
    ))
}

/// Download public ceremony scope for a trustee recovering an imported event,
/// or the sealed keys file of a trustee whose keys are sealed.
pub async fn tally_custody_file(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    event: &str,
    keys: &str,
    tally: &str,
) -> Result<String> {
    let (mut request, _, custody) = scope(tx, claims, event, Target::Tally(tally)).await?;
    ensure!(
        request.keys_ceremony_id == keys,
        "The tally uses a different keys ceremony"
    );
    if custody == TrusteeKeysCustody::HSM_SEALED {
        let trustee =
            trustee::get_trustee_by_name(tx, &request.tenant_id, &request.trustee_name).await?;
        return sealed_keys_file(tx, &request.tenant_id, event, keys, &trustee.id)
            .await?
            .ok_or_else(|| TrusteeKeysError::SealedKeysPending.into());
    }
    // The saved public file can be reused at later tallies in this event.
    // Proof requests still bind a fresh tally ID and require human approval.
    request.tally_session_id = None;
    Ok(serde_json::to_string_pretty(&request)?)
}

async fn lock(tx: &Transaction<'_>, tenant: &str, event: &str, target: Target<'_>) -> Result<()> {
    let row = tx.query_opt(&format!("SELECT id FROM sequent_backend.{} WHERE tenant_id=$1 AND election_event_id=$2 AND id=$3 FOR UPDATE", target.table()),
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event)?, &Uuid::parse_str(target.id())?]).await?;
    ensure!(row.is_some(), "No such ceremony");
    Ok(())
}

async fn save(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    target: Target<'_>,
    key: &str,
    action: &StoredAction,
) -> Result<()> {
    save_annotation(
        tx,
        tenant,
        event,
        target,
        key,
        &serde_json::to_string(action)?,
    )
    .await
}

async fn save_annotation(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    target: Target<'_>,
    key: &str,
    text: &str,
) -> Result<()> {
    // String values preserve the existing annotations format for export/import.
    let value = json!({ key: text });
    let count = tx.execute(&format!("UPDATE sequent_backend.{} SET annotations=COALESCE(annotations,'{{}}'::jsonb) || $4 WHERE tenant_id=$1 AND election_event_id=$2 AND id=$3", target.table()),
        &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event)?, &Uuid::parse_str(target.id())?, &value]).await?;
    ensure!(count == 1, "No such ceremony");
    Ok(())
}

/// Queue a proof, or return its result. This never advances the ceremony:
/// the operator must submit the result through the existing approval gate.
/// A sealed keys file also needs the member's step-up token, `bearer`, which
/// the trustee's runner hands to the HSM service to open the keys. Each
/// step-up sign-in opens keys once: the upload that queues an open spends it.
pub async fn request_server_custody(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    input: &ServerCustodyInput,
    bearer: Option<&str>,
) -> Result<ServerCustodyReply> {
    let tenant = &claims.hasura_claims.tenant_id;
    let target = target(input)?;
    lock(tx, tenant, &input.election_event_id, target).await?;
    let (trusted, annotations, custody) =
        scope(tx, claims, &input.election_event_id, target).await?;
    let file = input.custody_file()?;
    let trustee = trustee::get_trustee_by_name(tx, tenant, &trusted.trustee_name).await?;
    let key = action_key(&trustee.id);
    let sealed = match file {
        CustodyFile::Request(file) => {
            ensure!(
                custody == TrusteeKeysCustody::SELF_HELD,
                TrusteeKeysError::CustodyMismatch
            );
            validate_saved_file(tx, &file, &trusted).await?;
            None
        }
        CustodyFile::Sealed(file) => {
            ensure!(
                custody == TrusteeKeysCustody::HSM_SEALED,
                TrusteeKeysError::CustodyMismatch
            );
            validate_sealed_file(&file, &trusted)?;
            trustee_keys_step_up_at(claims, Local::now()).map_err(|_| TrusteeKeysError::StepUp)?;
            let auth_time = claims.auth_time.ok_or(TrusteeKeysError::StepUp)?;
            let token = bearer.ok_or(TrusteeKeysError::StepUp)?;
            Some((file, token, auth_time))
        }
    };
    let file_sha256 = sealed
        .as_ref()
        .map(|(file, _, _)| serde_json::to_string(file).map(|text| sha256_hex(&text)))
        .transpose()?;
    let now = Local::now().timestamp();
    if let Some(mut action) = readable_action(&annotations, &key) {
        // An imported event may retain work scoped to its original UUIDs.
        // Only a validated saved file can replace that stale request.
        let same = action.request == trusted && action.file_sha256 == file_sha256;
        if same && action.outcome.is_none() && action.expired(now) {
            // The runner never took it: the member signs in again.
            action.outcome = Some(TrusteeActionOutcome::Failed {
                detail: OPEN_EXPIRED.to_string(),
                code: Some(TrusteeActionFailure::SignInAgain),
            });
            vault::delete_secret(tx, tenant, &open_vault_key(&action.id)).await?;
            save(tx, tenant, &input.election_event_id, target, &key, &action).await?;
        }
        if same
            && !(input.retry_policy == RetryPolicy::RetryFailed
                && matches!(action.outcome, Some(TrusteeActionOutcome::Failed { .. })))
        {
            return Ok(action.reply());
        }
        if action.kind == StoredActionKind::OpenTrusteeKeys {
            vault::delete_secret(tx, tenant, &open_vault_key(&action.id)).await?;
        }
    }
    let mut action = StoredAction {
        id: Uuid::new_v4().to_string(),
        request: trusted,
        requested_by: claims.hasura_claims.user_id.clone(),
        outcome: None,
        kind: StoredActionKind::CustodyProof,
        file_sha256,
        expires_at: None,
    };
    if let Some((file, token, auth_time)) = sealed {
        spend_step_up(tx, tenant, &trustee.id, &claims.sub, auth_time).await?;
        action.kind = StoredActionKind::OpenTrusteeKeys;
        action.expires_at = Some(auth_time + TRUSTEE_KEYS_MAX_AUTH_AGE_SECONDS);
        let entry = OpenEntry {
            token: token.to_string(),
            member: claims.sub.clone(),
            file,
        };
        vault::save_secret(
            tx,
            tenant,
            Some(&input.election_event_id),
            &open_vault_key(&action.id),
            &serde_json::to_string(&entry)?,
        )
        .await?;
    }
    save(tx, tenant, &input.election_event_id, target, &key, &action).await?;
    Ok(ServerCustodyReply::Pending)
}

/// What a keys ceremony records once a trustee's keys are sealed.
#[derive(Debug, Serialize, Deserialize)]
struct SealedMarker {
    sealed_at: String,
    key_version: u32,
    sealed_sha256: String,
}

/// The request whose keys `name`'s runner seals in `ceremony`, while the
/// ceremony has no sealed file for them yet.
async fn due_seal(
    tx: &Transaction<'_>,
    tenant: &str,
    trustee_id: &str,
    name: &str,
    ceremony: &KeysCeremony,
) -> Result<Option<CustodyRequest>> {
    if validate_custody_confirmation(ceremony, name).is_err()
        || ceremony_custody(ceremony, name)? != TrusteeKeysCustody::HSM_SEALED
        || has_marker(&ceremony.annotations, &sealed_marker_key(trustee_id))
    {
        return Ok(None);
    }
    let trustee = ceremony
        .status()?
        .trustees
        .into_iter()
        .find(|trustee| trustee.name == name);
    if !trustee.is_some_and(|trustee| {
        matches!(
            trustee.status,
            TrusteeStatus::KEY_GENERATED | TrusteeStatus::CUSTODY_REQUEST_RETRIEVED
        )
    }) {
        return Ok(None);
    }
    custody_request(
        tx,
        tenant,
        &ceremony.election_event_id,
        name,
        ceremony,
        None,
    )
    .await
    .map(Some)
}

/// The first tally board of `tally_session_id`, that an open for the tally
/// holds the keys for.
async fn first_tally_board(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    tally_session_id: &str,
) -> Result<Option<BoardName>> {
    let tally = Uuid::parse_str(tally_session_id)?;
    let row = tx
        .query_one(
            "SELECT MIN(session_id) AS batch FROM sequent_backend.tally_session_contest WHERE tenant_id=$1 AND election_event_id=$2 AND tally_session_id=$3",
            &[&Uuid::parse_str(tenant)?, &Uuid::parse_str(event)?, &tally],
        )
        .await?;
    let batch: Option<i32> = row.try_get("batch")?;
    Ok(batch.map(|batch| BoardName::for_tally(&tally, i64::from(batch))))
}

/// The open `action` asks of the runner, with the member's token and file
/// from the vault; none once the vault has no entry for it.
async fn open_action(
    tx: &Transaction<'_>,
    tenant: &str,
    event: &str,
    action: &StoredAction,
) -> Result<Option<TrusteeActionKind>> {
    let Some(text) =
        vault::read_secret(tx, tenant, Some(event), &open_vault_key(&action.id)).await?
    else {
        return Ok(None);
    };
    let entry: OpenEntry = serde_json::from_str(&text).context("Invalid open entry")?;
    let request = action.request.clone();
    let (purpose, board) = match &request.tally_session_id {
        None => (TrusteeKeysPurpose::Check {}, None),
        Some(tally) => (
            TrusteeKeysPurpose::Tally {
                tally_session_id: tally.clone(),
            },
            first_tally_board(tx, tenant, event, tally).await?,
        ),
    };
    Ok(Some(TrusteeActionKind::OpenTrusteeKeys {
        authorization: MemberAuthorization {
            token: entry.token,
            member: entry.member,
            election_event_id: request.election_event_id.clone(),
            keys_ceremony_id: request.keys_ceremony_id.clone(),
            purpose,
        },
        file: entry.file,
        board,
        request,
    }))
}

#[derive(Debug, thiserror::Error)]
#[error("This sealed custody action requires the trustee's machine account")]
pub struct TrusteeRunnerRequired;

/// The deployed HSM runner has a dedicated confidential client and the
/// sealed-key registration role. A member can carry the same trustee
/// claim, but never receives the runner's copy of a member's token.
pub fn is_sealed_runner(claims: &JwtClaims, trustee: &str) -> bool {
    claims.azp == format!("trustee-runner-{trustee}")
        && claims
            .hasura_claims
            .allowed_roles
            .contains(&Permissions::TRUSTEE_KEYS_REGISTER.to_string())
}

/// Snapshot discovery plus pending work. Actions are replayed until their
/// result is acknowledged. A result and a human approval are separate steps.
/// A trustee whose keys are sealed is also asked to seal the keys of each
/// keys ceremony that has none sealed yet, and told which are sealed.
pub async fn event_updates(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
) -> Result<TrusteeEventUpdates> {
    let tenant = &claims.hasura_claims.tenant_id;
    let name = claims
        .trustee
        .as_deref()
        .ok_or_else(|| anyhow!("The token carries no trustee claim"))?;
    let trustee = trustee::get_trustee_by_name(tx, tenant, name).await?;
    let sealed_runner = is_sealed_runner(claims, name);
    let sealed = trustee::trustee_custody(&trustee)? == TrusteeKeysCustody::HSM_SEALED;
    if sealed && !sealed_runner {
        return Ok(TrusteeEventUpdates {
            boards: vec![],
            actions: vec![],
            sealed_boards: None,
        });
    }
    let key = action_key(&trustee.id);
    let now = Local::now().timestamp();
    let rows = tx.query("SELECT election_event_id, id, annotations, 'KEYS' AS kind FROM sequent_backend.keys_ceremony WHERE tenant_id=$1 AND annotations ? $2 AND execution_status IN ('IN_PROGRESS','SUCCESS') UNION ALL SELECT election_event_id, id, annotations, 'TALLY' AS kind FROM sequent_backend.tally_session WHERE tenant_id=$1 AND annotations ? $2 AND execution_status IN ('STARTED','CONNECTED') ORDER BY election_event_id,id",
        &[&Uuid::parse_str(tenant)?, &key]).await?;
    let mut actions = Vec::new();
    for row in rows {
        let annotations: Option<Value> = row.try_get("annotations")?;
        let Some(action) = readable_action(&annotations, &key) else {
            continue;
        };
        if action.outcome.is_some() || action.expired(now) {
            continue;
        }
        let event = row.try_get::<_, Uuid>("election_event_id")?.to_string();
        let id = row.try_get::<_, Uuid>("id")?.to_string();
        let kind: String = row.try_get("kind")?;
        let target = if kind == "KEYS" {
            Target::Keys(&id)
        } else {
            Target::Tally(&id)
        };
        let trusted = match scope(tx, claims, &event, target).await {
            Ok((trusted, _, _)) if trusted == action.request => trusted,
            _ => {
                tracing::debug!(action = %action.id, "Skipping an inactive trustee action");
                continue;
            }
        };
        let kind = match action.kind {
            StoredActionKind::CustodyProof => {
                TrusteeActionKind::CreateCustodyProof { request: trusted }
            }
            StoredActionKind::OpenTrusteeKeys if sealed_runner => {
                match open_action(tx, tenant, &event, &action).await {
                    Ok(Some(open)) => open,
                    Ok(None) => continue,
                    Err(error) => {
                        tracing::warn!(action = %action.id, %error, "Skipping an unreadable open");
                        continue;
                    }
                }
            }
            StoredActionKind::OpenTrusteeKeys => continue,
        };
        actions.push(TrusteeAction {
            id: action.id,
            action: kind,
        });
    }
    let sealed_boards = if sealed {
        let mut sealed = Vec::new();
        for ceremony in
            keys_ceremony::get_keys_ceremonies_of_trustee(tx, tenant, &trustee.id).await?
        {
            if has_marker(&ceremony.annotations, &sealed_marker_key(&trustee.id)) {
                sealed.push(BoardName::for_dkg(&Uuid::parse_str(&ceremony.id)?));
            } else if let Some(request) = due_seal(tx, tenant, &trustee.id, name, &ceremony).await?
            {
                actions.push(TrusteeAction {
                    id: seal_action_id(&ceremony.id),
                    action: TrusteeActionKind::SealTrusteeKeys { request },
                });
            }
        }
        Some(sealed)
    } else {
        None
    };
    let boards = crate::services::trustee_boards::list_boards(tx, tenant, Some(name))
        .await?
        .boards;
    Ok(TrusteeEventUpdates {
        boards,
        actions,
        sealed_boards,
    })
}

/// Keep the sealed file a seal action is answered with. The first file
/// kept is the ceremony's; a later answer is acknowledged and dropped.
async fn submit_seal_result(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    result: &TrusteeActionResult,
) -> Result<()> {
    let tenant = &claims.hasura_claims.tenant_id;
    let request = &result.request;
    let event = &request.election_event_id;
    ensure!(
        request.tally_session_id.is_none()
            && result.id == seal_action_id(&request.keys_ceremony_id),
        "The result does not match a requested trustee action"
    );
    let target = Target::Keys(&request.keys_ceremony_id);
    lock(tx, tenant, event, target).await?;
    let ceremony =
        keys_ceremony::get_keys_ceremony_by_id(tx, tenant, event, &request.keys_ceremony_id)
            .await?;
    let trustee = trustee::get_trustee_by_name(tx, tenant, &request.trustee_name).await?;
    ensure!(
        ceremony_custody(&ceremony, &request.trustee_name)? == TrusteeKeysCustody::HSM_SEALED,
        TrusteeKeysError::CustodyMismatch
    );
    let trusted =
        custody_request(tx, tenant, event, &request.trustee_name, &ceremony, None).await?;
    ensure!(
        &trusted == request,
        "The result does not match a requested trustee action"
    );
    match &result.outcome {
        TrusteeActionOutcome::Sealed {
            sealed_trustee_keys_json,
        } => {
            let file: SealedTrusteeKeys = serde_json::from_str(sealed_trustee_keys_json)
                .map_err(|_| TrusteeKeysError::WrongFile)?;
            validate_sealed_file(&file, &trusted)?;
            let marker = sealed_marker_key(&trustee.id);
            if has_marker(&ceremony.annotations, &marker) {
                tracing::info!(ceremony = %ceremony.id, "Keeping the first sealed keys file");
                return Ok(());
            }
            vault::save_secret(
                tx,
                tenant,
                Some(event),
                &sealed_keys_vault_key(&ceremony.id, &trustee.id),
                sealed_trustee_keys_json,
            )
            .await?;
            let recorded = SealedMarker {
                sealed_at: file.sealed_at.clone(),
                key_version: file.key_version,
                sealed_sha256: sha256_hex(sealed_trustee_keys_json),
            };
            save_annotation(
                tx,
                tenant,
                event,
                target,
                &marker,
                &serde_json::to_string(&recorded)?,
            )
            .await
        }
        TrusteeActionOutcome::Failed { detail, code } => {
            tracing::warn!(ceremony = %ceremony.id, ?code, %detail, "The trustee could not seal its keys");
            Ok(())
        }
        TrusteeActionOutcome::Ready { .. } => {
            Err(anyhow!("A seal is answered with a sealed keys file"))
        }
    }
}

pub async fn submit_action_result(
    tx: &Transaction<'_>,
    claims: &JwtClaims,
    result: &TrusteeActionResult,
) -> Result<()> {
    let tenant = &claims.hasura_claims.tenant_id;
    ensure!(
        &result.request.tenant_id == tenant
            && result.request.trustee_name.as_str()
                == claims
                    .trustee
                    .as_deref()
                    .ok_or_else(|| anyhow!("The token carries no trustee claim"))?,
        "The result belongs to another trustee or tenant"
    );
    let sealed_runner = is_sealed_runner(claims, &result.request.trustee_name);
    if result.id.starts_with(SEAL_ACTION_PREFIX) {
        ensure!(sealed_runner, TrusteeRunnerRequired);
        return submit_seal_result(tx, claims, result).await;
    }
    let event = &result.request.election_event_id;
    let target = match &result.request.tally_session_id {
        Some(id) => Target::Tally(id),
        None => Target::Keys(&result.request.keys_ceremony_id),
    };
    lock(tx, tenant, event, target).await?;
    let (trusted, annotations, _) = scope(tx, claims, event, target).await?;
    let trustee = trustee::get_trustee_by_name(tx, tenant, &trusted.trustee_name).await?;
    let key = action_key(&trustee.id);
    let mut action =
        stored(&annotations, &key)?.ok_or_else(|| anyhow!("No requested trustee action"))?;
    if action.kind == StoredActionKind::OpenTrusteeKeys {
        ensure!(sealed_runner, TrusteeRunnerRequired);
    }
    validate_result(&action, &trusted, result)?;
    action.outcome = Some(result.outcome.clone());
    if action.kind == StoredActionKind::OpenTrusteeKeys {
        vault::delete_secret(tx, tenant, &open_vault_key(&action.id)).await?;
    }
    save(tx, tenant, event, target, &key, &action).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol_board::TrusteeSecrets;

    fn request() -> protocol_board::CustodyRequest {
        protocol_board::CustodyRequest {
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            keys_ceremony_id: "ceremony".into(),
            tally_session_id: None,
            trustee_name: "alice".into(),
            signing_public_key: "signing".into(),
            share_encryption_public_key: "encryption".into(),
        }
    }

    #[test]
    fn a_refused_sealed_file_logs_its_ceremony_but_no_key_material() {
        let trusted = request();
        let file = SealedTrusteeKeys {
            format: protocol_board::sealed_keys::SEALED_TRUSTEE_KEYS_FORMAT.into(),
            tenant_id: "tenant".into(),
            election_event_id: "event".into(),
            trustee: "alice".into(),
            keys_ceremony_id: "other-ceremony".into(),
            key_id: "trustee-keys/tenant/alice-secret-key-id".into(),
            key_version: 1,
            sealed_at: "2026-12-05T00:00:00Z".into(),
            sealed: "U0VDUkVUU0VBTEVE".into(),
        };
        let refusal = file
            .check(&SealedKeysFor {
                tenant_id: &trusted.tenant_id,
                election_event_id: &trusted.election_event_id,
                trustee: &trusted.trustee_name,
                keys_ceremony_id: &trusted.keys_ceremony_id,
            })
            .unwrap_err();
        assert_eq!(refusal, SealedKeysRefusal::KeysCeremony);
        let log = sealed_refusal_log(refusal, &file, &trusted);
        assert!(log.contains("reason=KeysCeremony"), "{log}");
        assert!(log.contains("keys_ceremony_id=\"ceremony\""), "{log}");
        assert!(log.contains("keys_ceremony_id=\"other-ceremony\""), "{log}");
        assert!(log.contains("trustee=\"alice\""), "{log}");
        assert!(!log.contains(&file.sealed), "{log}");
        assert!(!log.contains(&file.key_id), "{log}");
        assert!(validate_sealed_file(&file, &trusted).is_err());
    }

    #[test]
    fn the_saved_file_is_reused_but_tally_scope_comes_from_the_server() {
        let file = request();
        let mut tally = file.clone();
        tally.tally_session_id = Some("current-tally".into());
        assert!(validate_file(&file, &tally).is_ok());
        for field in [
            "tenant_id",
            "election_event_id",
            "keys_ceremony_id",
            "trustee_name",
            "signing_public_key",
            "share_encryption_public_key",
            "tally_session_id",
        ] {
            let mut changed = serde_json::to_value(&file).unwrap();
            changed[field] = serde_json::json!("wrong");
            let changed = serde_json::from_value(changed).unwrap();
            assert!(
                validate_file(&changed, &tally).is_err(),
                "accepted changed {field}"
            );
        }
    }

    #[test]
    fn results_require_the_pending_action_and_its_exact_signed_scope() {
        let secrets = TrusteeSecrets::generate();
        let keys = secrets.public_keys().unwrap();
        let mut request = request();
        request.signing_public_key = keys.signing_public_key;
        request.share_encryption_public_key = keys.share_encryption_public_key;
        request.tally_session_id = Some("current-tally".into());
        let action = StoredAction {
            id: "pending".into(),
            request: request.clone(),
            requested_by: "operator".into(),
            outcome: None,
            kind: StoredActionKind::CustodyProof,
            file_sha256: None,
            expires_at: None,
        };
        let mut result = protocol_board::TrusteeActionResult {
            id: "pending".into(),
            request: request.clone(),
            outcome: protocol_board::TrusteeActionOutcome::Ready {
                custody_proof_json: request.attest(&secrets).unwrap(),
            },
        };
        assert!(validate_result(&action, &request, &result).is_ok());
        result.id = "unsolicited".into();
        assert!(validate_result(&action, &request, &result).is_err());
        result.id = "pending".into();
        let mut other = request.clone();
        other.tally_session_id = Some("other-tally".into());
        result.outcome = protocol_board::TrusteeActionOutcome::Ready {
            custody_proof_json: other.attest(&secrets).unwrap(),
        };
        assert!(validate_result(&action, &request, &result).is_err());
    }

    /// A custody proof action is answered with a proof or a failure. Sealed
    /// keys are refused, and one stored anyway fails visibly rather than
    /// leaving the upload pending.
    #[test]
    fn a_custody_proof_action_refuses_sealed_keys_and_a_stored_answer_fails_visibly() {
        let request = request();
        let mut action = StoredAction {
            id: "pending".into(),
            request: request.clone(),
            requested_by: "operator".into(),
            outcome: None,
            kind: StoredActionKind::CustodyProof,
            file_sha256: None,
            expires_at: None,
        };
        let sealed = protocol_board::TrusteeActionOutcome::Sealed {
            sealed_trustee_keys_json: "{}".into(),
        };
        let result = protocol_board::TrusteeActionResult {
            id: "pending".into(),
            request: request.clone(),
            outcome: sealed.clone(),
        };
        let refusal = validate_result(&action, &request, &result).unwrap_err();
        assert_eq!(refusal.to_string(), SEALED_FOR_CUSTODY_PROOF);
        action.outcome = Some(sealed);
        assert!(matches!(
            action.reply(),
            ServerCustodyReply::Failed { detail, code: None } if detail == SEALED_FOR_CUSTODY_PROOF
        ));
    }

    #[test]
    fn an_action_stored_before_sealed_keys_is_a_custody_proof_that_never_expires() {
        let action: StoredAction = serde_json::from_value(serde_json::json!({
            "id": "pending",
            "request": request(),
            "requested_by": "operator",
            "outcome": null,
        }))
        .unwrap();
        assert_eq!(action.kind, StoredActionKind::CustodyProof);
        assert_eq!(action.file_sha256, None);
        assert!(!action.expired(i64::MAX));
    }

    #[test]
    fn an_open_expires_with_its_step_up_and_one_without_an_expiry_already_has() {
        let mut action = StoredAction {
            id: "open".into(),
            request: request(),
            requested_by: "member".into(),
            outcome: None,
            kind: StoredActionKind::OpenTrusteeKeys,
            file_sha256: Some("file".into()),
            expires_at: Some(1_000),
        };
        assert!(!action.expired(999));
        assert!(action.expired(1_000));
        action.expires_at = None;
        assert!(action.expired(0));
    }

    #[test]
    fn a_step_up_opens_once_and_none_signed_in_before_the_last_spent_one() {
        assert!(unspent(None, 1_000));
        assert!(unspent(Some(999), 1_000));
        assert!(!unspent(Some(1_000), 1_000));
        assert!(!unspent(Some(1_001), 1_000));
    }
}
