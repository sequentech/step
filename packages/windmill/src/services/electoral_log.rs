// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id;
use crate::postgres::messaging::{latest_attempt_ids, ChannelFilter};
use crate::services::celery_app::try_get_celery_app;
use crate::services::database::{get_hasura_pool, PgConfig};
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log_board::get_board_client;
use crate::services::electoral_log_board::get_board_signer;
use crate::services::electoral_log_board::get_event_board;
use crate::services::electoral_log_board::get_tenant_board;
use crate::services::electoral_log_board::TenantLog;
use crate::services::electoral_log_checkpoint_copies::{
    store_checkpoint_copy, CheckpointCopyConfig,
};
use crate::services::electoral_log_pending::{PendingStatement, PendingStatementBody};
use crate::services::insert_cast_vote::hash_voter_id;
use crate::services::vault;
use crate::tasks::electoral_log::{
    enqueue_electoral_log_event, LogEventBody, LogEventInput, LogMessageType,
};
use crate::types::resources::{Aggregate, DataList, OrderDirection, TotalAggregate};
use anyhow::{anyhow, ensure, Context, Result};
use base64::engine::general_purpose;
use base64::Engine;
use deadpool_postgres::Transaction;
use electoral_log::domain::{
    Filter, LogEntry, LogQuery, LogVisibility, NumberColumn, NumberComparison,
};
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::{CertificateAuthEventAction, *};
use electoral_log::messages::statement::{StatementBody, StatementType};
use electoral_log::signer::{is_signer_unavailable, software, SharedSigner};
use electoral_log::{
    ElectoralLogMessage, ElectoralLogVarCharColumn, SqlCompOperators, WhereClauseBTreeMap,
};
use rust_decimal::prelude::ToPrimitive;
use sequent_core::election_config::manifest::sha256_hex;
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::date::ISO8601;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::messaging::{MessageChannel, UNRESOLVED_AFTER_HOURS};
use sequent_core::util::retry::retry_with_exponential_backoff;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::time::Duration;
use strum_macros::{Display, EnumString};
use tempfile::NamedTempFile;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;
use velvet::pipes::report_manifest::csv_report_reader;
use voting_crypto::hash::HashWrapper;
use voting_crypto::hash::HASH_LENGTH_BYTES;
use voting_crypto::signing::{SigningKey, VerificationKey};
use voting_crypto::RecordDeserialize;
use voting_crypto::RistrettoCtx;

pub const ELECTORAL_LOG_ROWS_LIMIT: usize = 2500;
pub const MAX_ROWS_PER_PAGE: usize = 50;

/// Ballot_id input is the first half of the original hash which is stored in the electoral log.
pub const BALLOT_ID_LENGTH_BYTES: usize = HASH_LENGTH_BYTES / 2;
/// Ballot_id input is in HEX, each byte is represented in 2 chars.
pub const BALLOT_ID_LENGTH_CHARS: usize = BALLOT_ID_LENGTH_BYTES * 2;

/// The certificate-authority event of an action, signed now by its
/// administrator (`admin_key`, their vault key, the same key a direct post
/// signs with) over the exact statement, at this time: the administrator's
/// proof is made at the time of the action and carried unchanged. Only the
/// board's attestation is left for the batch task, which checks this signature
/// against the key the tenant log announces for `user_id` before adding it.
pub fn admin_signed_certificate_event(
    admin_key: &SigningKey,
    tenant_id: &str,
    election_event_id: &str,
    action: CertificateAuthEventAction,
    subject_dns: Vec<String>,
    user_id: &str,
    username: Option<String>,
) -> Result<PendingStatement> {
    use voting_crypto::RecordSerialize;
    let occurred_at = electoral_log::timestamp();
    let statement = electoral_log::with_timestamp(occurred_at, || {
        Message::certificate_auth_event_statement(
            EventIdString(election_event_id.to_string()),
            action.clone(),
            subject_dns.clone(),
        )
    });
    let admin_signature = electoral_log::signature::sign(
        admin_key,
        electoral_log::signature::Domain::Statement,
        &statement.record_serialize()?,
    )?;
    let mut pending = PendingStatement::new(
        tenant_id,
        election_event_id,
        PendingStatementBody::AdminCertificateEvent {
            action,
            subject_dns,
            user_id: user_id.to_string(),
            username,
            admin_public_key: VerificationKey::from_sk(admin_key)?.to_b64_string()?,
            admin_signature: admin_signature.to_b64_string()?,
        },
    );
    pending.occurred_at = occurred_at;
    Ok(pending)
}

/// Record failures after the publication transaction has ended, so rollback
/// cannot erase the diagnostic and the external write holds no DB connection.
#[instrument(skip_all, err)]
pub async fn log_ballot_publication_failure(
    task: &TasksExecution,
    publication_id: &str,
    stage: BallotPublicationStage,
    error_message: &str,
) -> Result<()> {
    let event_id = task
        .election_event_id
        .as_deref()
        .context("Publication task has no election event")?;
    let statement = PendingStatementBody::BallotPublicationFailure {
        failure: BallotPublicationFailure {
            publication_id: BallotPublicationIdString(publication_id.to_owned()),
            task_id: task.id.clone(),
            stage,
            error: ErrorMessageString(error_message.to_owned()),
        },
        username: Some(task.executed_by_user.clone()),
    };
    // A best-effort diagnostic (its callers only log a failure): while the
    // board's signer is unavailable it is queued unsigned instead of lost.
    let log = match publication_failure_log(task, event_id).await {
        Ok(log) => log,
        Err(error) if is_signer_unavailable(&error) => {
            return PendingStatement::new(&task.tenant_id, event_id, statement)
                .queue()
                .await
                .map(|_| ());
        }
        Err(error) => return Err(error),
    };
    // Signed only once admitted for its log's order (a refused round signs nothing).
    match log.post_built(|sd| statement.message(event_id, sd)).await {
        // Its signer is unavailable, or its log has entries waiting or is busy:
        // queued behind them (never lost).
        Err(error)
            if is_signer_unavailable(&error)
                || crate::services::electoral_log_deferral::is_scope_gated(&error) =>
        {
            PendingStatement::new(&task.tenant_id, event_id, statement)
                .queue()
                .await
                .map(|_| ())
        }
        result => result,
    }
}

async fn publication_failure_log(task: &TasksExecution, event_id: &str) -> Result<ElectoralLog> {
    let mut db = get_hasura_pool().await.get().await?;
    let tx = db.transaction().await?;
    let event = get_election_event_by_id(&tx, &task.tenant_id, event_id).await?;
    let board = get_election_event_board(event.bulletin_board_reference)
        .context("Election event is missing its electoral-log board")?;
    let log = ElectoralLog::new(&tx, &task.tenant_id, Some(event_id), &board).await?;
    tx.commit().await?;
    Ok(log)
}

/// Identifies the admin user whose request caused a voter password change.
/// The password itself must never be added to this context or to the
/// electoral-log message built from it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ElectoralLogAdminContext {
    pub user_id: String,
    pub username: Option<String>,
    pub authorized_election_ids: Option<Vec<String>>,
    pub area_id: Option<String>,
}

impl ElectoralLogAdminContext {
    pub fn from_claims(claims: &JwtClaims) -> Self {
        Self {
            user_id: claims.hasura_claims.user_id.clone(),
            username: claims.preferred_username.clone(),
            authorized_election_ids: claims.hasura_claims.authorized_election_ids.clone(),
            area_id: claims.hasura_claims.area_id.clone(),
        }
    }

    /// The admin as the actor of the audit entries their request writes.
    pub fn audit_actor(&self) -> crate::services::audit_log::AuditActor {
        crate::services::audit_log::AuditActor {
            user_id: Some(self.user_id.clone()),
            username: self.username.clone(),
            role: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VoterPasswordChangeSource {
    AdminPortal,
    VoterInformationLetter,
}

impl VoterPasswordChangeSource {
    fn event_type(self) -> &'static str {
        match self {
            Self::AdminPortal => "UPDATE_PASSWORD: ADMIN_PORTAL",
            Self::VoterInformationLetter => "UPDATE_PASSWORD: VOTER_INFORMATION_LETTER",
        }
    }
}

#[derive(Serialize)]
struct ElectoralLogUser<'a> {
    user_id: &'a str,
    username: Option<&'a str>,
}

#[derive(Serialize)]
struct VoterPasswordChangeBody<'a> {
    action: &'static str,
    source: VoterPasswordChangeSource,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
}

fn voter_password_change_body(
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    source: VoterPasswordChangeSource,
) -> Result<String> {
    serde_json::to_string(&VoterPasswordChangeBody {
        action: "voter_password_changed",
        source,
        voter: ElectoralLogUser {
            user_id: voter_id,
            username: voter_username,
        },
        initiated_by: ElectoralLogUser {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
    })
    .context("Failed to serialize voter password-change electoral-log details")
}

/// Event type of the entry naming the ballots discarded when an admin disables a
/// voter.
const VOTER_BALLOTS_DISCARD_EVENT_TYPE: &str = "DISCARD_BALLOTS: VOTER_DISABLED";
/// Prefix of the delivery IDs of ballot-discard entries.
const VOTER_BALLOTS_DISCARD_DELIVERY_PREFIX: &str = "voter-ballots-discard:";

/// The details of a ballot-discard entry: the voter, the admin who disabled the
/// voter and every discarded ballot.
fn voter_ballots_discard_body(
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    cast_vote_ids: &[String],
) -> String {
    serde_json::json!({
        "action": "voter_ballots_discarded",
        "voter": {"user_id": voter_id, "username": voter_username},
        "initiated_by": {"user_id": admin.user_id, "username": admin.username},
        "cast_vote_ids": cast_vote_ids,
    })
    .to_string()
}

/// A signed voter password-change log entry that can be persisted after the
/// Hasura transaction which prepared it commits.
///
/// This contains no password or generated voter credential. It is serializable
/// so a task can durably retain the exact signed message until delivery.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PreparedVoterPasswordChangeLog {
    board: String,
    delivery_id: String,
    message: ElectoralLogMessage,
    /// The log's scope, for its post to be refused while the scope has entries
    /// waiting for the signer. Absent from entries prepared by an earlier release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scope: Option<String>,
}

impl PreparedVoterPasswordChangeLog {
    /// An entry prepared by an earlier release carries no scope: its task (which
    /// knows the tenant and the election event it was prepared for) gives it its
    /// log's scope before posting it, so it is admitted in order instead of refused.
    pub fn with_scope_if_missing(&mut self, tenant_id: &str, election_event_id: &str) {
        if self.scope.is_none() {
            self.scope = Some(crate::services::electoral_log_deferral::scope_key(
                tenant_id,
                election_event_id,
            ));
        }
    }

    #[instrument(skip(self), err)]
    pub async fn post(&self) -> Result<()> {
        let entries = [LogEntry {
            delivery_id: self.delivery_id.clone(),
            message: self.message.clone(),
        }];
        append_gated(self.scope.as_deref(), &self.board, &entries).await
    }
}

/// Appends a direct post's entries to `board`. While `scope` has entries
/// waiting for the signer, the post is refused and nothing is stored (the log
/// keeps its order: `direct_post_gate`); the scope's lock is held, in a
/// task-queue database transaction, until the append is done, so no entry can
/// start waiting in between. A post without a scope is refused.
async fn append_gated(scope: Option<&str>, board: &str, entries: &[LogEntry]) -> Result<()> {
    // A post that names no scope is refused (fail closed): it could not be kept in
    // its log's order. (Entries prepared by an earlier release carry none.)
    let scope = scope.ok_or_else(|| {
        anyhow!(
            "An electoral-log post without its log's scope is refused (it could not keep \
             the log's order); an entry prepared by an earlier release is given its scope by \
             its task, any other must be prepared again"
        )
    })?;
    let admission = ScopeAdmission::admit(scope).await?;
    let appended = append_admitted(board, entries).await;
    admission.end().await;
    appended
}

/// The append of an admitted post (retried a few times; idempotent by delivery ID).
async fn append_admitted(board: &str, entries: &[LogEntry]) -> Result<()> {
    retry_with_exponential_backoff(
        || async {
            get_board_client().await?.append(board, entries).await?;
            Ok(())
        },
        5,
        Duration::from_millis(100),
    )
    .await
}

/// An append to a scope's log admitted for its order: held from [`Self::admit`]
/// until [`Self::end`] (or drop), around the signing and appending of one round.
///
/// Admission takes, in this order (the one lock order of every gated path):
/// H(S) shared in the action database (refused while S has an outbox entry not
/// yet relayed: `outbox_gate`), then S's processing lease shared and S's lock
/// shared in the task-queue database (refused while a batch is processing S or
/// while S has waiting entries: `direct_post_gate`). While it is held no entry
/// of S can start waiting and no batch can process S. Under it a path may ONLY
/// sign and append (no other blocking lock, e.g. a tenant log's creation or the
/// vault), so no cycle can form. A refusal ([`is_scope_gated`]) signs nothing;
/// a durable path keeps its item and tries again, without counting a failure.
///
/// Each half is a transaction on its own pooled connection; nothing is written
/// in them. On drop without [`Self::end`] (an early return or a panic) they are
/// rolled back by a task that owns the connections, so a connection is never
/// returned to its pool inside an open transaction.
pub struct ScopeAdmission {
    scope: String,
    hasura: Option<deadpool_postgres::Object>,
    queue: Option<deadpool_postgres::Object>,
}

impl ScopeAdmission {
    /// Admits an append to `scope`'s log, or refuses it (see the type).
    pub async fn admit(scope: &str) -> Result<ScopeAdmission> {
        let mut admission = ScopeAdmission {
            scope: scope.to_string(),
            hasura: None,
            queue: None,
        };
        // First the action database's half: H(S) shared.
        let hasura =
            get_hasura_pool().await.get().await.context(
                "The electoral-log entry is refused: the action database is unavailable",
            )?;
        // Held by the admission before BEGIN: cancelled at any await, its drop
        // rolls back (never a pooled connection inside a transaction).
        admission.hasura = Some(hasura);
        admission
            .hasura
            .as_ref()
            .expect("set above")
            .batch_execute("BEGIN")
            .await
            .context("Error starting the electoral-log scope transaction")?;
        crate::services::electoral_log_outbox::outbox_gate(
            &***admission.hasura.as_ref().expect("set above"),
            scope,
        )
        .await?;
        // Then the task-queue database's half: the lease, then the scope lock.
        // Without that database the gate can't be checked: refused (never
        // appended out of order), not a panic.
        let queue = crate::services::database::try_get_queue_pool()
            .await
            .context("The electoral-log entry is refused: the task-queue database is unavailable")?
            .get()
            .await
            .context(
                "The electoral-log entry is refused: the task-queue database is unavailable",
            )?;
        admission.queue = Some(queue);
        admission
            .queue
            .as_ref()
            .expect("set above")
            .batch_execute("BEGIN")
            .await
            .context("Error starting the electoral-log scope transaction")?;
        crate::services::electoral_log_deferral::direct_post_gate(
            &***admission.queue.as_ref().expect("set above"),
            scope,
        )
        .await?;
        Ok(admission)
    }

    /// The scope admitted.
    pub fn scope(&self) -> &str {
        &self.scope
    }

    /// Ends the admission: releases its locks (nothing was written).
    pub async fn end(mut self) {
        // Each client is taken out only once its ROLLBACK is done: if this is
        // cancelled meanwhile, the admission's drop rolls back what it still holds
        // (never a pooled connection inside a transaction).
        for queue_half in [true, false] {
            let slot = if queue_half {
                &self.queue
            } else {
                &self.hasura
            };
            let Some(client) = slot.as_ref() else {
                continue;
            };
            let ended = client.batch_execute("ROLLBACK").await;
            let client = if queue_half {
                self.queue.take()
            } else {
                self.hasura.take()
            };
            if let (Err(error), Some(client)) = (ended, client) {
                warn!("Error ending the electoral-log scope transaction: {error}");
                // Not returned to the pool inside a transaction: closed instead.
                let _ = deadpool_postgres::Object::take(client);
            }
        }
    }
}

impl Drop for ScopeAdmission {
    fn drop(&mut self) {
        let clients: Vec<deadpool_postgres::Object> = [self.queue.take(), self.hasura.take()]
            .into_iter()
            .flatten()
            .collect();
        if clients.is_empty() {
            return;
        }
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    for client in clients {
                        if let Err(error) = client.batch_execute("ROLLBACK").await {
                            warn!(
                                "Error ending a dropped electoral-log scope transaction: {error}"
                            );
                            // Not returned to the pool inside a transaction.
                            let _ = deadpool_postgres::Object::take(client);
                        }
                    }
                });
            }
            Err(_) => {
                // No runtime to roll back on: the connections are closed, never pooled.
                for client in clients {
                    let _ = deadpool_postgres::Object::take(client);
                }
            }
        }
    }
}

/// Prepares a signed password-change audit entry using the caller's Hasura
/// transaction. The caller can therefore commit its document and durable task
/// state before performing the external electoral-log write.
#[instrument(skip_all, err)]
pub async fn prepare_voter_password_change(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<String>,
    admin: &ElectoralLogAdminContext,
    source: VoterPasswordChangeSource,
) -> Result<PreparedVoterPasswordChangeLog> {
    let election_event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id)
        .await
        .context("Failed to get election event for the password-change electoral log")?;
    let board = get_election_event_board(election_event.bulletin_board_reference)
        .context("Election event is missing its electoral-log board")?;
    let electoral_log = ElectoralLog::for_admin_user(
        hasura_transaction,
        &board,
        tenant_id,
        election_event_id,
        &admin.user_id,
        admin.username.clone(),
        admin.authorized_election_ids.clone(),
        admin.area_id.clone(),
    )
    .await
    .context("Failed to initialize the admin-signed password-change electoral log")?;
    let body = voter_password_change_body(voter_id, voter_username.as_deref(), admin, source)?;
    let message = electoral_log
        .build_keycloak_event_message(
            election_event_id.to_string(),
            source.event_type().to_string(),
            body,
            Some(voter_id.to_string()),
            voter_username,
            None,
        )
        .context("Failed to build the voter password-change electoral-log entry")?;

    Ok(PreparedVoterPasswordChangeLog {
        board,
        delivery_id: Uuid::new_v4().to_string(),
        message,
        scope: electoral_log.scope.clone(),
    })
}

/// Posts a signed electoral-log entry after an admin-triggered voter password
/// change succeeds. Callers that already hold a Hasura transaction should use
/// `prepare_voter_password_change` and post the result only after committing.
#[instrument(skip_all, err)]
pub async fn post_voter_password_change(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<String>,
    admin: &ElectoralLogAdminContext,
    source: VoterPasswordChangeSource,
) -> Result<()> {
    let mut client = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get Hasura client for the password-change electoral log")?;
    let transaction = client
        .transaction()
        .await
        .context("Failed to start password-change electoral-log transaction")?;
    let prepared = prepare_voter_password_change(
        &transaction,
        tenant_id,
        election_event_id,
        voter_id,
        voter_username,
        admin,
        source,
    )
    .await?;
    transaction
        .commit()
        .await
        .context("Failed to commit the password-change electoral-log transaction")?;
    prepared
        .post()
        .await
        .context("Failed to post the voter password-change electoral-log entry")
}

/// What an administrator did with one or more secret voter attributes.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VoterSecretAttributeAction {
    /// A stored value was decrypted and shown in the Admin Portal.
    Reveal,
    /// A value was created or replaced.
    Set,
    /// A stored value was removed.
    Clear,
    /// Values were imported from a CSV file.
    Import,
    /// Decrypted values were written into an export document.
    Export,
    /// Decrypted values were injected into an email or SMS template.
    Communication,
    /// Decrypted values were injected into a per-voter report.
    Report,
}

impl VoterSecretAttributeAction {
    fn event_type(self) -> &'static str {
        match self {
            Self::Reveal => "VOTER_SECRET_ATTRIBUTE: REVEAL",
            Self::Set => "VOTER_SECRET_ATTRIBUTE: SET",
            Self::Clear => "VOTER_SECRET_ATTRIBUTE: CLEAR",
            Self::Import => "VOTER_SECRET_ATTRIBUTE: IMPORT",
            Self::Export => "VOTER_SECRET_ATTRIBUTE: EXPORT",
            Self::Communication => "VOTER_SECRET_ATTRIBUTE: COMMUNICATION",
            Self::Report => "VOTER_SECRET_ATTRIBUTE: REPORT",
        }
    }
}

/// The subject of a secret-attribute audit entry. Values are never part of
/// it: only which attributes, for which voter, and which document or task
/// consumed them.
#[derive(Clone, Debug, Default)]
pub struct VoterSecretAttributeAudit<'a> {
    pub voter_id: Option<&'a str>,
    pub voter_username: Option<&'a str>,
    pub attribute_names: &'a [String],
    pub document_id: Option<&'a str>,
}

#[derive(Serialize)]
struct VoterSecretAttributeAuditBody<'a> {
    action: VoterSecretAttributeAction,
    attribute_names: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    voter: Option<ElectoralLogUser<'a>>,
    initiated_by: ElectoralLogUser<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    document_id: Option<&'a str>,
}

fn voter_secret_attribute_audit_body(
    action: VoterSecretAttributeAction,
    audit: &VoterSecretAttributeAudit<'_>,
    admin: &ElectoralLogAdminContext,
) -> Result<String> {
    let mut attribute_names: Vec<&str> = audit.attribute_names.iter().map(String::as_str).collect();
    attribute_names.sort_unstable();
    attribute_names.dedup();
    serde_json::to_string(&VoterSecretAttributeAuditBody {
        action,
        attribute_names,
        voter: audit.voter_id.map(|user_id| ElectoralLogUser {
            user_id,
            username: audit.voter_username,
        }),
        initiated_by: ElectoralLogUser {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
        document_id: audit.document_id,
    })
    .context("Failed to serialize voter secret-attribute electoral-log details")
}

/// Posts an admin-signed electoral-log entry recording who revealed, changed,
/// cleared, imported or consumed which secret voter attributes. Callers post
/// it before handing out or storing a value, so a failure to record the
/// action stops the action.
#[instrument(skip_all, err)]
pub async fn post_voter_secret_attribute_audit(
    tenant_id: &str,
    election_event_id: &str,
    admin: &ElectoralLogAdminContext,
    action: VoterSecretAttributeAction,
    audit: VoterSecretAttributeAudit<'_>,
) -> Result<()> {
    let mut client = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get Hasura client for the secret-attribute electoral log")?;
    let transaction = client
        .transaction()
        .await
        .context("Failed to start secret-attribute electoral-log transaction")?;
    let prepared = prepare_voter_secret_attribute_audit(
        &transaction,
        tenant_id,
        election_event_id,
        admin,
        action,
        audit,
    )
    .await?;
    transaction
        .commit()
        .await
        .context("Failed to commit the secret-attribute electoral-log transaction")?;
    prepared
        .post()
        .await
        .context("Failed to post the secret-attribute electoral-log entry")
}

/// Imports create their event and signing context in the caller's transaction.
/// Build the audit there so those uncommitted records are visible.
#[instrument(skip_all, err)]
pub async fn post_voter_secret_attribute_audit_with_transaction(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    admin: &ElectoralLogAdminContext,
    action: VoterSecretAttributeAction,
    audit: VoterSecretAttributeAudit<'_>,
) -> Result<()> {
    prepare_voter_secret_attribute_audit(
        transaction,
        tenant_id,
        election_event_id,
        admin,
        action,
        audit,
    )
    .await?
    .post()
    .await
    .context("Failed to post the secret-attribute electoral-log entry")
}

async fn prepare_voter_secret_attribute_audit(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    admin: &ElectoralLogAdminContext,
    action: VoterSecretAttributeAction,
    audit: VoterSecretAttributeAudit<'_>,
) -> Result<PreparedVoterPasswordChangeLog> {
    let election_event = get_election_event_by_id(&transaction, tenant_id, election_event_id)
        .await
        .context("Failed to get election event for the secret-attribute electoral log")?;
    let board = get_election_event_board(election_event.bulletin_board_reference)
        .context("Election event is missing its electoral-log board")?;
    let electoral_log = ElectoralLog::for_admin_user(
        &transaction,
        &board,
        tenant_id,
        election_event_id,
        &admin.user_id,
        admin.username.clone(),
        admin.authorized_election_ids.clone(),
        admin.area_id.clone(),
    )
    .await
    .context("Failed to initialize the admin-signed secret-attribute electoral log")?;
    let body = voter_secret_attribute_audit_body(action, &audit, admin)?;
    let message = electoral_log
        .build_keycloak_event_message(
            election_event_id.to_string(),
            action.event_type().to_string(),
            body,
            audit.voter_id.map(str::to_string),
            audit.voter_username.map(str::to_string),
            None,
        )
        .context("Failed to build the secret-attribute electoral-log entry")?;
    Ok(PreparedVoterPasswordChangeLog {
        board,
        delivery_id: Uuid::new_v4().to_string(),
        message,
        scope: electoral_log.scope.clone(),
    })
}

/// Prefix of the delivery IDs of checkpoint statements, which are unique per log size.
pub const CHECKPOINT_DELIVERY_PREFIX: &str = "electoral-log-checkpoint:";
/// Prefix of the delivery IDs of continuation statements, unique per continued log.
const CONTINUATION_DELIVERY_PREFIX: &str = "electoral-log-continuation:";
/// Prefix of the delivery IDs of approval matrix versions: `<version>:<sha256>`.
const APPROVAL_MATRIX_DELIVERY_PREFIX: &str = "approval-matrix:";
/// Prefix of the delivery IDs of monitoring configuration changes:
/// `<generation>:<sha256 of the change>`.
const MONITORING_CONFIG_DELIVERY_PREFIX: &str = "monitoring-config:";
/// Prefix of the delivery IDs of configuration package imports:
/// `<external ID>:<revision>:<manifest sha256>`.
const CONFIGURATION_PACKAGE_DELIVERY_PREFIX: &str = "configuration-package:";
/// Prefix of the delivery IDs of report manifests: `<report manifest sha256>`.
const REPORT_GENERATED_DELIVERY_PREFIX: &str = "report-generated:";
/// Prefix of the delivery IDs of admin public keys: `<user ID>:<sha256 of the
/// public key>`.
const ADMIN_PK_DELIVERY_PREFIX: &str = "admin-public-key:";

/// The delivery id of an admin's public key on the tenant's log: one per
/// account and key.
pub fn admin_pk_delivery_id(user_id: &str, pk_der_b64: &str) -> String {
    format!(
        "{ADMIN_PK_DELIVERY_PREFIX}{user_id}:{}",
        sha256_hex(pk_der_b64.as_bytes())
    )
}

fn approval_matrix_delivery_id(version: u32, sha256: &str) -> String {
    format!("{APPROVAL_MATRIX_DELIVERY_PREFIX}{version}:{sha256}")
}

fn monitoring_config_delivery_id(details: &MonitoringConfigChangeDetails) -> Result<String> {
    let change = serde_json::to_vec(details).context("Error serializing the monitoring change")?;
    Ok(format!(
        "{MONITORING_CONFIG_DELIVERY_PREFIX}{}:{}",
        details.generation,
        sha256_hex(&change)
    ))
}

fn configuration_package_delivery_id(details: &ConfigurationPackageDetails) -> String {
    format!(
        "{CONFIGURATION_PACKAGE_DELIVERY_PREFIX}{}:{}:{}",
        details.external_id, details.revision, details.manifest_sha256
    )
}

fn report_generated_delivery_id(details: &ReportGeneratedDetails) -> String {
    format!(
        "{REPORT_GENERATED_DELIVERY_PREFIX}{}",
        details.report_manifest_sha256
    )
}

/// Sign a checkpoint publication with the system key of `sd`.
pub fn sign_checkpoint(
    sd: &SigningData,
    checkpoint: &electoral_log::proofs::Checkpoint,
    reason: ElectoralLogCheckpointReason,
) -> Result<crate::postgres::electoral_log_checkpoint::PublishedCheckpoint> {
    let bytes = electoral_log::proofs::checkpoint_signing_bytes(checkpoint, reason)?;
    Ok(
        crate::postgres::electoral_log_checkpoint::PublishedCheckpoint {
            board_name: checkpoint.log_name.clone(),
            log_uid: checkpoint.log_uid,
            tree_size: i64::try_from(checkpoint.tree_size)?,
            root: hex::encode(&checkpoint.root),
            reason: reason.to_string(),
            signer_pk: sd.system_public_key()?.to_b64_string()?,
            signature: sd
                .system_sign(electoral_log::signature::Domain::Checkpoint, &bytes)?
                .to_b64_string()?,
        },
    )
}

/// A reader of the log's CSV export: the backup an event export holds, or
/// the report, which starts with a comment line naming the configuration
/// when the event was imported from a signed one.
pub fn exported_log_reader<R: std::io::Read>(
    file: R,
) -> Result<csv::Reader<std::io::BufReader<R>>> {
    csv_report_reader(file).context("Failed to read the CSV file")
}

/// The entry of a row of a CSV export of the log, under a new delivery ID.
/// The row's `statement_kind` column must name the statement its message
/// reads as: a file written by a release that numbers the statements
/// differently (one exported before the electoral log moved to PostgreSQL,
/// whose new statements come after the checkpoint statements now) would be
/// read as other statements, so it is refused.
fn csv_log_entry(row: ElectoralLogRow) -> Result<LogEntry> {
    let bytes = general_purpose::STANDARD_NO_PAD.decode(&row.data)?;
    let message = Message::record_deserialize(&bytes).map_err(|err| {
        anyhow!(
            "Row {} ({}) of the electoral-log CSV can't be read, which happens with a file \
             written by a release that numbers the statements differently: {err:?}",
            row.id,
            row.statement_kind
        )
    })?;
    let mut stored: ElectoralLogMessage = (&message).try_into()?;
    ensure!(
        stored.statement_kind == row.statement_kind,
        "Row {} of the electoral-log CSV is a {} entry but its message reads as {}: the file \
         was written by a release that numbers the statements differently and can't be imported",
        row.id,
        row.statement_kind,
        stored.statement_kind
    );
    stored.created = row.created;
    stored.message = bytes;
    Ok(LogEntry {
        delivery_id: Uuid::new_v4().to_string(),
        message: stored,
    })
}

pub struct ElectoralLog {
    pub(crate) sd: SigningData,
    pub(crate) elog_database: String,
    /// The log's scope (tenant and election event) when its constructor knows it
    /// ([`ElectoralLog::new`], `new_from_sk`, `for_voter`, `for_admin_user`): its
    /// direct posts are refused while the scope has entries waiting for the
    /// signer, so the log keeps its order
    /// ([`crate::services::electoral_log_deferral::direct_post_gate`]).
    pub(crate) scope: Option<String>,
}

pub fn flatten_election_ids(election_ids: Option<Vec<String>>) -> Option<String> {
    election_ids
        .map(|ids| {
            if ids.len() == 1 {
                Some(ids[0].clone())
            } else {
                None
            }
        })
        .flatten()
}

impl ElectoralLog {
    /// Sign the complete successful snapshot and wait for its append. This is
    /// deliberately not a queued success: the operator needs retained evidence.
    pub async fn post_readiness_verified(
        &self,
        event_id: &str,
        report: &crate::domain::readiness::ReadinessReport,
        actor: &crate::services::audit_log::AuditActor,
    ) -> Result<()> {
        let entry_id = report
            .log_entry_id
            .as_ref()
            .context("Readiness entry has no delivery identity")?;
        // Signed (with this log's signing data) only once admitted.
        self.post_built_with_delivery_id(
            |_| self.readiness_verified_message(event_id, report, actor),
            format!("readiness:{entry_id}"),
        )
        .await
    }

    /// The signed ReadinessVerified entry. It is the person's USER entry when
    /// one ran the check, and the system's otherwise, like a generated report.
    fn readiness_verified_message(
        &self,
        event_id: &str,
        report: &crate::domain::readiness::ReadinessReport,
        actor: &crate::services::audit_log::AuditActor,
    ) -> Result<Message> {
        use electoral_log::messages::statement::StatementEventType;
        ensure!(
            report.passed && report.checks.iter().all(|check| check.passed),
            "Only successful readiness checks may be recorded"
        );
        let entry_id = report
            .log_entry_id
            .as_ref()
            .context("Readiness entry has no delivery identity")?;
        let event_type = match actor.user_id {
            Some(_) => StatementEventType::USER,
            None => StatementEventType::SYSTEM,
        };
        let entry = AuditLogEntry {
            kind: AuditStatementKind::ReadinessVerified,
            event_type,
            log_type: electoral_log::messages::statement::StatementLogType::INFO,
            description: format!(
                "Readiness verified against event {}",
                report.evidence.tested.event_id
            ),
            details_json: serde_json::to_string(
                &serde_json::json!({"actor": actor, "report": report}),
            )?,
            entry_id: entry_id.clone(),
        };
        let timestamp = chrono::DateTime::parse_from_rfc3339(&report.checked_at)?.timestamp();
        Message::audit_message(
            EventIdString(event_id.into()),
            entry,
            u64::try_from(timestamp)?,
            &self.sd,
            actor.user_id.clone(),
            actor.username.clone(),
            None,
            None,
        )
    }

    #[instrument(err, name = "ElectoralLog::new")]
    pub async fn new(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id_opt: Option<&str>,
        elog_database: &str,
    ) -> Result<Self> {
        let election_event_id =
            election_event_id_opt.ok_or(anyhow!("Election event id is required"))?;

        let system = get_board_signer(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::with_signers(system.clone(), "", system),
            elog_database: elog_database.to_string(),
            scope: Some(crate::services::electoral_log_deferral::scope_key(
                tenant_id,
                election_event_id,
            )),
        })
    }

    #[instrument(skip(sender_sk), err)]
    pub async fn new_from_sk(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        elog_database: &str,
        sender_sk: &SigningKey,
    ) -> Result<Self> {
        let system = get_board_signer(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::with_signers(software(sender_sk.clone()), "", system),
            elog_database: elog_database.to_string(),
            scope: Some(crate::services::electoral_log_deferral::scope_key(
                tenant_id,
                election_event_id,
            )),
        })
    }

    /// Construct a system-authored audit message using an already loaded key.
    /// The empty sender name preserves the system identity used by `new` and
    /// `new_from_sk`; voter attribution belongs in the message's actor fields.
    pub fn for_system_with_signing_key(elog_database: &str, system_sk: &SigningKey) -> Self {
        Self {
            sd: SigningData::new(system_sk.clone(), "", system_sk.clone()),
            elog_database: elog_database.to_string(),
            scope: None,
        }
    }

    /// As [`ElectoralLog::for_system_with_signing_key`], with a board signer
    /// from [`get_board_signer`] (a software key or an external signer).
    pub fn for_system_with_signer(elog_database: &str, system: SharedSigner) -> Self {
        Self {
            sd: SigningData::with_signers(system.clone(), "", system),
            elog_database: elog_database.to_string(),
            scope: None,
        }
    }

    /// As [`ElectoralLog::for_voter_with_signing_key`], with a board signer
    /// from [`get_board_signer`].
    pub fn for_voter_with_signer(elog_database: &str, user_id: &str, system: SharedSigner) -> Self {
        Self {
            sd: SigningData::with_signers(system.clone(), user_id, system),
            elog_database: elog_database.to_string(),
            scope: None,
        }
    }

    /// Reuses an election's already loaded system signing key. This is the
    /// same signing identity as `for_voter`, without another database lookup.
    pub fn for_voter_with_signing_key(
        elog_database: &str,
        user_id: &str,
        system_sk: &SigningKey,
    ) -> Self {
        Self {
            sd: SigningData::new(system_sk.clone(), user_id, system_sk.clone()),
            elog_database: elog_database.to_string(),
            scope: None,
        }
    }

    /// Returns an electoral log whose posts will have the given voter
    /// as the signing sender, as well as the system signer.
    ///
    /// The sender signing private key is obtained from the vault.
    ///
    /// We need to pass in the log database because the vault
    /// will post a public key message if it needs to generates
    /// a signing key.
    #[instrument(skip(voter_signing_key), err)]
    pub async fn for_voter(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        event_id: &str,
        user_id: &str,
        voter_signing_key: &Option<VerificationKey>,
    ) -> Result<Self> {
        let system =
            get_board_signer(hasura_transaction, tenant_id, Some(event_id), elog_database).await?;

        Ok(ElectoralLog {
            sd: SigningData::with_signers(system.clone(), user_id, system),
            elog_database: elog_database.to_string(),
            scope: Some(crate::services::electoral_log_deferral::scope_key(
                tenant_id, event_id,
            )),
        })
    }

    /// Returns an electoral log whose posts will have the given admin
    /// user as the signing sender, as well as the system signer.
    ///
    /// The sender signing private key is obtained from the vault.
    ///
    /// We need to pass in the log database because the vault
    /// will post a public key message if it needs to generates
    /// a signing key.
    #[instrument(err, skip(hasura_transaction))]
    pub async fn for_admin_user(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        election_event_id: &str,
        user_id: &str,
        username: Option<String>,
        election_ids_vec: Option<Vec<String>>,
        user_area_id: Option<String>,
    ) -> Result<Self> {
        let election_ids = flatten_election_ids(election_ids_vec);
        let system = get_board_signer(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;

        let sk = vault::get_admin_user_signing_key(
            hasura_transaction,
            tenant_id,
            user_id,
            username,
            election_ids,
            user_area_id,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::with_signers(software(sk), "", system),
            elog_database: elog_database.to_string(),
            scope: Some(crate::services::electoral_log_deferral::scope_key(
                tenant_id,
                election_event_id,
            )),
        })
    }

    /// Posts a voter's public key
    #[instrument(err)]
    pub async fn post_voter_pk(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        event_id: &str,
        user_id: &str,
        pk_der_b64: &str,
        area_id: &str,
    ) -> Result<()> {
        let system =
            get_board_signer(hasura_transaction, tenant_id, Some(event_id), elog_database).await?;
        let sd = SigningData::with_signers(system.clone(), "", system);

        let pseudonym = hash_voter_id(&user_id)?;
        let message = Message::voter_public_key_message(
            TenantIdString(tenant_id.to_string()),
            EventIdString(event_id.to_string()),
            PseudonymHash(HashWrapper::new(pseudonym)),
            PublicKeyDerB64(pk_der_b64.to_string()),
            &sd,
            Some(user_id.to_string()),
            None, /* username */
            Some(area_id.to_string()),
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            delivery_id: Some(Uuid::new_v4().to_string()),
            election_event_id: event_id.to_string(),
            message_type: LogMessageType::Internal,
            user_id: Some(user_id.to_string()),
            username: None,
            tenant_id: tenant_id.to_string(),
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing ElectoralLogMessage")?,
            ),
            event_time_ms: None,
            details: None,
            admin_event: None,
            deferral: None,
        };

        let celery_app = try_get_celery_app().await?;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    /// Posts an admin user's public key to the tenant's log, signed with the
    /// log's system key: the key is one per tenant and signs the admin's
    /// entries in every election event and in the tenant's log. The entry's
    /// delivery id is made from the account and the key, so posting the same
    /// key again stores nothing.
    ///
    /// Callers post once the admin's key is committed (`vault`), with a
    /// `tenant_log` whose system key is committed too.
    pub async fn post_admin_pk(
        tenant_log: &TenantLog,
        tenant_id: &str,
        user_id: &str,
        username: Option<String>,
        pk_der_b64: &str,
        elections_ids: Option<String>,
        user_area_id: Option<String>,
    ) -> Result<()> {
        let elog_database = tenant_log.board.as_str();
        // Admitted for the tenant log's order before it is signed: not while
        // the tenant's own scope has entries waiting (e.g. one that arrived
        // before the tenant existed) or a batch is processing it. Refused:
        // nothing signed; the key is kept and announced by the backfill (as
        // after any failed announcement).
        let scope = crate::services::electoral_log_deferral::scope_key(tenant_id, "");
        let admission = ScopeAdmission::admit(&scope).await?;
        let system = tenant_log.system.clone();
        let sd = SigningData::with_signers(system.clone(), "", system);

        let message = Message::admin_public_key_message(
            TenantIdString(tenant_id.to_string()),
            Some(user_id.to_string()),
            username,
            PublicKeyDerB64(pk_der_b64.to_string()),
            &sd,
            elections_ids,
            user_area_id,
        )?;

        let elog = ElectoralLog {
            sd,
            elog_database: elog_database.to_string(),
            scope: None,
        };

        // Appended under the admission held above (not admitted again).
        let ret = append_admitted(
            &elog.elog_database,
            &[LogEntry {
                delivery_id: admin_pk_delivery_id(user_id, pk_der_b64),
                message: (&message).try_into()?,
            }],
        )
        .await;
        admission.end().await;

        if ret.is_err() {
            tracing::error!(
                "Unable to post public key for admin user {:?}, {:?}",
                message,
                ret
            );
        }

        ret
    }

    #[instrument(skip_all)]
    pub async fn post_cast_vote_error(
        &self,
        tenant_id: String,
        event_id: String,
        election_id: Option<String>,
        pseudonym_h: PseudonymHash,
        error: String,
        voter_ip: String,
        voter_country: String,
        voter_id: String,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<()> {
        let message = Message::cast_vote_error_message(
            EventIdString(event_id.clone()),
            ElectionIdString(election_id.clone()),
            pseudonym_h.clone(),
            CastVoteErrorString(error.clone()),
            &self.sd,
            VoterIpString(voter_ip),
            VoterCountryString(voter_country),
            Some(voter_id.clone()),
            area_id.clone(),
        );
        // Already queued and best-effort (the refusal stands whatever happens to
        // its audit, and its caller only logs a failure): while the board's
        // signer is unavailable it is queued unsigned, for the batch task to
        // sign, instead of lost. The unsigned statement keeps no IP or country.
        let message = match message {
            Ok(message) => message,
            Err(failure) if is_signer_unavailable(&failure) => {
                let statement = PendingStatementBody::CastVoteError {
                    election_id,
                    pseudonym: pseudonym_h,
                    error,
                    voter_id: voter_id.clone(),
                    area_id,
                };
                return PendingStatement::new(&tenant_id, &event_id, statement)
                    .queue()
                    .await
                    .map(|_| ());
            }
            Err(failure) => return Err(failure),
        };
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_error_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            delivery_id: Some(Uuid::new_v4().to_string()),
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            user_id: Some(voter_id),
            username: voter_username.clone(),
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing post cast vote")?,
            ),
            event_time_ms: None,
            details: None,
            admin_event: None,
            deferral: None,
        };
        let celery_app = try_get_celery_app().await?;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    #[instrument(skip_all, fields(direction = %direction, api_name = %api_name), err)]
    pub async fn post_external_api_request(
        &self,
        tenant_id: String,
        event_id: String,
        election_id: Option<String>,
        voter_id: Option<String>,
        voter_username: Option<String>,
        direction: ExtApiRequestDirection,
        api_name: ExtApiName,
        operation: String,
    ) -> Result<()> {
        let event = EventIdString(event_id.clone());
        let election = ElectionIdString(election_id);

        let message = Message::external_api_request_message(
            event,
            election,
            &self.sd,
            voter_id.clone(),
            voter_username.clone(),
            direction,
            api_name,
            operation,
        )?;

        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::external_api_request_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            delivery_id: Some(Uuid::new_v4().to_string()),
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            user_id: voter_id,
            username: voter_username,
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing ElectoralLogMessage")?,
            ),
            event_time_ms: None,
            details: None,
            admin_event: None,
            deferral: None,
        };
        let celery_app = try_get_celery_app().await?;
        celery_app
            .send_task(enqueue_electoral_log_event::new(input))
            .await?;
        Ok(())
    }

    /// Posts a third-party voter registry reconciliation run event (patch
    /// generation or applying the Sequent-side diff) — see
    /// `windmill::services::external::reconciliation`. Named for the general
    /// capability, not the specific integration (Datafix) that first needed
    /// it. `artifact` carries the JSON of old/new values applied, for a
    /// `ChangesApplied` entry (`None` for `PatchGenerated`, which has nothing
    /// to apply yet).
    #[instrument(skip(self, artifact), fields(kind = %kind), err)]
    pub async fn post_external_reconciliation(
        &self,
        event_id: String,
        kind: ExternalReconciliationKind,
        sequence: i64,
        generated_at: i64,
        input_sha256: String,
        output_sha256: Option<String>,
        artifact: Option<Vec<u8>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);

        self.post_built(|sd| {
            Message::external_reconciliation_message(
                event,
                kind,
                ExternalReconciliationSequenceString(sequence.to_string()),
                ExternalReconciliationGeneratedAtString(generated_at.to_string()),
                ExternalReconciliationInputHashString(input_sha256),
                ExternalReconciliationOutputHashString(output_sha256),
                artifact,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_results_publication_action(
        &self,
        event_id: String,
        details: ResultsPublicationDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.post_built(|sd| {
            Message::results_publication_action_message(
                EventIdString(event_id),
                details,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// Posts a new version of the election event's approval matrix, once per
    /// version and digest.
    #[instrument(skip(self))]
    pub async fn post_approval_matrix_updated(
        &self,
        event_id: String,
        version: u32,
        sha256: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let delivery_id = approval_matrix_delivery_id(version, &sha256);
        self.post_built_with_delivery_id(
            |sd| {
                Message::approval_matrix_updated_message(
                    EventIdString(event_id),
                    ApprovalMatrixVersion(version),
                    ApprovalMatrixDigestString(sha256),
                    sd,
                    user_id,
                    username,
                )
            },
            delivery_id,
        )
        .await
    }

    /// Posts a change to the election event's monitoring dashboards, once per
    /// generation and change.
    #[instrument(skip(self))]
    pub async fn post_monitoring_config_changed(
        &self,
        event_id: String,
        details: MonitoringConfigChangeDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let delivery_id = monitoring_config_delivery_id(&details)?;
        self.post_built_with_delivery_id(
            |sd| {
                Message::monitoring_config_changed_message(
                    EventIdString(event_id),
                    details,
                    sd,
                    user_id,
                    username,
                )
            },
            delivery_id,
        )
        .await
    }

    /// Posts a signed configuration package's import, once per package
    /// revision and manifest.
    #[instrument(skip(self))]
    pub async fn post_configuration_package(
        &self,
        event_id: String,
        details: ConfigurationPackageImportDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let delivery_id = configuration_package_delivery_id(&details.package);
        self.post_built_with_delivery_id(
            |sd| {
                Message::configuration_package_with_content_hash_message(
                    EventIdString(event_id),
                    details,
                    sd,
                    user_id,
                    username,
                )
            },
            delivery_id,
        )
        .await
    }

    /// Posts the hash manifest of a generated report, once per manifest.
    #[instrument(skip(self))]
    pub async fn post_report_generated(
        &self,
        event_id: String,
        details: ReportGeneratedDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let delivery_id = report_generated_delivery_id(&details);
        self.post_built_with_delivery_id(
            |sd| {
                Message::report_generated_message(
                    EventIdString(event_id),
                    details,
                    sd,
                    user_id,
                    username,
                )
            },
            delivery_id,
        )
        .await
    }

    /// Posts a publication. For an event imported from a signed
    /// configuration package the entry carries `configuration`: the
    /// manifest SHA-256 and the digest of each design published.
    #[instrument(skip(self))]
    pub async fn post_election_published(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        ballot_pub_id: String,
        configuration: Option<PublishedConfiguration>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        // Signed (with this log's signing data) only once admitted.
        self.post_built(|_| {
            self.election_published_message(
                event_id,
                election_ids_vec,
                ballot_pub_id,
                configuration,
                user_id,
                username,
            )
        })
        .await
    }

    fn election_published_message(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        ballot_pub_id: String,
        configuration: Option<PublishedConfiguration>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Message> {
        Message::election_published_message(
            EventIdString(event_id),
            ElectionIdString(flatten_election_ids(election_ids_vec)),
            BallotPublicationIdString(ballot_pub_id),
            configuration,
            &self.sd,
            user_id,
            username,
        )
    }

    #[instrument(skip(self))]
    pub async fn post_election_open(
        &self,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));
        self.post_built(|sd| {
            Message::election_open_message(
                event,
                election,
                elections_ids,
                voting_channel,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_election_pause(
        &self,
        event_id: String,
        election_id: Option<String>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        self.post_built(|sd| {
            Message::election_pause_message(event, election, voting_channel, sd, user_id, username)
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_election_close(
        &self,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        self.post_built(|sd| {
            Message::election_close_message(
                event,
                election,
                elections_ids,
                voting_channel,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    #[instrument(skip_all)]
    pub async fn post_keycloak_event(
        &self,
        event_id: String,
        event_type: String,
        error_message: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let error_message = ErrorMessageString(crate::services::privacy_signin::safe_error_text(
            &error_message,
        ));
        let event_type = KeycloakEventTypeString(event_type);
        self.post_built(|sd| {
            Message::keycloak_user_event(
                event,
                event_type,
                error_message,
                user_id,
                username,
                sd,
                None,
            )
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_keygen(
        &self,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);

        self.post_built(|sd| Message::keygen_message(event, sd, user_id, username, election_id))
            .await
    }

    #[instrument(skip(self))]
    pub async fn post_key_insertion_start(
        &self,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_ids_vec: Option<Vec<String>>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);

        self.post_built(|sd| {
            Message::key_insertion_start(event, sd, user_id, username, election_ids)
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_key_insertion(
        &self,
        event_id: String,
        trustee_name: String,
        user_id: Option<String>,
        username: Option<String>,
        election_ids_vec: Option<Vec<String>>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let trustee_name = TrusteeNameString(trustee_name);
        let election_ids = flatten_election_ids(election_ids_vec);

        self.post_built(|sd| {
            Message::key_insertion_message(event, trustee_name, sd, user_id, username, election_ids)
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_open(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        self.post_built(|sd| Message::tally_open_message(event, election, sd, user_id, username))
            .await
    }

    #[instrument(skip(self))]
    pub(crate) async fn post_tally_close(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        self.post_built(|sd| Message::tally_close_message(event, election, sd, user_id, username))
            .await
    }

    #[instrument(skip(self))]
    pub async fn post_send_template(
        &self,
        message: Option<String>,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);

        self.post_built(|sd| {
            Message::send_template(event, election, sd, user_id, username, message, area_id)
                .context("Error sending template")
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_resumed_with_resolution(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        self.post_built(|sd| {
            Message::tally_resumed_with_resolution(event, election, resolution_ids, sd)
                .context("Error posting tally resumed with resolution")
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_paused_pending_resolution(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        self.post_built(|sd| {
            Message::tally_paused_pending_resolutions(event, election, resolution_ids, sd)
                .context("Error posting tally paused pending resolution")
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_tie_resolved(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);
        let contest = ContestIdString(contest_id);

        self.post_built(|sd| {
            Message::tally_tie_resolved(
                event,
                election,
                contest,
                resolution_id,
                sd,
                user_id,
                username,
            )
            .context("Error posting tally tie resolved")
        })
        .await
    }

    /// Posts that the tie-break records `superseded` of `contest_id` were set
    /// aside: by the revision of the records `by`, or, with `by` empty, because
    /// the tally's rerun no longer came to their ties.
    // The statement's fields and the actor, as the other tie-break posts take them.
    #[allow(clippy::too_many_arguments)]
    #[instrument(skip(self))]
    pub async fn post_tally_tie_resolutions_superseded(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        contest_id: String,
        superseded: Vec<String>,
        by: Vec<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);
        let contest = ContestIdString(contest_id);

        self.post_built(|sd| {
            Message::tally_tie_resolutions_superseded(
                event, election, contest, superseded, by, sd, user_id, username,
            )
            .context("Error posting tally tie resolutions superseded")
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_tally_tie_resolution_updated(
        &self,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);
        let contest = ContestIdString(contest_id);

        self.post_built(|sd| {
            Message::tally_tie_resolution_updated(
                event,
                election,
                contest,
                resolution_id,
                sd,
                user_id,
                username,
            )
            .context("Error posting tally tie resolution updated")
        })
        .await
    }

    #[instrument(skip(self))]
    pub async fn post_certificate_auth_event(
        &self,
        event_id: String,
        action: CertificateAuthEventAction,
        subject_dns: Vec<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        self.post_built(|sd| {
            Message::certificate_auth_event_message(
                event,
                action,
                subject_dns,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// Publish a signed checkpoint of this event's electoral log.
    ///
    /// The checkpoint is stored in the Hasura database, outside the electoral-log
    /// database, on its own connection so a caller's transaction is never aborted by
    /// it, and a statement recording it is appended to the log once per log size.
    #[instrument(skip(self), err)]
    pub async fn publish_checkpoint(
        &self,
        tenant_id: &str,
        election_event_id: &str,
        reason: ElectoralLogCheckpointReason,
    ) -> Result<electoral_log::proofs::Checkpoint> {
        let checkpoint = crate::services::electoral_log_board::get_event_store(election_event_id)
            .await?
            .journal()
            .checkpoint(&self.elog_database)
            .await?;
        let published = sign_checkpoint(&self.sd, &checkpoint, reason)?;
        // Copy first, so that with the `required` policy nothing is published without
        // its write-once copy.
        store_checkpoint_copy(
            &CheckpointCopyConfig::from_env()?,
            tenant_id,
            election_event_id,
            &published,
        )
        .await?;
        let mut hasura_db_client = get_hasura_pool()
            .await
            .get()
            .await
            .context("Error acquiring hasura connection")?;
        let hasura_transaction = hasura_db_client.transaction().await?;
        let stored = crate::postgres::electoral_log_checkpoint::insert_electoral_log_checkpoint(
            &hasura_transaction,
            tenant_id,
            election_event_id,
            &published,
        )
        .await?;
        ensure!(
            stored.root == published.root,
            "A different checkpoint was already published at size {}: the log may have been \
             rolled back or forked",
            checkpoint.tree_size
        );
        hasura_transaction.commit().await?;
        // Record the stored publication in the log. The delivery ID is fixed per log size,
        // so publishing the same size again, or retrying, records it once. Refused for
        // the log's order (or failed), the record is not lost: the checkpoint is stored,
        // and `record_missing_checkpoints` records it later (signed only when admitted).
        let reason = stored
            .reason
            .parse()
            .with_context(|| format!("Unknown checkpoint reason {}", stored.reason))?;
        self.post_checkpoint_record(
            election_event_id,
            &checkpoint.log_uid.hyphenated().to_string(),
            checkpoint.tree_size,
            &published.root,
            reason,
        )
        .await
        .context("The checkpoint was stored but could not be recorded in the log yet")?;
        Ok(checkpoint)
    }

    /// Records a stored checkpoint in the log, once per log size (fixed delivery
    /// ID), signed only once the record is admitted for the log's order.
    pub async fn post_checkpoint_record(
        &self,
        election_event_id: &str,
        log_uid: &str,
        tree_size: u64,
        root: &str,
        reason: ElectoralLogCheckpointReason,
    ) -> Result<()> {
        self.post_built_with_delivery_id(
            |sd| {
                Message::electoral_log_checkpoint_message(
                    EventIdString(election_event_id.to_string()),
                    ElectoralLogCheckpointV2 {
                        log_uid: log_uid.to_string(),
                        tree_size,
                        root: root.to_string(),
                        reason,
                    },
                    sd,
                )
            },
            format!("{CHECKPOINT_DELIVERY_PREFIX}{log_uid}:{tree_size}"),
        )
        .await
    }

    /// Record that this board continues a log, whose last checkpoint is `previous`,
    /// as an imported event's board continues the board of the event it was exported
    /// from. Recorded once per previous log.
    #[instrument(skip(self), err)]
    pub async fn post_continuation(
        &self,
        election_event_id: &str,
        previous: &electoral_log::proofs::Checkpoint,
    ) -> Result<()> {
        self.post_built_with_delivery_id(
            |sd| {
                Message::electoral_log_continuation_message(
                    EventIdString(election_event_id.to_string()),
                    ElectoralLogContinuation {
                        previous_log_name: previous.log_name.clone(),
                        previous_log_uid: previous.log_uid.hyphenated().to_string(),
                        tree_size: previous.tree_size,
                        root: hex::encode(&previous.root),
                    },
                    sd,
                )
            },
            format!("{CONTINUATION_DELIVERY_PREFIX}{}", previous.log_uid),
        )
        .await
    }

    #[instrument(skip(self), err)]
    async fn post(&self, message: &Message) -> Result<()> {
        self.post_with_delivery_id(message, Uuid::new_v4().to_string())
            .await
    }

    /// Posts the message `build` makes, signed only once the post is admitted
    /// for its log's order (`ScopeAdmission`): a refused post signs nothing.
    async fn post_built<F>(&self, build: F) -> Result<()>
    where
        F: FnOnce(&SigningData) -> Result<Message>,
    {
        self.post_built_with_delivery_id(build, Uuid::new_v4().to_string())
            .await
    }

    /// [`Self::post_built`] under a delivery ID; a repeated delivery ID appends nothing.
    async fn post_built_with_delivery_id<F>(&self, build: F, delivery_id: String) -> Result<()>
    where
        F: FnOnce(&SigningData) -> Result<Message>,
    {
        // Without its scope a post can't be kept in order: refused before signing.
        let scope = self.scope.as_deref().ok_or_else(|| {
            anyhow!("An electoral-log post without its log's scope is refused (it could not keep the log's order)")
        })?;
        let admission = ScopeAdmission::admit(scope).await?;
        let message = build(&self.sd)?;
        let ms = vec![LogEntry {
            delivery_id,
            message: (&message).try_into()?,
        }];
        let appended = append_admitted(&self.elog_database, &ms).await;
        admission.end().await;
        appended
    }

    /// Append a message under a delivery ID; a repeated delivery ID appends nothing.
    #[instrument(skip(self, message), err)]
    async fn post_with_delivery_id(&self, message: &Message, delivery_id: String) -> Result<()> {
        let board_message: ElectoralLogMessage = message.try_into()?;
        let ms = vec![LogEntry {
            delivery_id,
            message: board_message,
        }];

        append_gated(self.scope.as_deref(), &self.elog_database, &ms).await
    }

    /// Builds a keycloak event message and returns the resulting ElectoralLogMessage.
    pub fn build_keycloak_event_message(
        &self,
        event_id: String,
        event_type: String,
        error_message: String,
        user_id: Option<String>,
        username: Option<String>,
        area_id: Option<String>,
    ) -> Result<ElectoralLogMessage> {
        let event = EventIdString(event_id);
        let error_message = ErrorMessageString(crate::services::privacy_signin::safe_error_text(
            &error_message,
        ));
        let event_type = KeycloakEventTypeString(event_type);
        let message = &Message::keycloak_user_event(
            event,
            event_type,
            error_message,
            user_id,
            username,
            &self.sd,
            area_id,
        )?;
        let board_message: ElectoralLogMessage = message.try_into()?;
        Ok(board_message)
    }

    /// The entry naming the ballots discarded when `admin` disabled the voter,
    /// signed by this log's sender. The caller appends it in the transaction of the
    /// discard, so that both commit or roll back together.
    pub fn voter_ballots_discard_entry(
        &self,
        election_event_id: &str,
        voter_id: &str,
        voter_username: Option<&str>,
        admin: &ElectoralLogAdminContext,
        cast_vote_ids: &[String],
    ) -> Result<LogEntry> {
        self.build_keycloak_event_message(
            election_event_id.to_string(),
            VOTER_BALLOTS_DISCARD_EVENT_TYPE.to_string(),
            voter_ballots_discard_body(voter_id, voter_username, admin, cast_vote_ids),
            Some(voter_id.to_string()),
            voter_username.map(str::to_string),
            None,
        )
        .map(|message| LogEntry {
            delivery_id: format!("{VOTER_BALLOTS_DISCARD_DELIVERY_PREFIX}{}", Uuid::new_v4()),
            message,
        })
        .context("Failed to build the voter ballot-discard electoral-log entry")
    }

    /// Builds a send-template message and returns the resulting ElectoralLogMessage.
    pub fn build_send_template_message(
        &self,
        message_body: Option<String>,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<ElectoralLogMessage> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);
        let message = &Message::send_template(
            event,
            election,
            &self.sd,
            user_id,
            username,
            message_body,
            area_id,
        )
        .context("Error creating send template message")?;
        let board_message: ElectoralLogMessage = message.try_into()?;
        Ok(board_message)
    }

    #[instrument(skip(self))]
    pub async fn import_from_csv(&self, logs_file: &NamedTempFile) -> Result<()> {
        let mut reader = exported_log_reader(logs_file)?;
        let mut entries = reader
            .deserialize::<ElectoralLogRow>()
            .map(|row| csv_log_entry(row.context("Failed to read electoral-log CSV row")?));
        // A restore of records already signed (nothing is signed here), still
        // admitted for the log's order and held until it is done, like any
        // other append: never while the log has entries waiting or a batch is
        // processing it. Refused: the import fails visibly and can be run again.
        let scope = self.scope.as_deref().ok_or_else(|| {
            anyhow!("An electoral-log import without its log's scope is refused (it could not keep the log's order)")
        })?;
        let admission = ScopeAdmission::admit(scope).await?;
        let imported = get_board_client()
            .await?
            .append_iter(&self.elog_database, &mut entries)
            .await;
        admission.end().await;
        imported?;
        Ok(())
    }
}

// Fields accepted by the electoral-log API
#[derive(Debug, Deserialize, Hash, PartialEq, Eq, EnumString, Display, Clone)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum OrderField {
    Id,
    Created,
    StatementTimestamp,
    StatementKind,
    Message,
    UserId,
    Username,
    BallotId,
    SenderPk,
    LogType,
    EventType,
    Description,
    Version,
    /// Filter only (never a column or a sort key): the first minute of an
    /// inclusive range of `created` (RFC 3339 instant).
    CreatedFrom,
    /// Filter only: the last minute of an inclusive range of `created`.
    CreatedTo,
    /// Filter only: the first minute of a range of `statement_timestamp`.
    StatementTimestampFrom,
    /// Filter only: the last minute of a range of `statement_timestamp`.
    StatementTimestampTo,
    /// Filter only: messages sent to voters on this channel (any case).
    Channel,
    /// Filter only: messages sent to voters with this attempt outcome.
    Outcome,
    /// Filter only: entries whose message holds this reference code, such
    /// as the Scanovate attempt id a voter's error page shows.
    Reference,
}

impl OrderField {
    /// The range keys filter a column but aren't one, so they never sort.
    pub fn is_column(&self) -> bool {
        !matches!(
            self,
            OrderField::CreatedFrom
                | OrderField::CreatedTo
                | OrderField::StatementTimestampFrom
                | OrderField::StatementTimestampTo
                | OrderField::Channel
                | OrderField::Outcome
                | OrderField::Reference
        )
    }
}

/// The longest reference code the Logs tab searches for.
pub const MAX_REFERENCE_LENGTH: usize = 64;

/// A reference code to search the messages for, trimmed: letters, digits
/// and `-`, at most `MAX_REFERENCE_LENGTH` long. `None` when empty.
pub fn normalize_reference_filter(value: &str) -> Result<Option<String>> {
    let reference = value.trim();
    if reference.is_empty() {
        return Ok(None);
    }
    ensure!(
        reference.len() <= MAX_REFERENCE_LENGTH
            && reference
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-'),
        "Incorrect reference code: it must be letters, digits and '-', at most {MAX_REFERENCE_LENGTH}"
    );
    Ok(Some(reference.to_string()))
}

/// The start of the minute of a Unix time in seconds. Every zone's offset is
/// a whole number of minutes, so a minute is the same in every zone.
fn minute_start(ts: i64) -> i64 {
    ts - ts.rem_euclid(60)
}

/// Unix seconds of an RFC 3339 instant.
fn parse_instant(value: &str) -> Result<i64> {
    let datetime = ISO8601::to_date_utc(value)
        .map_err(|err| anyhow!("Failed to parse timestamp {value:?}: {err:?}"))?;
    Ok(datetime.timestamp())
}

/// A range of instants inclusive to the minute at both ends: `from` and `to`
/// are RFC 3339 instants (the Admin Portal turns the wall times it shows in
/// the chosen zone into instants), and a time is inside when it falls in or
/// after `from`'s minute and in or before `to`'s minute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinuteRange {
    /// The first second inside, if bounded.
    pub start: Option<i64>,
    /// The first second after the range, if bounded.
    pub end: Option<i64>,
}

impl MinuteRange {
    pub fn parse(from: Option<&str>, to: Option<&str>) -> Result<Self> {
        let bound = |value: Option<&str>| -> Result<Option<i64>> {
            value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(parse_instant)
                .transpose()
        };
        Ok(MinuteRange {
            start: bound(from)?.map(minute_start),
            end: bound(to)?.map(|ts| minute_start(ts) + 60),
        })
    }

    /// The minute of one instant (the single-value filter).
    pub fn minute_of(value: &str) -> Result<Self> {
        Self::parse(Some(value), Some(value))
    }

    pub fn contains(&self, ts: i64) -> bool {
        self.start.map_or(true, |start| start <= ts) && self.end.map_or(true, |end| ts < end)
    }

    pub fn is_unbounded(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }

    /// The range as filters of `column`.
    pub fn filters(&self, column: NumberColumn) -> impl Iterator<Item = Filter> {
        let start = self
            .start
            .map(|start| Filter::Number(column, NumberComparison::GreaterThanOrEqual, start));
        let end = self
            .end
            .map(|end| Filter::Number(column, NumberComparison::LessThan, end));
        start.into_iter().chain(end)
    }
}

/// The log a request reads: one election event's, or the tenant's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogOf<'a> {
    Event(&'a str),
    Tenant,
}

/// An absent or `null` text as the empty one.
fn text_or_empty<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Deserialize, Debug, Default, Clone)]
pub struct GetElectoralLogBody {
    pub tenant_id: String,
    /// Empty, absent or `null` for the tenant's log.
    #[serde(default, deserialize_with = "text_or_empty")]
    pub election_event_id: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub filter: Option<HashMap<OrderField, String>>,
    pub order_by: Option<HashMap<OrderField, OrderDirection>>,
    pub election_id: Option<String>,
    pub area_ids: Option<Vec<String>>,
    pub only_with_user: Option<bool>,
    pub statement_kind: Option<StatementType>,
    /// Elections whose rows may be listed, besides rows of no election. The
    /// server sets it from the caller's permission labels; `None` lists the
    /// rows of every election.
    #[serde(skip)]
    pub permitted_election_ids: Option<Vec<String>>,
    /// Only messages sent to voters, of this channel and outcome, such as
    /// the failed WhatsApp messages the event tab links to. Also given as
    /// the `channel` and `outcome` keys of `filter`.
    #[serde(default)]
    pub communications: Option<CommunicationsFilter>,
}

impl GetElectoralLogBody {
    /// The log the request reads.
    pub fn log(&self) -> LogOf<'_> {
        match self.election_event_id.trim() {
            "" => LogOf::Tenant,
            event => LogOf::Event(event),
        }
    }

    /// The board of the log the request reads.
    pub fn board(&self) -> Result<String> {
        let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
        Ok(match self.log() {
            LogOf::Event(event) => get_event_board(&self.tenant_id, event, &slug),
            LogOf::Tenant => get_tenant_board(&self.tenant_id, &slug),
        })
    }

    /// The communications filter, from `communications` or from the
    /// `channel` and `outcome` keys of `filter`.
    pub fn communications_filter(&self) -> Option<CommunicationsFilter> {
        let from_filter = |field: OrderField| {
            self.filter
                .as_ref()
                .and_then(|filter| filter.get(&field))
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let channel = from_filter(OrderField::Channel);
        let outcome = from_filter(OrderField::Outcome);
        match (&self.communications, channel, outcome) {
            (Some(filter), None, None) => Some(filter.clone()),
            (given, channel, outcome) if channel.is_some() || outcome.is_some() => {
                let given = given.clone().unwrap_or_default();
                Some(CommunicationsFilter {
                    channel: channel.or(given.channel),
                    outcome: outcome.or(given.outcome),
                })
            }
            _ => None,
        }
    }
}

/// Selects `SendCommunications` entries by the ledger's current state of
/// the message they logged (see `list_communications`).
#[derive(Deserialize, Debug, Default, Clone, PartialEq, Eq)]
pub struct CommunicationsFilter {
    /// A channel, in any case (`WHATSAPP` or `whatsapp`), or `none` for
    /// messages recorded without a channel ("No contact channel").
    pub channel: Option<String>,
    /// The message's current outcome: `QUEUED`, `ACCEPTED`, `DELIVERED`,
    /// `FAILED`, `UNKNOWN` (not yet Unresolved) or `UNRESOLVED`.
    pub outcome: Option<String>,
}

impl GetElectoralLogBody {
    fn as_query(&self) -> Result<LogQuery> {
        self.as_query_within(&PgConfig::from_env()?)
    }

    fn as_query_within(&self, limits: &PgConfig) -> Result<LogQuery> {
        let mut query = LogQuery {
            limit: self
                .limit
                .unwrap_or(limits.default_sql_limit.into())
                .min(limits.low_sql_limit.into()),
            offset: self.offset.unwrap_or(0).max(0),
            only_with_user: self.only_with_user.unwrap_or(false),
            ..LogQuery::default()
        };
        if let Some(filters) = &self.filter {
            for (field, value) in filters {
                match field {
                    OrderField::Id => query.filters.push(Filter::Number(
                        NumberColumn::Id,
                        NumberComparison::Equal,
                        value.parse()?,
                    )),
                    OrderField::SenderPk
                    | OrderField::UserId
                    | OrderField::Username
                    | OrderField::BallotId
                    | OrderField::StatementKind
                    | OrderField::Version => {
                        query.filters.push(Filter::Text(
                            field.to_string().parse()?,
                            SqlCompOperators::Like,
                            value.clone(),
                        ));
                    }
                    // A single value means its minute.
                    OrderField::Created => query
                        .filters
                        .extend(MinuteRange::minute_of(value)?.filters(NumberColumn::Created)),
                    OrderField::StatementTimestamp => query.filters.extend(
                        MinuteRange::minute_of(value)?.filters(NumberColumn::StatementTimestamp),
                    ),
                    OrderField::CreatedFrom => query.filters.extend(
                        MinuteRange::parse(Some(value), None)?.filters(NumberColumn::Created),
                    ),
                    OrderField::CreatedTo => query.filters.extend(
                        MinuteRange::parse(None, Some(value))?.filters(NumberColumn::Created),
                    ),
                    OrderField::StatementTimestampFrom => query.filters.extend(
                        MinuteRange::parse(Some(value), None)?
                            .filters(NumberColumn::StatementTimestamp),
                    ),
                    OrderField::StatementTimestampTo => query.filters.extend(
                        MinuteRange::parse(None, Some(value))?
                            .filters(NumberColumn::StatementTimestamp),
                    ),
                    // Matched on the decoded message (`CommunicationsFilter`).
                    OrderField::Channel | OrderField::Outcome => {}
                    // The statement's own types, matched whole in any case.
                    OrderField::EventType | OrderField::LogType => {
                        let wanted = value.trim().to_uppercase();
                        if !wanted.is_empty() {
                            query.filters.push(Filter::Text(
                                field.to_string().parse()?,
                                SqlCompOperators::Equal,
                                wanted,
                            ));
                        }
                    }
                    OrderField::Reference => {
                        if let Some(reference) = normalize_reference_filter(value)? {
                            query.filters.push(Filter::MessageContains(reference));
                        }
                    }
                    OrderField::Description | OrderField::Message => {}
                }
            }
        }
        if self.election_id.is_some() || self.area_ids.is_some() {
            query.visibility = Some(LogVisibility {
                election_id: self.election_id.clone(),
                area_ids: self.area_ids.clone().unwrap_or_default(),
            });
        }
        if let Some(election_ids) = &self.permitted_election_ids {
            query
                .filters
                .push(Filter::ElectionScope(election_ids.clone()));
        }
        if let Some(kind) = &self.statement_kind {
            query.filters.push(Filter::Text(
                ElectoralLogVarCharColumn::StatementKind,
                SqlCompOperators::Equal,
                kind.to_string(),
            ));
        }
        let mut order: Vec<_> = self
            .order_by
            .iter()
            .flatten()
            .filter(|(field, _)| field.is_column())
            .map(|(field, direction)| (field.to_string(), direction.to_string()))
            .collect();
        if !order.is_empty() {
            order.sort();
            query.order = order
                .into_iter()
                .map(|(field, direction)| Ok((field.parse()?, direction.parse()?)))
                .collect::<Result<_>>()?;
        }
        query.validate()?;
        Ok(query)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ElectoralLogRow {
    pub id: i64,
    pub created: i64,
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub message: String,
    pub data: String,
    pub user_id: Option<String>,
    pub username: Option<String>,
}
#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct StatementHeadDataString {
    pub event: String,
    pub kind: String,
    pub timestamp: i64,
    pub event_type: String,
    pub log_type: String,
    pub description: String,
}

impl ElectoralLogRow {
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn created(&self) -> i64 {
        self.created
    }

    pub fn statement_timestamp(&self) -> i64 {
        self.statement_timestamp
    }

    pub fn statement_kind(&self) -> &str {
        &self.statement_kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn user_id(&self) -> Option<&str> {
        self.user_id.as_ref().map(|s| s.as_str())
    }

    pub fn username(&self) -> Option<&str> {
        self.username.as_ref().map(|s| s.as_str())
    }

    pub fn statement_head_data(&self) -> Result<StatementHeadDataString> {
        let message: serde_json::Value = deserialize_str(&self.message).map_err(|err| {
            anyhow!(format!(
                "{:?}, Failed to parse message: {}",
                err, self.message
            ))
        })?;

        let Some(statement) = message.get("statement") else {
            return Err(anyhow!(
                "Failed to get statement from message: {}",
                self.message
            ));
        };

        let Some(head) = statement.get("head") else {
            return Err(anyhow!(
                "Failed to get head from statement: {}",
                self.message
            ));
        };

        let data: StatementHeadDataString = deserialize_value(head.clone())
            .map_err(|err| anyhow!(format!("{:?}, Failed to parse head: {}", err, head)))?;

        Ok(data)
    }
}

impl TryFrom<ElectoralLogMessage> for ElectoralLogRow {
    type Error = anyhow::Error;

    fn try_from(elog_msg: ElectoralLogMessage) -> Result<Self, Self::Error> {
        let serialized = general_purpose::STANDARD_NO_PAD.encode(elog_msg.message.clone());
        let deserialized_message = Message::record_deserialize(&elog_msg.message)
            .map_err(|e| anyhow!("Error deserializing message: {e:?}"))?;

        Ok(ElectoralLogRow {
            id: elog_msg.id,
            created: elog_msg.created,
            statement_timestamp: elog_msg.statement_timestamp,
            statement_kind: elog_msg.statement_kind.clone(),
            message: serde_json::to_string_pretty(&deserialized_message)
                .with_context(|| "Error serializing message to json")?,
            data: serialized,
            user_id: elog_msg.user_id.clone(),
            username: elog_msg.username.clone(),
        })
    }
}

/// A cast vote as voters see it in the ballot locator. It carries nothing that
/// identifies the voter: no username, IP address, country or signed message.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
pub struct CastVoteEntry {
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub ballot_id: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct CastVoteMessagesOutput {
    pub list: Vec<CastVoteEntry>,
    pub total: usize,
}

impl CastVoteEntry {
    pub fn from_elog_message(entry: &ElectoralLogMessage) -> Self {
        CastVoteEntry {
            statement_timestamp: entry.statement_timestamp,
            statement_kind: StatementType::CastVote.to_string(),
            ballot_id: entry.ballot_id.clone().unwrap_or_default(),
        }
    }
}

/// Fields voters can sort the ballot locator by.
pub const CAST_VOTE_ORDER_FIELDS: [OrderField; 4] = [
    OrderField::Id,
    OrderField::StatementTimestamp,
    OrderField::StatementKind,
    OrderField::BallotId,
];

/// Refuses a ballot-locator sort by a field voters cannot see, such as the
/// username.
pub fn check_cast_vote_order_by(
    order_by: Option<&HashMap<OrderField, OrderDirection>>,
) -> Result<()> {
    let mut refused: Vec<String> = order_by
        .into_iter()
        .flat_map(HashMap::keys)
        .filter(|field| !CAST_VOTE_ORDER_FIELDS.contains(field))
        .map(ToString::to_string)
        .collect();
    refused.sort();
    ensure!(
        refused.is_empty(),
        "Cast votes cannot be sorted by {}",
        refused.join(", ")
    );
    Ok(())
}

/// At most this many `SendCommunications` entries are read for one page of
/// a communications filter, so a page view costs a bounded amount whatever
/// the event's size.
pub const COMMUNICATIONS_SCAN_LIMIT: usize = 20_000;

impl CommunicationsFilter {
    /// The ledger channel this filter asks for: a channel in any case, or
    /// `none` for messages recorded without a channel ("No contact
    /// channel").
    pub fn ledger_channel(&self) -> Result<ChannelFilter> {
        match self.channel.as_deref().map(str::trim) {
            None | Some("") => Ok(ChannelFilter::Any),
            Some(channel) if channel.eq_ignore_ascii_case("none") => Ok(ChannelFilter::NoChannel),
            Some(channel) => Ok(ChannelFilter::Channel(
                channel
                    .to_uppercase()
                    .parse::<MessageChannel>()
                    .map_err(|_| anyhow!("unknown channel {channel}"))?,
            )),
        }
    }

    /// The ledger row a `SendCommunications` entry logged (`message_id`).
    pub fn message_id_of(row: &ElectoralLogRow) -> Option<String> {
        let message = serde_json::from_str::<serde_json::Value>(&row.message).ok()?;
        let body = message["statement"]["body"]["SendCommunications"].as_str()?;
        let body = serde_json::from_str::<serde_json::Value>(body).ok()?;
        body["message_id"].as_str().map(str::to_string)
    }
}

/// The entries matching a communications filter, by the ledger's
/// **current** state: the latest attempt of each message of the event on
/// the channel and with the outcome asked for (as the event tab counts
/// them), matched to its entry through `message_id`. The total is the
/// number of such messages, the event tab's count. Entries are read a page
/// at a time, at most [`COMMUNICATIONS_SCAN_LIMIT`], and only until the
/// requested page is filled. Entries without a `message_id` (the first
/// release's) don't match.
async fn list_communications(
    input: GetElectoralLogBody,
    filter: CommunicationsFilter,
) -> Result<DataList<ElectoralLogRow>> {
    let tenant_id = uuid::Uuid::parse_str(&input.tenant_id)?;
    let event_id = uuid::Uuid::parse_str(&input.election_event_id)?;
    let channel = filter.ledger_channel()?;
    let outcome = filter
        .outcome
        .as_deref()
        .map(str::trim)
        .filter(|outcome| !outcome.is_empty());
    let wanted: std::collections::HashSet<String> = {
        let mut client = get_hasura_pool().await.get().await?;
        let tx = client.transaction().await?;
        let ids = latest_attempt_ids(
            &tx,
            &tenant_id,
            &event_id,
            channel,
            outcome,
            chrono::Utc::now() - chrono::Duration::hours(UNRESOLVED_AFTER_HOURS),
        )
        .await?;
        tx.commit().await?;
        ids.into_iter().map(|id| id.to_string()).collect()
    };
    let total = i64::try_from(wanted.len())?;
    let page = i64::from(PgConfig::from_env()?.low_sql_limit);
    let wanted_offset = usize::try_from(input.offset.unwrap_or(0).max(0))?;
    let wanted_limit = usize::try_from(
        input
            .limit
            .unwrap_or(PgConfig::from_env()?.default_sql_limit.into())
            .max(0),
    )?;
    let mut matches = vec![];
    let mut offset = 0;
    let mut scanned = 0;
    while !wanted.is_empty()
        && matches.len() < wanted_offset + wanted_limit
        && scanned < COMMUNICATIONS_SCAN_LIMIT
    {
        let batch = Box::pin(list_electoral_log(GetElectoralLogBody {
            statement_kind: Some(StatementType::SendCommunications),
            communications: None,
            filter: input.filter.clone().map(|mut filter| {
                filter.remove(&OrderField::Channel);
                filter.remove(&OrderField::Outcome);
                filter
            }),
            limit: Some(page),
            offset: Some(offset),
            ..input.clone()
        }))
        .await?;
        let read = batch.items.len();
        scanned += read;
        matches.extend(batch.items.into_iter().filter(|row| {
            CommunicationsFilter::message_id_of(row).is_some_and(|id| wanted.contains(&id))
        }));
        if (read as i64) < page {
            break;
        }
        offset += page;
    }
    if scanned >= COMMUNICATIONS_SCAN_LIMIT {
        warn!(scanned, "communications filter stopped at its scan limit");
    }
    Ok(DataList {
        items: matches
            .into_iter()
            .skip(wanted_offset)
            .take(wanted_limit)
            .collect(),
        total: TotalAggregate {
            aggregate: Aggregate { count: total },
        },
    })
}

#[instrument(skip_all)]
pub async fn list_electoral_log(input: GetElectoralLogBody) -> Result<DataList<ElectoralLogRow>> {
    if let Some(filter) = input.communications_filter() {
        return list_communications(input, filter).await;
    }
    let client = get_board_client().await?;
    let board = input.board()?;
    let query = input.as_query()?;
    let items = client
        .query(&board, &query)
        .await?
        .into_iter()
        .map(ElectoralLogRow::try_from)
        .collect::<Result<Vec<_>>>()?;
    let count = client.count(&board, &query).await?;
    Ok(DataList {
        items,
        total: TotalAggregate {
            aggregate: Aggregate { count },
        },
    })
}

#[instrument(skip_all)]
pub fn get_cols_match_count_and_select(
    election_id: &str,
    user_id: &str,
    ballot_id_filter: &str,
) -> (WhereClauseBTreeMap, WhereClauseBTreeMap) {
    let cols_match_count = BTreeMap::from([
        (
            ElectoralLogVarCharColumn::StatementKind,
            (SqlCompOperators::Equal, StatementType::CastVote.to_string()),
        ),
        (
            ElectoralLogVarCharColumn::ElectionId,
            (SqlCompOperators::Equal, election_id.to_string()),
        ),
    ]);
    let mut cols_match_select = cols_match_count.clone();
    // Restrict the SQL query to user_id and ballot_id in case of filtering
    if !ballot_id_filter.is_empty() {
        cols_match_select.insert(
            ElectoralLogVarCharColumn::UserId,
            (SqlCompOperators::Equal, user_id.to_string()),
        );
        // A hex filter holds no LIKE wildcards: this matches a prefix.
        cols_match_select.insert(
            ElectoralLogVarCharColumn::BallotId,
            (SqlCompOperators::Like, format!("{ballot_id_filter}%")),
        );
    }

    (cols_match_count, cols_match_select)
}

/// Lowercases a Ballot ID prefix and checks that it is an even number of hex
/// characters, no longer than a Ballot ID.
pub fn normalize_ballot_id_filter(ballot_id_filter: &str) -> Result<String> {
    let ballot_id_filter = ballot_id_filter.trim().to_ascii_lowercase();
    ensure!(
        ballot_id_filter.len() % 2 == 0
            && ballot_id_filter.len() <= BALLOT_ID_LENGTH_CHARS
            && ballot_id_filter.chars().all(|c| c.is_ascii_hexdigit()),
        "Incorrect ballot_id, it must be an even number of hexadecimal characters, at most {BALLOT_ID_LENGTH_CHARS}"
    );
    Ok(ballot_id_filter)
}

/// Page size and offset of a voter's request, with the page size capped at
/// MAX_ROWS_PER_PAGE.
fn cast_vote_page(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    let max_rows = MAX_ROWS_PER_PAGE as i64;
    (
        limit.unwrap_or(max_rows).clamp(0, max_rows),
        offset.unwrap_or(0).max(0),
    )
}

/// Returns the entries for statement_kind = "CastVote" or, with a ballot_id_filter, the
/// voter's own entry which ballot_id starts with it. The filter is restricted to an even
/// number of hex characters, so that can be converted to a byte array
#[instrument(skip_all)]
pub async fn list_cast_vote_messages(
    input: GetElectoralLogBody,
    ballot_id_filter: &str,
    user_id: &str,
    username: &str,
) -> Result<CastVoteMessagesOutput> {
    let ballot_id_filter = normalize_ballot_id_filter(ballot_id_filter)?;
    let ballot_id_filter = ballot_id_filter.as_str();
    check_cast_vote_order_by(input.order_by.as_ref())?;
    // The limits are used to cut the output after filtering the ballot id.
    let (output_limit, mut offset) = cast_vote_page(input.limit, input.offset);
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );
    info!("database name = {board_name}");
    let order_by = input.order_by.clone();
    let election_id = input.election_id.clone().unwrap_or_default();

    let limit: i64 = match ballot_id_filter.is_empty() {
        false => ELECTORAL_LOG_ROWS_LIMIT as i64, // When there is a filter, need to fetch all entries by batches.
        true => output_limit,
    };
    let mut list: Vec<CastVoteEntry> = Vec::with_capacity(MAX_ROWS_PER_PAGE); // Filtered messages.
    let (cols_match_count, cols_match_select) =
        get_cols_match_count_and_select(&election_id, user_id, ballot_id_filter);
    let mut client = get_board_client().await?;
    let total = client
        .count_electoral_log_messages(&board_name, Some(cols_match_count))
        .await?
        .to_u64()
        .unwrap_or(0) as usize;
    let mut filter_matched = false; // Exit at the first match if the filter is not empty
    while (list.len() as i64) < output_limit && (offset < total as i64) && !filter_matched {
        let electoral_log_messages = client
            .get_electoral_log_messages_filtered(
                &board_name,
                Some(cols_match_select.clone()),
                None,
                None,
                Some(limit),
                Some(offset),
                order_by.clone(),
            )
            .await
            .map_err(|err| anyhow!("Failed to get filtered messages: {:?}", err))?;

        let t_entries = electoral_log_messages.len();
        info!("Got {t_entries} entries. Offset: {offset}, limit: {limit}, total: {total}");
        for message in electoral_log_messages.iter() {
            list.push(CastVoteEntry::from_elog_message(message));
            // If there is a filter, exit at the first match
            filter_matched = !ballot_id_filter.is_empty();
            if (list.len() as i64) >= output_limit || filter_matched {
                break;
            }
        }
        // A short batch is the last one, so a filter without a match costs
        // one read, not one per batch of the election's cast votes.
        if (t_entries as i64) < limit {
            break;
        }
        offset += limit;
    }

    Ok(CastVoteMessagesOutput { list, total })
}

#[instrument(skip_all)]
pub async fn count_electoral_log(input: GetElectoralLogBody) -> Result<i64> {
    let slug = std::env::var("ENV_SLUG").context("missing env var ENV_SLUG")?;
    let board = get_event_board(&input.tenant_id, &input.election_event_id, &slug);
    get_board_client()
        .await?
        .count(&board, &input.as_query()?)
        .await
}

#[cfg(test)]
mod password_change_tests {
    use super::*;
    use serde_json::json;

    fn admin() -> ElectoralLogAdminContext {
        ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin-user".to_string()),
            authorized_election_ids: Some(vec!["election-id".to_string()]),
            area_id: Some("area-id".to_string()),
        }
    }

    fn prepared_message() -> ElectoralLogMessage {
        ElectoralLogMessage {
            id: 0,
            created: 1_785_700_000,
            sender_pk: "sender-public-key".to_string(),
            statement_timestamp: 1_785_700_000,
            statement_kind: "keycloak_user_event".to_string(),
            message: vec![1, 2, 3, 4],
            version: "1".to_string(),
            user_id: Some("voter-id".to_string()),
            username: Some("voter-user".to_string()),
            election_id: None,
            area_id: None,
            ballot_id: None,
        }
    }

    #[test]
    fn password_change_body_identifies_subject_actor_and_source_without_a_credential() {
        let body = voter_password_change_body(
            "voter-id",
            Some("voter-user"),
            &admin(),
            VoterPasswordChangeSource::VoterInformationLetter,
        )
        .unwrap();
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();

        assert_eq!(
            body,
            json!({
                "action": "voter_password_changed",
                "source": "voter_information_letter",
                "voter": {
                    "user_id": "voter-id",
                    "username": "voter-user",
                },
                "initiated_by": {
                    "user_id": "admin-id",
                    "username": "admin-user",
                },
            })
        );
        assert_eq!(body.as_object().unwrap().len(), 4);
    }

    #[test]
    fn password_change_event_type_distinguishes_admin_portal_and_vil_changes() {
        assert_eq!(
            VoterPasswordChangeSource::AdminPortal.event_type(),
            "UPDATE_PASSWORD: ADMIN_PORTAL"
        );
        assert_eq!(
            VoterPasswordChangeSource::VoterInformationLetter.event_type(),
            "UPDATE_PASSWORD: VOTER_INFORMATION_LETTER"
        );
    }

    #[test]
    fn prepared_password_change_log_round_trips_for_durable_task_annotations() {
        let prepared = PreparedVoterPasswordChangeLog {
            board: "event-board".to_string(),
            delivery_id: "delivery-id".to_string(),
            message: prepared_message(),
            scope: None,
        };

        let serialized = serde_json::to_value(&prepared).unwrap();
        let restored: PreparedVoterPasswordChangeLog = serde_json::from_value(serialized).unwrap();

        assert_eq!(restored, prepared);
    }
}

#[cfg(test)]
mod voter_ballots_discard_tests {
    use super::*;
    use serde_json::json;

    fn admin() -> ElectoralLogAdminContext {
        ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        }
    }

    #[test]
    fn the_discard_body_names_the_voter_the_admin_and_every_discarded_ballot() {
        let ids = vec!["ballot-1".to_string(), "ballot-2".to_string()];
        let body = voter_ballots_discard_body("voter-id", Some("voter"), &admin(), &ids);
        let body: serde_json::Value = serde_json::from_str(&body).expect("JSON body");

        assert_eq!(
            body,
            json!({
                "action": "voter_ballots_discarded",
                "voter": {"user_id": "voter-id", "username": "voter"},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
                "cast_vote_ids": ["ballot-1", "ballot-2"],
            })
        );
    }

    #[test]
    fn the_discard_entry_is_a_signed_keycloak_event_about_the_voter() {
        let key = SigningKey::generate().expect("signing key");
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let ids = vec!["ballot-1".to_string()];
        let entry = log
            .voter_ballots_discard_entry("event-id", "voter-id", Some("voter"), &admin(), &ids)
            .expect("entry");

        assert!(entry
            .delivery_id
            .starts_with(VOTER_BALLOTS_DISCARD_DELIVERY_PREFIX));
        assert_eq!(entry.message.user_id.as_deref(), Some("voter-id"));
        assert_eq!(entry.message.username.as_deref(), Some("voter"));
        let message = Message::record_deserialize(&entry.message.message).expect("message");
        message
            .verify(&VerificationKey::from_sk(&key).expect("verification key"))
            .expect("signature");
        let StatementBody::KeycloakUserEvent(details, event_type) = &message.statement.body else {
            panic!("not a Keycloak user event: {:?}", message.statement.body);
        };
        assert_eq!(event_type.0, VOTER_BALLOTS_DISCARD_EVENT_TYPE);
        let details: serde_json::Value = serde_json::from_str(&details.0).expect("details");
        assert_eq!(details["cast_vote_ids"], json!(["ballot-1"]));
        assert_eq!(details["initiated_by"]["user_id"], "admin-id");
    }
}

#[cfg(test)]
mod voter_secret_attribute_audit_tests {
    use super::*;

    #[test]
    fn audit_body_names_attributes_and_actors_but_never_values() {
        let admin = ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        };
        let names = vec![
            "reference".to_string(),
            "code".to_string(),
            "code".to_string(),
        ];
        let body = voter_secret_attribute_audit_body(
            VoterSecretAttributeAction::Reveal,
            &VoterSecretAttributeAudit {
                voter_id: Some("voter-id"),
                voter_username: Some("voter"),
                attribute_names: &names,
                document_id: None,
            },
            &admin,
        )
        .unwrap();
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["action"], "reveal");
        assert_eq!(
            body["attribute_names"],
            serde_json::json!(["code", "reference"])
        );
        assert_eq!(body["voter"]["user_id"], "voter-id");
        assert_eq!(body["initiated_by"]["username"], "admin");
        assert!(body.get("document_id").is_none());
    }
}

#[cfg(test)]
mod postgres_wiring_tests {
    use super::*;

    #[test]
    #[ignore = "requires a disposable ELECTORAL_LOG_PG_* database and ENV_SLUG"]
    fn prepared_append_list_count_and_delete_use_the_postgres_store() -> Result<()> {
        crate::services::electoral_log_board::test_runtime()
            .block_on(prepared_append_list_count_and_delete_use_the_postgres_store_on_runtime())
    }

    async fn prepared_append_list_count_and_delete_use_the_postgres_store_on_runtime() -> Result<()>
    {
        let tenant = Uuid::new_v4().to_string();
        let event = Uuid::new_v4().to_string();
        let slug = std::env::var("ENV_SLUG")?;
        let board = get_event_board(&tenant, &event, &slug);
        let databases = crate::services::electoral_log_board::get_event_databases().await?;
        databases.create_event(&tenant, &event).await?;
        let client = get_board_client().await?;
        client.create_board(&board).await?;
        let key = SigningKey::generate()?;
        let log = ElectoralLog::for_system_with_signing_key(&board, &key);
        let message = log.build_keycloak_event_message(
            event.clone(),
            "LOGIN".into(),
            "ok".into(),
            Some("user".into()),
            Some("username".into()),
            None,
        )?;
        // As prepared now (with its log's scope; one without is refused:
        // ordering_gate_tests), posted twice: stored once.
        let prepared = PreparedVoterPasswordChangeLog {
            board: board.clone(),
            delivery_id: Uuid::new_v4().to_string(),
            message: message.clone(),
            scope: Some(crate::services::electoral_log_deferral::scope_key(
                &tenant, &event,
            )),
        };
        prepared.post().await?;
        prepared.post().await?;
        let input = GetElectoralLogBody {
            tenant_id: tenant.clone(),
            election_event_id: event.clone(),
            ..Default::default()
        };
        assert_eq!(count_electoral_log(input.clone()).await?, 1);
        let page = list_electoral_log(input.clone()).await?;
        assert_eq!(page.total.aggregate.count, 1);
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            general_purpose::STANDARD_NO_PAD.decode(&page.items[0].data)?,
            message.message
        );
        let mut other = input.clone();
        other.tenant_id = Uuid::new_v4().to_string();
        assert_eq!(count_electoral_log(other).await?, 0);
        let store = databases.store(&event).await?;
        let checkpoint = store.journal().checkpoint(&board).await?;
        assert_eq!(checkpoint.tree_size, 1);
        let report = store.audit(&board, &[checkpoint]).await?;
        assert!(report.is_clean(), "{:?}", report.findings());
        client.delete_board(&board).await?;
        assert_eq!(count_electoral_log(input).await?, 0);
        databases.drop_event(&tenant, &event).await?;
        assert!(!databases.has_event(&event).await?);
        Ok(())
    }

    fn cast_vote(index: u8, user_id: &str) -> LogEntry {
        LogEntry {
            delivery_id: format!("cast-vote-{index}"),
            message: ElectoralLogMessage {
                id: 0,
                created: 1_785_700_000 + i64::from(index),
                sender_pk: "sender-public-key".to_string(),
                statement_timestamp: 1_785_700_000 + i64::from(index),
                statement_kind: StatementType::CastVote.to_string(),
                message: vec![index],
                version: "1".to_string(),
                user_id: Some(user_id.to_string()),
                username: Some(format!("{user_id}-name")),
                election_id: Some("election-id".to_string()),
                area_id: Some("area-id".to_string()),
                ballot_id: Some(format!("{index:02x}").repeat(BALLOT_ID_LENGTH_BYTES)),
            },
        }
    }

    async fn cast_votes(
        tenant: &str,
        event: &str,
        (limit, offset): (Option<i64>, Option<i64>),
        ballot_id_filter: &str,
        user_id: &str,
    ) -> Result<CastVoteMessagesOutput> {
        let input = GetElectoralLogBody {
            tenant_id: tenant.to_string(),
            election_event_id: event.to_string(),
            election_id: Some("election-id".to_string()),
            limit,
            offset,
            ..Default::default()
        };
        list_cast_vote_messages(input, ballot_id_filter, user_id, "voter-name").await
    }

    #[test]
    #[ignore = "requires a disposable ELECTORAL_LOG_PG_* database and ENV_SLUG"]
    fn cast_vote_log_pages_are_capped_and_a_filter_finds_the_voters_own_prefix() {
        crate::services::electoral_log_board::test_runtime().block_on(
            cast_vote_log_pages_are_capped_and_a_filter_finds_the_voters_own_prefix_on_runtime(),
        );
    }

    async fn cast_vote_log_pages_are_capped_and_a_filter_finds_the_voters_own_prefix_on_runtime() {
        let tenant = Uuid::new_v4().to_string();
        let event = Uuid::new_v4().to_string();
        let slug = std::env::var("ENV_SLUG").expect("ENV_SLUG");
        let board = get_event_board(&tenant, &event, &slug);
        let databases = crate::services::electoral_log_board::get_event_databases()
            .await
            .expect("electoral-log databases");
        databases
            .create_event(&tenant, &event)
            .await
            .expect("event database");
        let client = get_board_client().await.expect("board client");
        client.create_board(&board).await.expect("board");
        // 60 cast votes of another voter, then the voter's own ballot abab...ab.
        let mut entries: Vec<LogEntry> = (0..60u8)
            .map(|index| cast_vote(index, "voter-two-id"))
            .collect();
        entries.push(cast_vote(0xab, "voter-one-id"));
        let stored = client.append(&board, &entries).await.expect("cast votes");
        assert_eq!(stored.len(), 61);

        let page = cast_votes(
            &tenant,
            &event,
            (Some(1_000_000), Some(-5)),
            "",
            "voter-one-id",
        )
        .await
        .expect("a capped page");
        assert_eq!(page.list.len(), MAX_ROWS_PER_PAGE);
        assert_eq!(page.total, 61);
        let last = cast_votes(&tenant, &event, (None, Some(60)), "", "voter-one-id")
            .await
            .expect("the last page");
        assert_eq!(last.list.len(), 1);

        let own_ballot_id = "ab".repeat(BALLOT_ID_LENGTH_BYTES);
        for filter in ["ABAB", own_ballot_id.as_str()] {
            let found = cast_votes(&tenant, &event, (None, None), filter, "voter-one-id")
                .await
                .expect("the voter's ballot");
            assert_eq!(
                found
                    .list
                    .iter()
                    .map(|entry| entry.ballot_id.as_str())
                    .collect::<Vec<_>>(),
                vec![own_ballot_id.as_str()],
                "filter {filter:?}"
            );
        }
        // Another voter's ballot, a ballot ID that is not the prefix of any
        // ballot, and LIKE wildcards find nothing.
        for (filter, user_id) in [
            ("abab", "voter-two-id"),
            ("baba", "voter-one-id"),
            ("cdcd", "voter-one-id"),
        ] {
            let found = cast_votes(&tenant, &event, (None, None), filter, user_id)
                .await
                .expect("no ballot");
            assert!(found.list.is_empty(), "filter {filter:?} of {user_id}");
        }
        assert!(
            cast_votes(&tenant, &event, (None, None), "%%", "voter-one-id")
                .await
                .is_err()
        );

        client.delete_board(&board).await.expect("delete board");
        databases
            .drop_event(&tenant, &event)
            .await
            .expect("drop event database");
    }
}

#[cfg(test)]
mod cast_vote_entry_tests {
    use super::*;

    fn cast_vote_record() -> ElectoralLogMessage {
        ElectoralLogMessage {
            id: 7,
            created: 1_785_700_000,
            sender_pk: "sender-public-key".to_string(),
            statement_timestamp: 1_785_700_001,
            statement_kind: StatementType::CastVote.to_string(),
            message: vec![1, 2, 3, 4],
            version: "1".to_string(),
            user_id: Some("voter-id".to_string()),
            username: Some("voter-user".to_string()),
            election_id: Some("election-id".to_string()),
            area_id: Some("area-id".to_string()),
            ballot_id: Some("abcd".to_string()),
        }
    }

    #[test]
    fn voters_receive_only_the_ballot_id_timestamp_and_kind() {
        let entry = CastVoteEntry::from_elog_message(&cast_vote_record());

        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            serde_json::json!({
                "statement_timestamp": 1_785_700_001,
                "statement_kind": "CastVote",
                "ballot_id": "abcd",
            })
        );
    }

    #[test]
    fn voters_can_sort_only_by_fields_they_see() {
        assert!(check_cast_vote_order_by(None).is_ok());
        for field in CAST_VOTE_ORDER_FIELDS {
            let order_by = HashMap::from([(field, OrderDirection::Desc)]);
            assert!(check_cast_vote_order_by(Some(&order_by)).is_ok());
        }

        for field in [
            OrderField::Username,
            OrderField::UserId,
            OrderField::Message,
        ] {
            let order_by = HashMap::from([
                (OrderField::Id, OrderDirection::Desc),
                (field.clone(), OrderDirection::Asc),
            ]);
            let error = check_cast_vote_order_by(Some(&order_by))
                .unwrap_err()
                .to_string();
            assert!(error.contains(&field.to_string()), "{error}");
        }
    }

    #[test]
    fn ballot_id_filter_accepts_an_even_length_hex_prefix() {
        assert_eq!(normalize_ballot_id_filter("").expect("no filter"), "");
        assert_eq!(
            normalize_ballot_id_filter(" AB12 ").expect("a prefix"),
            "ab12"
        );
        let full_ballot_id = "0a".repeat(BALLOT_ID_LENGTH_BYTES);
        assert_eq!(
            normalize_ballot_id_filter(&full_ballot_id).expect("a whole Ballot ID"),
            full_ballot_id
        );
    }

    #[test]
    fn ballot_id_filter_rejects_wildcards_odd_or_overlong_input() {
        let overlong = "0a".repeat(BALLOT_ID_LENGTH_BYTES + 1);
        for filter in ["%%", "__", "a%", "zz", "abc", "ab 1", overlong.as_str()] {
            assert!(
                normalize_ballot_id_filter(filter).is_err(),
                "accepted {filter:?}"
            );
        }
    }

    #[test]
    fn filtered_select_matches_the_voters_ballot_id_from_its_start() {
        let (count, select) = get_cols_match_count_and_select("election-id", "voter-id", "ab12");
        assert!(!count.contains_key(&ElectoralLogVarCharColumn::BallotId));
        assert!(!count.contains_key(&ElectoralLogVarCharColumn::UserId));
        assert_eq!(
            select
                .get(&ElectoralLogVarCharColumn::UserId)
                .map(|(_, value)| value.as_str()),
            Some("voter-id")
        );
        let (operator, pattern) = select
            .get(&ElectoralLogVarCharColumn::BallotId)
            .expect("a Ballot ID clause");
        assert!(matches!(operator, SqlCompOperators::Like));
        assert_eq!(pattern, "ab12%");
    }

    #[test]
    fn cast_vote_page_is_capped_at_the_page_size() {
        let max = MAX_ROWS_PER_PAGE as i64;
        assert_eq!(cast_vote_page(None, None), (max, 0));
        assert_eq!(cast_vote_page(Some(10), Some(20)), (10, 20));
        assert_eq!(cast_vote_page(Some(1_000_000), Some(-5)), (max, 0));
        assert_eq!(cast_vote_page(Some(-1), None), (0, 0));
    }
}

#[cfg(test)]
mod election_published_tests {
    use super::*;

    fn log() -> ElectoralLog {
        let key = SigningKey::generate().unwrap();
        ElectoralLog::for_system_with_signing_key("board", &key)
    }

    fn message(configuration: Option<PublishedConfiguration>) -> Message {
        log()
            .election_published_message(
                "event".to_string(),
                Some(vec!["election".to_string()]),
                "publication".to_string(),
                configuration,
                Some("admin-id".to_string()),
                Some("admin".to_string()),
            )
            .unwrap()
    }

    #[test]
    fn a_signed_configurations_publication_is_one_entry_with_its_manifest_and_designs() {
        let configuration = PublishedConfiguration {
            external_id: "ov-2028".to_string(),
            revision: 3,
            manifest_sha256: "ab".repeat(32),
            design_digests: vec![ConfigurationDesignDigest {
                area: "Post 1".to_string(),
                election: "national".to_string(),
                sha256: "cd".repeat(32),
            }],
        };
        let message = message(Some(configuration.clone()));
        assert!(matches!(
            message.statement.head.kind,
            StatementType::ElectionPublish
        ));
        match &message.statement.body {
            StatementBody::ElectionPublishWithConfiguration(election, publication, logged) => {
                assert_eq!(election.0.as_deref(), Some("election"));
                assert_eq!(publication.0, "publication");
                assert_eq!(logged, &configuration);
            }
            other => panic!("unexpected body {other:?}"),
        }
        assert_eq!(message.user_id.as_deref(), Some("admin-id"));
        assert_eq!(message.username.as_deref(), Some("admin"));
        assert_eq!(message.election_id.as_deref(), Some("election"));

        let stored = ElectoralLogMessage::try_from(&message).unwrap();
        assert_eq!(stored.statement_kind, "ElectionPublish");
        let read = Message::record_deserialize(&stored.message).unwrap();
        assert!(matches!(
            read.statement.body,
            StatementBody::ElectionPublishWithConfiguration(_, _, logged) if logged == configuration
        ));
    }

    #[test]
    fn a_publication_without_a_package_is_the_entry_older_logs_hold() {
        let message = message(None);
        assert!(matches!(
            message.statement.head.kind,
            StatementType::ElectionPublish
        ));
        assert!(matches!(
            message.statement.body,
            StatementBody::ElectionPublish(..)
        ));
    }
}

#[cfg(test)]
mod range_filter_tests {
    use super::*;
    use electoral_log::domain::{OrderColumn, SortDirection};

    fn ts(rfc3339: &str) -> i64 {
        ISO8601::to_date_utc(rfc3339).unwrap().timestamp()
    }

    fn body(filter: &[(OrderField, &str)]) -> GetElectoralLogBody {
        GetElectoralLogBody {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            filter: Some(
                filter
                    .iter()
                    .map(|(field, value)| (field.clone(), value.to_string()))
                    .collect(),
            ),
            ..Default::default()
        }
    }

    /// The time filters of the body's query, as (column, comparison, value).
    fn time_filters(body: &GetElectoralLogBody) -> Vec<(String, String, i64)> {
        let mut filters: Vec<_> = body
            .as_query_within(&PgConfig::default())
            .unwrap()
            .filters
            .into_iter()
            .filter_map(|filter| match filter {
                Filter::Number(column, comparison, value) => {
                    Some((column.to_string(), comparison.to_string(), value))
                }
                Filter::Text(..)
                | Filter::TextIn(..)
                | Filter::ElectionScope(..)
                | Filter::MessageContains(..) => None,
            })
            .collect();
        filters.sort();
        filters
    }

    fn filter(column: &str, comparison: &str, value: i64) -> (String, String, i64) {
        (column.to_string(), comparison.to_string(), value)
    }

    /// Two configurations: the wall times are entered in the chosen zone
    /// (Manila, +08:00; Kathmandu, +05:45) and arrive as instants.
    #[test]
    fn the_range_includes_both_ends_to_the_minute_in_the_chosen_zone() {
        for offset in ["+08:00", "+05:45"] {
            let from = format!("2028-04-08T00:00:00{offset}");
            let to = format!("2028-04-09T23:59:00{offset}");
            let range = MinuteRange::parse(Some(&from), Some(&to)).unwrap();

            assert!(range.contains(ts(&from)));
            assert!(range.contains(ts(&format!("2028-04-09T23:59:59{offset}"))));
            assert!(!range.contains(ts(&format!("2028-04-10T00:00:00{offset}"))));
            assert!(!range.contains(ts(&format!("2028-04-07T23:59:59{offset}"))));
        }
    }

    #[test]
    fn seconds_in_the_bounds_still_cover_their_whole_minute() {
        let range = MinuteRange::parse(
            Some("2028-04-08T10:15:42+08:00"),
            Some("2028-04-08T10:20:05+08:00"),
        )
        .unwrap();
        assert!(range.contains(ts("2028-04-08T10:15:00+08:00")));
        assert!(range.contains(ts("2028-04-08T10:20:59+08:00")));
        assert!(!range.contains(ts("2028-04-08T10:14:59+08:00")));
        assert!(!range.contains(ts("2028-04-08T10:21:00+08:00")));
    }

    #[test]
    fn an_open_end_is_unbounded() {
        let range = MinuteRange::parse(Some("2028-04-08T10:15:00Z"), None).unwrap();
        assert!(range.contains(i64::MAX));
        assert!(!range.contains(ts("2028-04-08T10:14:59Z")));
        assert!(MinuteRange::parse(None, Some(" ")).unwrap().is_unbounded());
        assert_eq!(
            MinuteRange::parse(None, Some(" "))
                .unwrap()
                .filters(NumberColumn::Created)
                .count(),
            0
        );
    }

    #[test]
    fn the_list_filters_created_from_and_to_inclusive_to_the_minute() {
        let filters = time_filters(&body(&[
            (OrderField::CreatedFrom, "2028-04-08T00:00:00+08:00"),
            (OrderField::CreatedTo, "2028-04-09T23:59:00+08:00"),
        ]));

        assert_eq!(
            filters,
            vec![
                filter("created", "<", ts("2028-04-09T16:00:00Z")),
                filter("created", ">=", ts("2028-04-07T16:00:00Z")),
            ]
        );
    }

    #[test]
    fn the_list_filters_the_statement_timestamp_range() {
        let filters = time_filters(&body(&[
            (
                OrderField::StatementTimestampFrom,
                "2028-04-08T09:30:00-04:00",
            ),
            (
                OrderField::StatementTimestampTo,
                "2028-04-08T09:30:00-04:00",
            ),
        ]));

        let start = ts("2028-04-08T13:30:00Z");
        assert_eq!(
            filters,
            vec![
                filter("statement_timestamp", "<", start + 60),
                filter("statement_timestamp", ">=", start),
            ]
        );
    }

    #[test]
    fn a_single_value_still_means_its_minute() {
        let filters = time_filters(&body(&[(OrderField::Created, "2028-04-08T10:15:42Z")]));
        assert_eq!(
            filters,
            vec![
                filter("created", "<", ts("2028-04-08T10:16:00Z")),
                filter("created", ">=", ts("2028-04-08T10:15:00Z")),
            ]
        );
    }

    #[test]
    fn an_unreadable_bound_is_refused() {
        let body = body(&[(OrderField::CreatedFrom, "yesterday")]);
        assert!(body.as_query_within(&PgConfig::default()).is_err());
    }

    #[test]
    fn the_range_keys_arrive_in_the_filter_and_never_sort() {
        let body: GetElectoralLogBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "election_event_id": "event",
            "filter": {"created_from": "2028-04-08T00:00:00+08:00"},
            "order_by": {"created_from": "desc", "statement_timestamp_to": "asc"},
        }))
        .unwrap();
        assert_eq!(
            time_filters(&body),
            vec![filter("created", ">=", ts("2028-04-07T16:00:00Z"))]
        );
        let query = body.as_query_within(&PgConfig::default()).unwrap();
        assert_eq!(
            format!("{:?}", query.order),
            format!("{:?}", LogQuery::default().order)
        );
    }

    #[test]
    fn a_range_key_in_the_sort_is_left_out() {
        let body: GetElectoralLogBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "election_event_id": "event",
            "order_by": {"created_to": "desc", "created": "asc"},
        }))
        .unwrap();
        let query = body.as_query_within(&PgConfig::default()).unwrap();
        assert_eq!(
            format!("{:?}", query.order),
            format!("{:?}", vec![(OrderColumn::Created, SortDirection::Asc)])
        );
    }
}

#[cfg(test)]
mod csv_import_tests {
    use super::*;
    use voting_crypto::RecordSerialize;

    fn row(message: &Message, statement_kind: &str) -> ElectoralLogRow {
        ElectoralLogRow {
            id: 12,
            created: 1_841_000_123,
            statement_timestamp: message.statement.head.timestamp as i64,
            statement_kind: statement_kind.to_string(),
            message: String::new(),
            data: general_purpose::STANDARD_NO_PAD.encode(message.record_serialize().unwrap()),
            user_id: None,
            username: None,
        }
    }

    fn checkpoint_message() -> Message {
        let key = SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        Message::electoral_log_checkpoint_message(
            EventIdString("event".to_string()),
            ElectoralLogCheckpointV2 {
                log_uid: Uuid::new_v4().hyphenated().to_string(),
                tree_size: 4,
                root: "ab".repeat(32),
                reason: ElectoralLogCheckpointReason::Periodic,
            },
            &log.sd,
        )
        .unwrap()
    }

    #[test]
    fn a_row_keeps_its_signed_bytes_and_creation_time() {
        let message = checkpoint_message();
        let entry = csv_log_entry(row(&message, "ElectoralLogCheckpoint")).unwrap();
        assert_eq!(entry.message.statement_kind, "ElectoralLogCheckpoint");
        assert_eq!(entry.message.created, 1_841_000_123);
        assert_eq!(entry.message.message, message.record_serialize().unwrap());
        assert!(!entry.delivery_id.is_empty());
    }

    /// An export written when the monitoring, signing and later statements
    /// came straight after `ExternalReconciliation`: its rows name the
    /// statement they held, which their messages no longer read as.
    #[test]
    fn a_row_numbered_by_another_release_is_refused() {
        let message = checkpoint_message();
        let error = csv_log_entry(row(&message, "SigningRequestCreated"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("SigningRequestCreated"), "{error}");
        assert!(error.contains("ElectoralLogCheckpoint"), "{error}");
    }

    #[test]
    fn a_row_whose_message_does_not_read_is_refused() {
        let mut row = row(&checkpoint_message(), "ElectoralLogCheckpoint");
        row.data = general_purpose::STANDARD_NO_PAD.encode([30u8, 1, 2, 3]);
        assert!(csv_log_entry(row).is_err());
    }
}

#[cfg(test)]
mod delivery_id_tests {
    use super::*;

    fn monitoring_change(
        generation: u64,
        mode: MonitoringDashboardMode,
    ) -> MonitoringConfigChangeDetails {
        MonitoringConfigChangeDetails {
            origin: MonitoringConfigOrigin::Editor,
            preset: None,
            mode,
            generation,
            revisions: vec![],
        }
    }

    #[test]
    fn each_writer_names_what_it_records() {
        assert_eq!(
            approval_matrix_delivery_id(3, &"ab".repeat(32)),
            format!("approval-matrix:3:{}", "ab".repeat(32))
        );
        let package = ConfigurationPackageDetails {
            action: ConfigurationPackageAction::Imported,
            external_id: "ov-2028".to_string(),
            revision: 4,
            manifest_sha256: "cd".repeat(32),
            design_digests: vec![],
        };
        assert_eq!(
            configuration_package_delivery_id(&package),
            format!("configuration-package:ov-2028:4:{}", "cd".repeat(32))
        );
        let report = ReportGeneratedDetails {
            report_type: "ACTIVITY_LOGS".to_string(),
            document_id: None,
            report_manifest_sha256: "ef".repeat(32),
            external_id: "ov-2028".to_string(),
            revision: 4,
            manifest_sha256: "cd".repeat(32),
        };
        assert_eq!(
            report_generated_delivery_id(&report),
            format!("report-generated:{}", "ef".repeat(32))
        );
    }

    #[test]
    fn a_monitoring_change_is_named_by_its_generation_and_content() {
        let saved = monitoring_delivery(7, MonitoringDashboardMode::Configured);
        assert!(saved.starts_with("monitoring-config:7:"), "{saved}");
        assert_eq!(
            saved,
            monitoring_delivery(7, MonitoringDashboardMode::Configured)
        );
        assert_ne!(
            saved,
            monitoring_delivery(7, MonitoringDashboardMode::Legacy)
        );
        assert_ne!(
            saved,
            monitoring_delivery(8, MonitoringDashboardMode::Configured)
        );
    }

    fn monitoring_delivery(generation: u64, mode: MonitoringDashboardMode) -> String {
        monitoring_config_delivery_id(&monitoring_change(generation, mode)).unwrap()
    }
}

#[cfg(test)]
mod communications_filter_tests {
    use super::CommunicationsFilter;

    #[test]
    fn communications_select_a_ledger_channel_or_no_channel() {
        use crate::postgres::messaging::ChannelFilter;
        use sequent_core::types::messaging::MessageChannel;
        let filter = |channel: Option<&str>| CommunicationsFilter {
            channel: channel.map(str::to_string),
            outcome: Some("FAILED".to_string()),
        };
        assert_eq!(
            filter(Some("whatsapp")).ledger_channel().unwrap(),
            ChannelFilter::Channel(MessageChannel::WHATSAPP)
        );
        assert_eq!(
            filter(Some("NONE")).ledger_channel().unwrap(),
            ChannelFilter::NoChannel
        );
        assert_eq!(filter(None).ledger_channel().unwrap(), ChannelFilter::Any);
        assert!(filter(Some("fax")).ledger_channel().is_err());
    }

    #[test]
    fn an_entry_is_matched_to_its_ledger_row() {
        let body = r#"{"channel":"whatsapp","message_id":"m-1","outcome":"ACCEPTED"}"#;
        let row = super::ElectoralLogRow {
            id: 1,
            created: 0,
            statement_timestamp: 0,
            statement_kind: "SendCommunications".to_string(),
            message: serde_json::json!({"statement": {"body": {"SendCommunications": body}}})
                .to_string(),
            data: String::new(),
            user_id: None,
            username: None,
        };
        assert_eq!(
            CommunicationsFilter::message_id_of(&row).as_deref(),
            Some("m-1")
        );
        let first_release = super::ElectoralLogRow {
            message: serde_json::json!({"statement": {"body": {"SendCommunications":
                r#"{"channel":"sms","state":"ACCEPTED"}"#}}})
            .to_string(),
            ..row
        };
        assert_eq!(CommunicationsFilter::message_id_of(&first_release), None);
    }
}

#[cfg(test)]
mod permitted_election_tests {
    use super::*;

    fn body(permitted_election_ids: Option<Vec<String>>) -> GetElectoralLogBody {
        GetElectoralLogBody {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            permitted_election_ids,
            ..Default::default()
        }
    }

    /// The election scopes of the body's query.
    fn election_scopes(body: &GetElectoralLogBody) -> Vec<Vec<String>> {
        body.as_query_within(&PgConfig::default())
            .unwrap()
            .filters
            .into_iter()
            .filter_map(|filter| match filter {
                Filter::ElectionScope(elections) => Some(elections),
                Filter::Text(..)
                | Filter::TextIn(..)
                | Filter::Number(..)
                | Filter::MessageContains(..) => None,
            })
            .collect()
    }

    #[test]
    fn log_query_keeps_rows_of_no_election_and_of_permitted_elections() {
        let elections = vec!["north-1".to_string(), "north-2".to_string()];
        assert_eq!(election_scopes(&body(Some(elections.clone()))), [elections]);
    }

    #[test]
    fn log_query_keeps_rows_of_no_election_when_no_election_is_permitted() {
        assert_eq!(election_scopes(&body(Some(vec![]))), [Vec::<String>::new()]);
    }

    #[test]
    fn log_query_scope_is_combined_with_the_request_filters() {
        let mut input = body(Some(vec!["north-1".to_string()]));
        input.election_id = Some("north-1".to_string());
        let query = input.as_query_within(&PgConfig::default()).unwrap();
        assert_eq!(election_scopes(&input), [vec!["north-1".to_string()]]);
        assert_eq!(
            query
                .visibility
                .and_then(|visibility| visibility.election_id),
            Some("north-1".to_string())
        );
    }

    #[test]
    fn log_query_is_unchanged_when_every_election_is_permitted() {
        let query = body(None).as_query_within(&PgConfig::default()).unwrap();
        assert!(query.filters.is_empty());
        assert!(query.visibility.is_none());
    }

    #[test]
    fn request_body_cannot_set_the_permitted_elections() {
        let input: GetElectoralLogBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "election_event_id": "event",
            "permitted_election_ids": ["south-1"]
        }))
        .unwrap();
        assert_eq!(input.permitted_election_ids, None);
    }
}

#[cfg(test)]
mod readiness_verified_tests {
    use super::*;
    use crate::domain::readiness::{evaluate, ReadinessReport};
    use crate::services::audit_log::AuditActor;
    use electoral_log::messages::statement::StatementEventType;
    use voting_crypto::signing::VerificationKey;

    fn passed() -> ReadinessReport {
        let mut report = evaluate(
            serde_json::from_value(crate::domain::readiness::tests::evidence()).unwrap(),
            "2026-10-14T10:00:00Z".into(),
        );
        report.log_entry_id = Some(Uuid::new_v4().to_string());
        report
    }

    fn operator() -> AuditActor {
        AuditActor {
            user_id: Some("admin-id".into()),
            username: Some("admin".into()),
            role: Some("admin-user".into()),
        }
    }

    fn audit(message: &Message) -> AuditLogEntry {
        match &message.statement.body {
            StatementBody::Audit(entry) => entry.clone(),
            other => panic!("Expected an audit entry, got {other:?}"),
        }
    }

    #[test]
    fn a_check_a_person_runs_is_their_signed_user_entry() {
        let key = SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let report = passed();
        let message = log
            .readiness_verified_message("official", &report, &operator())
            .unwrap();
        message
            .verify(&VerificationKey::from_sk(&key).unwrap())
            .unwrap();
        assert_eq!(message.statement.head.event_type, StatementEventType::USER);
        assert_eq!(message.user_id.as_deref(), Some("admin-id"));
        assert_eq!(message.username.as_deref(), Some("admin"));
        let entry = audit(&message);
        assert_eq!(entry.kind, AuditStatementKind::ReadinessVerified);
        assert_eq!(entry.event_type, StatementEventType::USER);
        assert_eq!(&entry.entry_id, report.log_entry_id.as_ref().unwrap());
        let details: serde_json::Value = serde_json::from_str(&entry.details_json).unwrap();
        assert_eq!(details["report"], serde_json::to_value(&report).unwrap());
        assert_eq!(details["actor"], serde_json::to_value(operator()).unwrap());
    }

    #[test]
    fn a_check_without_a_person_stays_a_system_entry() {
        let key = SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let message = log
            .readiness_verified_message("official", &passed(), &AuditActor::default())
            .unwrap();
        assert_eq!(
            message.statement.head.event_type,
            StatementEventType::SYSTEM
        );
        assert_eq!(audit(&message).event_type, StatementEventType::SYSTEM);
        assert!(message.user_id.is_none());
    }

    #[test]
    fn failed_or_unidentified_reports_are_never_signed() {
        let key = SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let mut failed = passed();
        failed.evidence.official.ballot_count = 1;
        let failed = ReadinessReport {
            log_entry_id: Some(Uuid::new_v4().to_string()),
            ..evaluate(failed.evidence, failed.checked_at)
        };
        assert!(!failed.passed);
        assert!(log
            .readiness_verified_message("official", &failed, &operator())
            .is_err());
        let mut forged = failed.clone();
        forged.passed = true;
        assert!(log
            .readiness_verified_message("official", &forged, &operator())
            .is_err());
        let unidentified = ReadinessReport {
            log_entry_id: None,
            ..passed()
        };
        assert!(log
            .readiness_verified_message("official", &unidentified, &operator())
            .is_err());
    }
}

#[cfg(test)]
mod ordering_gate_tests {
    use super::*;

    /// A post that names no scope (e.g. a password-change entry serialized by an
    /// earlier release, or a log made from a signer alone) is refused before it is
    /// signed: it could not be kept in its log's order.
    #[tokio::test]
    async fn a_post_without_its_logs_scope_is_refused_before_signing() {
        let key = voting_crypto::signing::SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        assert!(log.scope.is_none());
        let error = log
            .post_built(|_| panic!("nothing is signed for a refused post"))
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("without its log's scope is refused"),
            "{error:#}"
        );
        // The lower-level gated append refuses it too (nothing is appended).
        let error = append_gated(None, "board", &[]).await.unwrap_err();
        assert!(
            format!("{error:#}").contains("without its log's scope is refused"),
            "{error:#}"
        );
        // An entry prepared by an earlier release (no scope in its JSON) is refused.
        let prepared = PreparedVoterPasswordChangeLog {
            board: "board".into(),
            delivery_id: "old-release".into(),
            message: log
                .build_keycloak_event_message(
                    "event".into(),
                    "UPDATE_PASSWORD".into(),
                    String::new(),
                    None,
                    None,
                    None,
                )
                .unwrap(),
            scope: None,
        };
        let json = serde_json::to_value(&prepared).unwrap();
        assert!(
            json.get("scope").is_none(),
            "an earlier release's shape: {json}"
        );
        let from_old_release: PreparedVoterPasswordChangeLog =
            serde_json::from_value(json).unwrap();
        let error = from_old_release.post().await.unwrap_err();
        assert!(
            format!("{error:#}").contains("must be prepared again"),
            "{error:#}"
        );
    }

    /// An entry prepared by an earlier release (no scope) is given its log's scope
    /// by its task; an entry that has one keeps it.
    #[test]
    fn an_old_release_entry_is_given_its_tasks_scope_and_a_scoped_one_keeps_its_own() {
        let key = voting_crypto::signing::SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let message = log
            .build_keycloak_event_message(
                "event".into(),
                "UPDATE_PASSWORD".into(),
                String::new(),
                None,
                None,
                None,
            )
            .unwrap();
        let old = serde_json::json!({ "board": "board", "delivery_id": "d", "message": message });
        let mut entry: PreparedVoterPasswordChangeLog = serde_json::from_value(old).unwrap();
        assert!(entry.scope.is_none());
        entry.with_scope_if_missing("tenant-1", "event-1");
        assert_eq!(
            entry.scope.as_deref(),
            Some(
                crate::services::electoral_log_deferral::scope_key("tenant-1", "event-1").as_str()
            )
        );
        entry.with_scope_if_missing("tenant-2", "event-2");
        assert_eq!(
            entry.scope.as_deref(),
            Some("tenant-1/event-1"),
            "an existing scope is kept"
        );
    }
}

#[cfg(test)]
mod reference_filter_tests {
    use super::*;

    const REFERENCE: &str = "f49664d6-28b0-47ef-a9b4-88f9899bb469";

    fn body(reference: &str) -> GetElectoralLogBody {
        GetElectoralLogBody {
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            filter: Some(HashMap::from([(
                OrderField::Reference,
                reference.to_string(),
            )])),
            ..Default::default()
        }
    }

    fn message_filters(body: &GetElectoralLogBody) -> Vec<String> {
        body.as_query_within(&PgConfig::default())
            .unwrap()
            .filters
            .into_iter()
            .filter_map(|filter| match filter {
                Filter::MessageContains(text) => Some(text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_reference_becomes_a_message_filter() {
        let parsed: GetElectoralLogBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant",
            "election_event_id": "event",
            "filter": {"reference": format!("  {REFERENCE} ")},
        }))
        .unwrap();
        assert_eq!(message_filters(&parsed), [REFERENCE]);
        assert!(!OrderField::Reference.is_column());
    }

    #[test]
    fn an_empty_reference_filters_nothing() {
        assert!(message_filters(&body("  ")).is_empty());
    }

    #[test]
    fn a_reference_with_other_characters_or_too_long_is_refused() {
        for bad in ["a%b", "a_b", "x' OR 1=1 --", "ref code", &"a".repeat(65)] {
            assert!(
                body(bad).as_query_within(&PgConfig::default()).is_err(),
                "{bad}"
            );
        }
        assert!(body(&"a".repeat(64))
            .as_query_within(&PgConfig::default())
            .is_ok());
    }

    /// The Scanovate failure is logged as a KeycloakUserEvent whose stored
    /// message holds the attempt id, which the filter searches for.
    #[test]
    fn a_keycloak_user_event_stores_the_reference_in_its_message() {
        let key = SigningKey::generate().unwrap();
        let log = ElectoralLog::for_system_with_signing_key("board", &key);
        let error = serde_json::json!({
            "error": "scanovate_verification_failed",
            "scanovate_attempt_id": REFERENCE,
        })
        .to_string();
        let stored = log
            .build_keycloak_event_message(
                "event".into(),
                "REGISTER_ERROR".into(),
                error,
                None,
                None,
                None,
            )
            .unwrap();
        let needle = REFERENCE.as_bytes();
        assert!(stored
            .message
            .windows(needle.len())
            .any(|window| window == needle));
    }
}
