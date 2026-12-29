// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Builds and writes the entries of an election event's electoral log.
//!
//! Every entry follows the rules in "Writing an electoral-log entry", in
//! `docs/docusaurus/docs/07-developers/08-windmill/developers_windmill.md`:
//! it is written only if its change succeeds, through the outbox
//! ([`crate::services::electoral_log_outbox`]), in the change's own
//! transaction or right after a change made elsewhere, and nobody waits for
//! it. The `*_event` methods of [`ElectoralLog`] sign an entry, with the
//! system's key or with an admin's, and return the event to store.
//!
//! The exception is secrets: showing or writing a secret attribute is logged
//! first, straight to the board, and refused if the entry fails.
//! `electoral_log_append_coverage` lists every direct write and why it is one.

use crate::postgres::election_event::get_election_event_by_id;
use crate::services::database::{get_hasura_pool, PgConfig};
use crate::services::election_event_board::get_election_event_board;
use crate::services::electoral_log_outbox::{dispatch_log_events, record_log_event, store_event};
use crate::services::electoral_log_queue::{sha256_hex, BoardDelivery};
use crate::services::protocol_manager::get_event_board;
use crate::services::protocol_manager::get_protocol_manager;
use crate::services::protocol_manager::{create_named_param, get_board_client, get_immudb_client};
use crate::services::users::DELEGATE_TO_ATTR_NAME;
use crate::services::vault;
use crate::tasks::electoral_log::{
    persist_board_deliveries, AdminSigner, LogEventBody, LogEventInput, LogMessageType,
};
use crate::types::resources::{Aggregate, DataList, OrderDirection, TotalAggregate};
use anyhow::{anyhow, ensure, Context, Result};
use b3::messages::message::Signer;
use base64::engine::general_purpose;
use base64::Engine;
use deadpool_postgres::Transaction;
use electoral_log::assign_value;
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::{CertificateAuthEventAction, *};
use electoral_log::messages::statement::{StatementBody, StatementType};
use electoral_log::{
    ElectoralLogMessage, ElectoralLogVarCharColumn, SqlCompOperators, WhereClauseBTreeMap,
};
use immudb_rs::{sql_value::Value, Client, NamedParam, Row, TxMode};
use rust_decimal::prelude::ToPrimitive;
use sequent_core::serialization::deserialize_with_path::{deserialize_str, deserialize_value};
use sequent_core::services::date::ISO8601;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::keycloak::{
    User, AREA_ID_ATTR_NAME, AUTHORIZED_ELECTION_IDS_NAME, VOTE_WEIGHT_ATTR_NAME,
};
use sequent_core::util::retry::retry_with_exponential_backoff;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::time::Duration;
use strand::backend::ristretto::RistrettoCtx;
use strand::hash::STRAND_HASH_LENGTH_BYTES;
use strand::serialization::StrandDeserialize;
use strand::signature::{StrandSignaturePk, StrandSignatureSk};
use strum_macros::{Display, EnumString};
use tempfile::NamedTempFile;
use tokio_stream::StreamExt;
use tracing::{event, info, instrument, warn, Level};
use uuid::Uuid;

pub const IMMUDB_ROWS_LIMIT: usize = 2500;
pub const MAX_ROWS_PER_PAGE: usize = 50;

/// Ballot_id input is the first half of the original hash which is stored in the electoral log.
pub const BALLOT_ID_LENGTH_BYTES: usize = STRAND_HASH_LENGTH_BYTES / 2;
/// Ballot_id input is in HEX, each byte is represented in 2 chars.
pub const BALLOT_ID_LENGTH_CHARS: usize = BALLOT_ID_LENGTH_BYTES * 2;

/// Records a failed publication task. The publication's transaction has ended
/// by then, so its rollback cannot erase the entry.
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
    let mut db = get_hasura_pool().await.get().await?;
    let tx = db.transaction().await?;
    let event = get_election_event_by_id(&tx, &task.tenant_id, event_id).await?;
    let board = get_election_event_board(event.bulletin_board_reference)
        .context("Election event is missing its electoral-log board")?;
    let log = ElectoralLog::new(&tx, &task.tenant_id, Some(event_id), &board).await?;
    let message = Message::ballot_publication_failure_message(
        EventIdString(event_id.to_owned()),
        BallotPublicationFailure {
            publication_id: BallotPublicationIdString(publication_id.to_owned()),
            task_id: task.id.clone(),
            stage,
            error: ErrorMessageString(error_message.to_owned()),
        },
        &log.sd,
        Some(task.executed_by_user.clone()),
    )?;
    let entry = store_event(&tx, log.queued(&task.tenant_id, &message)?).await?;
    tx.commit().await?;
    drop(db);
    dispatch_log_events([entry]);
    Ok(())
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

/// A signed entry written straight to its board, whose writer waits for it,
/// with the announcement of its admin's key ahead of it.
struct DirectEntry {
    board: String,
    deliveries: Vec<BoardDelivery<ElectoralLogMessage>>,
}

impl DirectEntry {
    /// Writes the entry, retrying a few times. The receipts of its deliveries
    /// make a retry after a lost answer harmless.
    #[instrument(skip(self), err)]
    async fn write(&self) -> Result<()> {
        retry_with_exponential_backoff(
            || async {
                let mut client = get_board_client().await?;
                persist_board_deliveries(&mut client, &self.board, &self.deliveries)
                    .await
                    .map(|_| ())
            },
            5,
            Duration::from_millis(100),
        )
        .await
    }
}

/// The queued event, signed by the admin, whose entry records a voter password
/// change. The caller stores it in the electoral-log outbox in
/// `hasura_transaction`, which also saves the admin's key when it is new.
#[instrument(skip_all, err)]
pub async fn voter_password_change_event(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<String>,
    admin: &ElectoralLogAdminContext,
    source: VoterPasswordChangeSource,
) -> Result<LogEventInput> {
    let electoral_log =
        admin_electoral_log(hasura_transaction, tenant_id, election_event_id, admin).await?;
    let body = voter_password_change_body(voter_id, voter_username.as_deref(), admin, source)?;
    electoral_log
        .user_event(
            tenant_id,
            election_event_id.to_string(),
            source.event_type().to_string(),
            body,
            Some(voter_id.to_string()),
            voter_username,
        )
        .context("Failed to build the voter password-change electoral-log entry")
}

/// Records an admin's voter password change, once it is made in Keycloak, in
/// a transaction of its own.
#[instrument(skip_all, err)]
pub async fn record_voter_password_change(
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
    let event = voter_password_change_event(
        &transaction,
        tenant_id,
        election_event_id,
        voter_id,
        voter_username,
        admin,
        source,
    )
    .await?;
    let entry = store_event(&transaction, event).await?;
    transaction
        .commit()
        .await
        .context("Failed to commit the password-change electoral-log transaction")?;
    drop(client);
    dispatch_log_events([entry]);
    Ok(())
}

/// The electoral log of an event whose entries `admin` signs.
async fn admin_electoral_log(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    admin: &ElectoralLogAdminContext,
) -> Result<ElectoralLog> {
    let election_event = get_election_event_by_id(hasura_transaction, tenant_id, election_event_id)
        .await
        .context("Failed to get the election event of the electoral log")?;
    let board = get_election_event_board(election_event.bulletin_board_reference)
        .context("Election event is missing its electoral-log board")?;
    ElectoralLog::for_admin_user(
        hasura_transaction,
        &board,
        tenant_id,
        election_event_id,
        &admin.user_id,
        admin.username.clone(),
    )
    .await
    .context("Failed to initialize the admin-signed electoral log")
}

const VOTER_BALLOTS_DISCARD_EVENT_TYPE: &str = "DISCARD_BALLOTS: VOTER_DISABLED";

#[derive(Serialize)]
struct VoterBallotsDiscardBody<'a> {
    action: &'static str,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
    cast_vote_ids: Vec<String>,
}

fn voter_ballots_discard_body(
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    cast_vote_ids: &[Uuid],
) -> Result<String> {
    serde_json::to_string(&VoterBallotsDiscardBody {
        action: "voter_ballots_discarded",
        voter: ElectoralLogUser {
            user_id: voter_id,
            username: voter_username,
        },
        initiated_by: ElectoralLogUser {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
        cast_vote_ids: cast_vote_ids.iter().map(Uuid::to_string).collect(),
    })
    .context("Failed to serialize voter ballot-discard electoral-log details")
}

/// The queued event whose entry names the ballots discarded when an admin
/// disables a voter, and that admin. The log worker builds the entry and signs
/// it with the board's system key, as it does for Keycloak's own events. The
/// caller stores the event in the electoral-log outbox, in the discard's
/// transaction.
#[instrument(skip_all, err)]
pub fn voter_ballots_discard_event(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    cast_vote_ids: &[Uuid],
) -> Result<LogEventInput> {
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(VOTER_BALLOTS_DISCARD_EVENT_TYPE.to_string()),
        user_id: Some(voter_id.to_string()),
        username: voter_username.map(str::to_string),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(voter_ballots_discard_body(
            voter_id,
            voter_username,
            admin,
            cast_vote_ids,
        )?),
        admin_signer: None,
    })
}

const VOTER_DELETE_EVENT_TYPE: &str = "VOTER_DELETE: ADMIN_PORTAL";

/// Where a voter edit came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VoterChangeSource {
    /// An admin edited the voter in the Admin Portal.
    AdminPortal,
    /// An admin applied a reconciliation file that changed the voter.
    Reconciliation,
}

impl VoterChangeSource {
    fn edit_event_type(self) -> &'static str {
        match self {
            Self::AdminPortal => "VOTER_EDIT: ADMIN_PORTAL",
            Self::Reconciliation => "VOTER_EDIT: RECONCILIATION",
        }
    }
}

/// The voter attributes whose previous and new values a voter-edit entry
/// records: those the tally reads when it runs. Any other attribute is
/// recorded by name only, as its value can be personal data and the
/// electoral log cannot be erased.
const VALUE_RECORDED_ATTRIBUTES: [&str; 4] = [
    AREA_ID_ATTR_NAME,
    AUTHORIZED_ELECTION_IDS_NAME,
    VOTE_WEIGHT_ATTR_NAME,
    DELEGATE_TO_ATTR_NAME,
];

/// A field's value before and after a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValueChange<T> {
    pub previous: T,
    pub new: T,
}

/// What a voter edit changed, as a voter-edit entry records it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VoterChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<ValueChange<Option<bool>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<ValueChange<Option<String>>>,
    /// A reconciliation file names the area, not its id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_name: Option<ValueChange<String>>,
    /// The changed attributes of `VALUE_RECORDED_ATTRIBUTES`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, ValueChange<Vec<String>>>,
    /// Every other changed field, by name only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed_fields: Vec<String>,
}

/// The fields a voter edit writes. A field it leaves out keeps its value;
/// attributes are merged into the voter's, as `KeycloakAdminClient::edit_user`
/// does.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoterEdit<'a> {
    pub enabled: Option<bool>,
    pub attributes: Option<&'a HashMap<String, Vec<String>>>,
    pub email: Option<&'a str>,
    pub first_name: Option<&'a str>,
    pub last_name: Option<&'a str>,
    pub username: Option<&'a str>,
}

fn sorted_values(values: Option<&Vec<String>>) -> Vec<String> {
    let mut values: Vec<String> = values.cloned().unwrap_or_default();
    values.sort_unstable();
    values
}

impl VoterChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// What `edit` changes in `current`, the voter as it was before the
    /// edit. A value written again unchanged, or attribute values in another
    /// order, are no change.
    pub fn from_edit(current: &User, edit: &VoterEdit<'_>) -> Self {
        let mut changes = Self::default();
        if let Some(new) = edit.enabled.filter(|new| current.enabled != Some(*new)) {
            changes.enabled = Some(ValueChange {
                previous: current.enabled,
                new: Some(new),
            });
        }
        // Keycloak stores usernames in lower case, as it does e-mail
        // addresses.
        if let Some(new) = edit
            .username
            .map(str::to_lowercase)
            .filter(|new| current.username.as_deref() != Some(new.as_str()))
        {
            changes.username = Some(ValueChange {
                previous: current.username.clone(),
                new: Some(new),
            });
        }
        let current_attributes = current.attributes.clone().unwrap_or_default();
        for (name, values) in edit.attributes.into_iter().flatten() {
            let previous = sorted_values(current_attributes.get(name));
            let new = sorted_values(Some(values));
            if previous == new {
                continue;
            }
            if VALUE_RECORDED_ATTRIBUTES.contains(&name.as_str()) {
                changes
                    .attributes
                    .insert(name.clone(), ValueChange { previous, new });
            } else {
                changes.changed_fields.push(name.clone());
            }
        }
        // Keycloak stores e-mail addresses in lower case.
        if edit.email.is_some_and(|new| {
            !current
                .email
                .as_deref()
                .is_some_and(|email| email.eq_ignore_ascii_case(new))
        }) {
            changes.changed_fields.push("email".to_string());
        }
        if edit
            .first_name
            .is_some_and(|new| current.first_name.as_deref() != Some(new))
        {
            changes.changed_fields.push("first_name".to_string());
        }
        if edit
            .last_name
            .is_some_and(|new| current.last_name.as_deref() != Some(new))
        {
            changes.changed_fields.push("last_name".to_string());
        }
        changes.changed_fields.sort_unstable();
        changes
    }

    /// Records a reconciliation change of the voter's area.
    pub fn record_area_name(&mut self, previous: &str, new: &str) {
        if previous != new {
            self.area_name = Some(ValueChange {
                previous: previous.to_string(),
                new: new.to_string(),
            });
        }
    }

    /// Records a reconciliation change of the voter's enabled state.
    pub fn record_enabled(&mut self, previous: bool, new: bool) {
        if previous != new {
            self.enabled = Some(ValueChange {
                previous: Some(previous),
                new: Some(new),
            });
        }
    }

    /// Records a reconciliation change of single-valued attributes.
    pub fn record_attributes(
        &mut self,
        previous: &HashMap<String, String>,
        new: &HashMap<String, String>,
    ) {
        for (name, new_value) in new {
            let previous_value = previous.get(name);
            if previous_value == Some(new_value) {
                continue;
            }
            if VALUE_RECORDED_ATTRIBUTES.contains(&name.as_str()) {
                self.attributes.insert(
                    name.clone(),
                    ValueChange {
                        previous: previous_value.cloned().into_iter().collect(),
                        new: vec![new_value.clone()],
                    },
                );
            } else if !self.changed_fields.contains(name) {
                self.changed_fields.push(name.clone());
            }
        }
        self.changed_fields.sort_unstable();
    }
}

#[derive(Serialize)]
struct VoterEditBody<'a> {
    action: &'static str,
    source: VoterChangeSource,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
    changes: &'a VoterChanges,
}

/// The queued event whose entry records a voter edit: the voter, the admin
/// who made it and what it changed. Like the ballot-discard event, the log
/// worker builds the entry and signs it with the board's system key; the
/// caller stores the event in the electoral-log outbox.
#[instrument(skip_all, err)]
pub fn voter_edit_event(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
    source: VoterChangeSource,
    changes: &VoterChanges,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&VoterEditBody {
        action: "voter_edited",
        source,
        voter: ElectoralLogUser {
            user_id: voter_id,
            username: voter_username,
        },
        initiated_by: ElectoralLogUser {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
        changes,
    })
    .context("Failed to serialize voter-edit electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(source.edit_event_type().to_string()),
        user_id: Some(voter_id.to_string()),
        username: voter_username.map(str::to_string),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
        admin_signer: None,
    })
}

#[derive(Serialize)]
struct VoterDeleteBody<'a> {
    action: &'static str,
    voter: ElectoralLogUser<'a>,
    initiated_by: ElectoralLogUser<'a>,
}

/// The queued event whose entry records that an admin deleted a voter in
/// the Admin Portal.
#[instrument(skip_all, err)]
pub fn voter_delete_event(
    tenant_id: &str,
    election_event_id: &str,
    voter_id: &str,
    voter_username: Option<&str>,
    admin: &ElectoralLogAdminContext,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&VoterDeleteBody {
        action: "voter_deleted",
        voter: ElectoralLogUser {
            user_id: voter_id,
            username: voter_username,
        },
        initiated_by: ElectoralLogUser {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
    })
    .context("Failed to serialize voter-delete electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(VOTER_DELETE_EVENT_TYPE.to_string()),
        user_id: Some(voter_id.to_string()),
        username: voter_username.map(str::to_string),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
        admin_signer: None,
    })
}

/// The error of a step that ran after a voter edit whose electoral-log entry
/// failed, naming both. The edit is in Keycloak whatever happens next, so a
/// failed entry does not stop the steps the edit still owes: its error is
/// reported once they have run.
pub fn with_entry_error(error: String, entry_error: Option<&str>) -> String {
    match entry_error {
        Some(entry_error) => format!("{error}; {entry_error}"),
        None => error,
    }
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
        .write()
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
    .write()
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
) -> Result<DirectEntry> {
    let electoral_log =
        admin_electoral_log(transaction, tenant_id, election_event_id, admin).await?;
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
    electoral_log.direct_entry(tenant_id, message)
}

pub struct ElectoralLog {
    pub(crate) sd: SigningData,
    pub(crate) elog_database: String,
    /// The admin whose key signs the entries, if it is not the system's.
    pub(crate) admin_signer: Option<AdminSigner>,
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
    #[instrument(err, name = "ElectoralLog::new")]
    pub async fn new(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id_opt: Option<&str>,
        elog_database: &str,
    ) -> Result<Self> {
        let election_event_id =
            election_event_id_opt.ok_or(anyhow!("Election event id is required"))?;

        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;

        Ok(ElectoralLog {
            sd: SigningData::new(
                protocol_manager.get_signing_key().clone(),
                "",
                protocol_manager.get_signing_key().clone(),
            ),
            elog_database: elog_database.to_string(),
            admin_signer: None,
        })
    }

    #[instrument(skip(sender_sk), err)]
    pub async fn new_from_sk(
        hasura_transaction: &Transaction<'_>,
        tenant_id: &str,
        election_event_id: &str,
        elog_database: &str,
        sender_sk: &StrandSignatureSk,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();

        Ok(ElectoralLog {
            sd: SigningData::new(sender_sk.clone(), "", system_sk),
            elog_database: elog_database.to_string(),
            admin_signer: None,
        })
    }

    /// Construct a system-authored audit message using an already loaded key.
    /// The empty sender name preserves the system identity used by `new` and
    /// `new_from_sk`; voter attribution belongs in the message's actor fields.
    pub fn for_system_with_signing_key(elog_database: &str, system_sk: &StrandSignatureSk) -> Self {
        Self {
            sd: SigningData::new(system_sk.clone(), "", system_sk.clone()),
            elog_database: elog_database.to_string(),
            admin_signer: None,
        }
    }

    /// Reuses an election's already loaded system signing key. This is the
    /// same signing identity as `for_voter`, without another database lookup.
    pub fn for_voter_with_signing_key(
        elog_database: &str,
        user_id: &str,
        system_sk: &StrandSignatureSk,
    ) -> Self {
        Self {
            sd: SigningData::new(system_sk.clone(), user_id, system_sk.clone()),
            elog_database: elog_database.to_string(),
            admin_signer: None,
        }
    }

    /// Returns an electoral log whose entries name the given voter as their
    /// sender. The system's key signs them, for the sender too.
    #[instrument(skip(voter_signing_key), err)]
    pub async fn for_voter(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        event_id: &str,
        user_id: &str,
        voter_signing_key: &Option<StrandSignaturePk>,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();

        Ok(ElectoralLog {
            sd: SigningData::new(system_sk.clone(), user_id, system_sk),
            elog_database: elog_database.to_string(),
            admin_signer: None,
        })
    }

    /// Returns an electoral log whose entries have the given admin as the
    /// signing sender, as well as the system signer.
    ///
    /// The admin's key is read from the vault, or generated in
    /// `hasura_transaction` if they have none (see
    /// `vault::get_admin_user_signing_key`).
    #[instrument(err, skip(hasura_transaction))]
    pub async fn for_admin_user(
        hasura_transaction: &Transaction<'_>,
        elog_database: &str,
        tenant_id: &str,
        election_event_id: &str,
        user_id: &str,
        username: Option<String>,
    ) -> Result<Self> {
        let protocol_manager = get_protocol_manager::<RistrettoCtx>(
            hasura_transaction,
            tenant_id,
            Some(election_event_id),
            elog_database,
        )
        .await?;
        let system_sk = protocol_manager.get_signing_key().clone();
        let sk = vault::get_admin_user_signing_key(hasura_transaction, tenant_id, user_id).await?;

        Ok(ElectoralLog {
            sd: SigningData::new(sk, "", system_sk),
            elog_database: elog_database.to_string(),
            admin_signer: Some(AdminSigner {
                user_id: user_id.to_string(),
                username,
            }),
        })
    }

    /// The delivery that announces an admin's public key in this log, signed
    /// by the system key. It goes ahead of the admin's entries, and its
    /// identity is the key's, so the log has it once however many of them
    /// bring it. The statement names no election event: an admin has one key
    /// for all the events of their tenant.
    pub(crate) fn admin_key_announcement(
        &self,
        tenant_id: &str,
        admin: &AdminSigner,
        pk_der_b64: &str,
    ) -> Result<BoardDelivery<ElectoralLogMessage>> {
        let message = Message::admin_public_key_message(
            TenantIdString(tenant_id.to_string()),
            Some(admin.user_id.clone()),
            admin.username.clone(),
            PublicKeyDerB64(pk_der_b64.to_string()),
            &self.sd.for_the_system(),
            None,
            None,
        )?;
        let identity = format!("admin-key:{tenant_id}:{}:{pk_der_b64}", admin.user_id);
        Ok(BoardDelivery {
            delivery_id: sha256_hex(identity.as_bytes()),
            payload_hash: sha256_hex(pk_der_b64.as_bytes()),
            messages: vec![(&message).try_into()?],
        })
    }

    /// An entry of this log to write straight to its board.
    fn direct_entry(&self, tenant_id: &str, entry: ElectoralLogMessage) -> Result<DirectEntry> {
        let entry_hash = sha256_hex(&entry.message);
        let announcement = self
            .admin_signer
            .as_ref()
            .map(|admin| self.admin_key_announcement(tenant_id, admin, &entry.sender_pk))
            .transpose()?;
        let entry = BoardDelivery {
            delivery_id: sha256_hex(format!("direct:{entry_hash}").as_bytes()),
            payload_hash: entry_hash,
            messages: vec![entry],
        };
        Ok(DirectEntry {
            board: self.elog_database.clone(),
            deliveries: announcement.into_iter().chain([entry]).collect(),
        })
    }

    /// The event that queues a signed message, to be stored in the outbox. A
    /// message the board could not hold is refused here, with its change,
    /// rather than by the dispatcher once the change is made.
    fn queued(&self, tenant_id: &str, message: &Message) -> Result<LogEventInput> {
        let row: ElectoralLogMessage = message
            .try_into()
            .context("Error converting a Message into an ElectoralLogMessage")?;
        row.check_column_limits()?;
        Ok(LogEventInput {
            election_event_id: message.statement.head.event.0.clone(),
            message_type: LogMessageType::Internal,
            user_id: message.user_id.clone(),
            username: message.username.clone(),
            tenant_id: tenant_id.to_string(),
            body: LogEventBody::Plain(
                serde_json::to_string(&row).context("Error serializing ElectoralLogMessage")?,
            ),
            admin_signer: self.admin_signer.clone(),
        })
    }

    /// The signed CastVote event of an accepted vote, ready to be delivered.
    #[instrument(skip(self, pseudonym_h, vote_h))]
    pub fn cast_vote_event(
        &self,
        tenant_id: String,
        event_id: String,
        election_id: Option<String>,
        pseudonym_h: PseudonymHash,
        vote_h: CastVoteHash,
        voter_ip: String,
        voter_country: String,
        voter_id: String,
        voter_username: Option<String>,
        area_id: String,
        voting_channel: String,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id.clone());
        let election = ElectionIdString(election_id);
        let ip = VoterIpString(voter_ip);
        let country = VoterCountryString(voter_country);
        let message = Message::cast_vote_with_channel_message(
            event,
            election,
            pseudonym_h,
            vote_h,
            &self.sd,
            ip,
            country,
            VotingChannelString(voting_channel),
            Some(voter_id.clone()),
            voter_username.clone(),
            area_id,
        )?;
        let board_message: ElectoralLogMessage = (&message)
            .try_into()
            .with_context(|| "Error converting cast-vote Message into ElectoralLogMessage")?;
        let input = LogEventInput {
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            user_id: Some(voter_id),
            username: voter_username,
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing ElectoralLogMessage")?,
            ),
            admin_signer: None,
        };
        Ok(input)
    }

    #[instrument(skip(self, pseudonym_h))]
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
        let input = self.cast_vote_error_event(
            tenant_id.clone(),
            event_id.clone(),
            election_id,
            pseudonym_h,
            error,
            voter_ip,
            voter_country,
            voter_id,
            voter_username,
            area_id,
        )?;
        // Through the outbox, as an accepted vote's entry: the refused voter
        // does not wait for RabbitMQ, and the entry is kept while it is down.
        record_log_event(&tenant_id, &event_id, input).await
    }

    /// The queued event whose entry records a refused vote.
    #[allow(clippy::too_many_arguments)]
    pub fn cast_vote_error_event(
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
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id.clone());
        let election = ElectionIdString(election_id);
        let error = CastVoteErrorString(error);
        let ip = VoterIpString(voter_ip);
        let country = VoterCountryString(voter_country);

        let message = Message::cast_vote_error_message(
            event,
            election,
            pseudonym_h,
            error,
            &self.sd,
            ip,
            country,
            Some(voter_id.clone()),
            area_id,
        )?;
        let board_message: ElectoralLogMessage = (&message).try_into().with_context(|| {
            "Error converting Message::cast_vote_error_message into ElectoralLogMessage"
        })?;
        let input = LogEventInput {
            election_event_id: event_id,
            message_type: LogMessageType::Internal,
            user_id: Some(voter_id),
            username: voter_username.clone(),
            tenant_id,
            body: LogEventBody::Plain(
                serde_json::to_string(&board_message)
                    .with_context(|| "Error serializing post cast vote")?,
            ),
            admin_signer: None,
        };
        Ok(input)
    }

    #[instrument(skip(self))]
    pub fn phone_blacklist_entry_created_event(
        &self,
        tenant_id: &str,
        event_id: String,
        number_e164: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let message = Message::phone_blacklist_entry_created_message(
            event,
            PhoneE164String(number_e164),
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn phone_blacklist_entry_deleted_event(
        &self,
        tenant_id: &str,
        event_id: String,
        number_e164: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let message = Message::phone_blacklist_entry_deleted_message(
            event,
            PhoneE164String(number_e164),
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip_all, fields(direction = %direction, api_name = %api_name), err)]
    pub fn external_api_request_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_id: Option<String>,
        voter_id: Option<String>,
        voter_username: Option<String>,
        area_id: Option<String>,
        direction: ExtApiRequestDirection,
        api_name: ExtApiName,
        operation: String,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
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
            area_id,
        )?;

        self.queued(tenant_id, &message)
    }

    /// The entry of a third-party voter registry reconciliation run event (patch
    /// generation or applying the Sequent-side diff) — see
    /// `windmill::services::datafix::reconciliation`. Named for the general
    /// capability, not the specific integration (Datafix) that first needed
    /// it.
    #[instrument(skip(self), fields(kind = %kind), err)]
    pub fn external_reconciliation_event(
        &self,
        tenant_id: &str,
        event_id: String,
        kind: ExternalReconciliationKind,
        sequence: i64,
        generated_at: i64,
        input_sha256: String,
        output_sha256: Option<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);

        let message = Message::external_reconciliation_message(
            event,
            kind,
            ExternalReconciliationSequenceString(sequence.to_string()),
            ExternalReconciliationGeneratedAtString(generated_at.to_string()),
            ExternalReconciliationInputHashString(input_sha256),
            ExternalReconciliationOutputHashString(output_sha256),
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn results_publication_action_event(
        &self,
        tenant_id: &str,
        event_id: String,
        details: ResultsPublicationDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let message = Message::results_publication_action_message(
            EventIdString(event_id),
            details,
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn election_published_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        ballot_pub_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids.clone());
        let ballot_pub_id = BallotPublicationIdString(ballot_pub_id);

        let message = Message::election_published_message(
            event,
            election,
            ballot_pub_id,
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn election_open_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));
        let message = Message::election_open_message(
            event,
            election,
            elections_ids,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn election_pause_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_id: Option<String>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        let message = Message::election_pause_message(
            event,
            election,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn election_close_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election = election_id.map(|id| ElectionIdString(Some(id)));

        let message = Message::election_close_message(
            event,
            election,
            elections_ids,
            voting_channel,
            &self.sd,
            user_id,
            username,
        )?;

        self.queued(tenant_id, &message)
    }

    /// The queued event of something an admin did to a voter's account, whose
    /// signed details name the voter.
    fn user_event(
        &self,
        tenant_id: &str,
        event_id: String,
        event_type: String,
        details: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let message = Message::keycloak_user_event(
            EventIdString(event_id),
            KeycloakEventTypeString(event_type),
            ErrorMessageString(details),
            user_id,
            username,
            &self.sd,
            None,
        )?;
        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn keygen_event(
        &self,
        tenant_id: &str,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);

        let message = Message::keygen_message(event, &self.sd, user_id, username, election_id)?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn key_insertion_start_event(
        &self,
        tenant_id: &str,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_ids_vec: Option<Vec<String>>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);

        let message =
            Message::key_insertion_start(event, &self.sd, user_id, username, election_ids)?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn key_insertion_event(
        &self,
        tenant_id: &str,
        event_id: String,
        trustee_name: String,
        user_id: Option<String>,
        username: Option<String>,
        election_ids_vec: Option<Vec<String>>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let trustee_name = TrusteeNameString(trustee_name);
        let election_ids = flatten_election_ids(election_ids_vec);

        let message = Message::key_insertion_message(
            event,
            trustee_name,
            &self.sd,
            user_id,
            username,
            election_ids,
        )?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn tally_open_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        let message = Message::tally_open_message(event, election, &self.sd, user_id, username)?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub(crate) fn tally_close_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        let message = Message::tally_close_message(event, election, &self.sd, user_id, username)?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn send_template_event(
        &self,
        tenant_id: &str,
        message: Option<String>,
        event_id: String,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election = ElectionIdString(election_id);

        let message = Message::send_template(
            event, election, &self.sd, user_id, username, message, area_id,
        )
        .map_err(|e| anyhow!("Error sending template: {e:?}"))?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn tally_resumed_with_resolution_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        let message =
            Message::tally_resumed_with_resolution(event, election, resolution_ids, &self.sd)
                .map_err(|e| anyhow!("Error building tally resumed with resolution: {e:?}"))?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn tally_paused_pending_resolution_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);

        let message =
            Message::tally_paused_pending_resolutions(event, election, resolution_ids, &self.sd)
                .map_err(|e| anyhow!("Error building tally paused pending resolution: {e:?}"))?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn tally_tie_resolved_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);
        let contest = ContestIdString(contest_id);

        let message = Message::tally_tie_resolved(
            event,
            election,
            contest,
            resolution_id,
            &self.sd,
            user_id,
            username,
        )
        .map_err(|e| anyhow!("Error building tally tie resolved: {e:?}"))?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub fn tally_tie_resolution_updated_event(
        &self,
        tenant_id: &str,
        event_id: String,
        election_ids_vec: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<LogEventInput> {
        let event = EventIdString(event_id);
        let election_ids = flatten_election_ids(election_ids_vec);
        let election = ElectionIdString(election_ids);
        let contest = ContestIdString(contest_id);

        let message = Message::tally_tie_resolution_updated(
            event,
            election,
            contest,
            resolution_id,
            &self.sd,
            user_id,
            username,
        )
        .map_err(|e| anyhow!("Error building tally tie resolution updated: {e:?}"))?;

        self.queued(tenant_id, &message)
    }

    #[instrument(skip(self))]
    pub async fn post_certificate_auth_event(
        &self,
        tenant_id: &str,
        event_id: String,
        action: CertificateAuthEventAction,
        subject_dns: Vec<String>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let event = EventIdString(event_id);
        let message = Message::certificate_auth_event_message(
            event,
            action,
            subject_dns,
            &self.sd,
            user_id,
            username,
        )?;
        self.direct_entry(tenant_id, (&message).try_into()?)?
            .write()
            .await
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
        let error_message = ErrorMessageString(error_message);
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
        .map_err(|e| anyhow!("Error creating send template message: {:?}", e))?;
        let board_message: ElectoralLogMessage = message.try_into()?;
        Ok(board_message)
    }

    #[instrument(skip(self))]
    pub async fn import_from_csv(&self, logs_file: &NamedTempFile) -> Result<()> {
        let batch_size: usize = PgConfig::from_env()?.default_sql_batch_size.try_into()?;
        let mut rdr = csv::Reader::from_reader(logs_file);

        let mut client = get_board_client().await?;
        client.open_session(self.elog_database.as_str()).await?;
        let tx = client.new_tx(TxMode::ReadWrite).await?;

        // Allocate a vector with capacity equal to the batch size.
        let mut messages: Vec<ElectoralLogMessage> = Vec::with_capacity(batch_size);

        for result in rdr.deserialize() {
            let row: ElectoralLogRow =
                result.map_err(|err| anyhow::Error::new(err).context("Failed to read CSV row"))?;
            let message: &Message =
                &Message::strand_deserialize(&general_purpose::STANDARD_NO_PAD.decode(&row.data)?)
                    .map_err(|err| anyhow!("Failed to deserialize message: {:?}", err))?;
            let electoral_log_message: ElectoralLogMessage = message.try_into()?;
            messages.push(electoral_log_message);

            // Once we reach the batch size, flush the batch.
            if messages.len() >= batch_size {
                client
                    .insert_electoral_log_messages_batch(&tx, &messages)
                    .await?;
                messages.clear();
            }
        }

        // Flush any remaining messages that didn't complete a full batch.
        if !messages.is_empty() {
            client
                .insert_electoral_log_messages_batch(&tx, &messages)
                .await?;
        }

        client.commit(&tx).await?;
        client.close_session().await?;
        Ok(())
    }
}

// Enumeration for the valid fields in the immudb table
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
}

#[derive(Deserialize, Debug, Default, Clone)]
pub struct GetElectoralLogBody {
    pub tenant_id: String,
    pub election_event_id: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub filter: Option<HashMap<OrderField, String>>,
    pub order_by: Option<HashMap<OrderField, OrderDirection>>,
    pub election_id: Option<String>,
    pub area_ids: Option<Vec<String>>,
    pub only_with_user: Option<bool>,
    pub statement_kind: Option<StatementType>,
}

impl GetElectoralLogBody {
    fn page_limit(&self, pg_config: &PgConfig) -> Result<usize> {
        pg_config.page_limit(self.limit.unwrap_or(pg_config.default_sql_limit.into()))
    }

    // Returns the SQL clauses related to the request along with the parameters
    #[instrument(skip_all)]
    fn as_sql(&self, to_count: bool) -> Result<(String, Vec<NamedParam>)> {
        let mut clauses = Vec::new();
        let mut params = Vec::new();

        // Handle filters
        if let Some(filters_map) = &self.filter {
            let mut where_clauses = Vec::new();

            for (field, value) in filters_map {
                info!("Filtering by {field}");
                let param_name = format!("param_{field}");
                match field {
                    OrderField::Id => { // sql INTEGER type
                        let int_value: i64 = value.parse()?;
                        where_clauses.push(format!("id = @{}", param_name));
                        params.push(create_named_param(param_name, Value::N(int_value)));
                    }
                    OrderField::SenderPk | OrderField::UserId | OrderField::Username | OrderField::BallotId | OrderField::StatementKind | OrderField::Version => { // sql VARCHAR type
                        where_clauses.push(format!("{field} LIKE @{}", param_name));
                        params.push(create_named_param(param_name, Value::S(value.to_string())));
                    }
                    OrderField::StatementTimestamp | OrderField::Created => { // sql TIMESTAMP type
                        // these have their own column and are inside of Message´s column as well
                        let datetime = ISO8601::to_date_utc(&value)
                            .map_err(|err| anyhow!("Failed to parse timestamp: {:?}", err))?;
                        let ts: i64 = datetime.timestamp();
                        let ts_end: i64 = ts + 60; // Search along that minute, the second is not specified by the front.
                        let param_name_end = format!("{param_name}_end");
                        where_clauses.push(format!("{field} >= @{} AND {field} < @{}", param_name, param_name_end));
                        params.push(create_named_param(param_name, Value::Ts(ts)));
                        params.push(create_named_param(param_name_end, Value::Ts(ts_end)));
                    }
                    OrderField::EventType | OrderField::LogType | OrderField::Description // these have no column but are inside of Message
                    | OrderField::Message => {} // Message column is sql BLOB type and it´s encrypted so we can't search it without expensive operations
                }
            }

            if !where_clauses.is_empty() {
                clauses.push(format!("WHERE {}", where_clauses.join(" AND ")));
            }
        };

        // Build a single extra clause.
        // This clause returns rows if:
        // - @election_filter is non-empty and matches election_id, OR
        // - @area_filter is non-empty and matches area_id, OR
        // - Both election_id and area_id are either '' or NULL. (General to all elections log)
        let mut extra_where_clauses = Vec::new();
        if self.election_id.is_some() || self.area_ids.is_some() {
            let mut conds = Vec::new();

            if let Some(election) = &self.election_id {
                if !election.is_empty() {
                    params.push(create_named_param(
                        "param_election".to_string(),
                        Value::S(election.clone()),
                    ));
                    conds.push("election_id LIKE @param_election".to_string());
                }
            }

            if let Some(area_ids) = &self.area_ids {
                if !area_ids.is_empty() {
                    let placeholders: Vec<String> = area_ids
                        .iter()
                        .enumerate()
                        .map(|(i, _)| format!("@param_area{}", i))
                        .collect();
                    for (i, area) in area_ids.into_iter().enumerate() {
                        let param_name = format!("param_area{}", i);
                        params.push(create_named_param(
                            param_name.clone(),
                            Value::S(area.clone()),
                        ));
                    }
                    conds.push(format!(
                        "(@param_area0 <> '' AND area_id IN ({}))",
                        placeholders.join(", ")
                    ));
                }
            }

            // if neither filter matches, return logs where both fields are empty or NULL.
            conds.push(
                "((election_id = '' OR election_id IS NULL) AND (area_id = '' OR area_id IS NULL))"
                    .to_string(),
            );

            extra_where_clauses.push(format!("({})", conds.join(" OR ")));
        }

        // Handle only_with_user
        if self.only_with_user.unwrap_or(false) {
            extra_where_clauses.push("(user_id IS NOT NULL AND user_id <> '')".to_string());
        }

        // Handle
        if let Some(statement_kind) = &self.statement_kind {
            params.push(create_named_param(
                "param_statement_kind".to_string(),
                Value::S(statement_kind.to_string()),
            ));
            extra_where_clauses.push("(statement_kind = @param_statement_kind)".to_string());
        }

        if !extra_where_clauses.is_empty() {
            match clauses.len() {
                0 => {
                    clauses.push(format!("WHERE {}", extra_where_clauses.join(" AND ")));
                }
                _ => {
                    let where_clause = clauses.pop().ok_or(anyhow!("Empty clause"))?;
                    clauses.push(format!(
                        "{} AND {}",
                        where_clause,
                        extra_where_clauses.join(" AND ")
                    ));
                }
            }
        }

        // Handle order_by
        if !to_count && self.order_by.is_some() {
            let order_by_clauses: Vec<String> = self
                .order_by
                .as_ref()
                .ok_or(anyhow!("Empty order clause"))?
                .iter()
                .map(|(field, direction)| format!("{field} {direction}"))
                .collect();
            if order_by_clauses.len() > 0 {
                clauses.push(format!("ORDER BY {}", order_by_clauses.join(", ")));
            }
        }

        // Handle limit
        if !to_count {
            let limit_param_name = String::from("limit");
            let limit = i64::try_from(self.page_limit(&PgConfig::from_env()?)?)?;
            clauses.push(format!("LIMIT @{limit_param_name}"));
            params.push(create_named_param(limit_param_name, Value::N(limit)));
        }

        // Handle offset
        if !to_count && self.offset.is_some() {
            let offset_param_name = String::from("offset");
            let offset = std::cmp::max(self.offset.unwrap_or(0), 0);
            clauses.push(format!("OFFSET @{}", offset_param_name));
            params.push(create_named_param(offset_param_name, Value::N(offset)));
        }

        Ok((clauses.join(" "), params))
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
        let deserialized_message = Message::strand_deserialize(&elog_msg.message)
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

impl TryFrom<&Row> for ElectoralLogRow {
    type Error = anyhow::Error;

    fn try_from(row: &Row) -> Result<Self, Self::Error> {
        let mut id = 0;
        let mut created: i64 = 0;
        let mut sender_pk = String::from("");
        let mut statement_timestamp: i64 = 0;
        let mut statement_kind = String::from("");
        let mut message = vec![];
        let mut user_id = None;
        let mut username = None;

        for (column, value) in row.columns.iter().zip(row.values.iter()) {
            match column.as_str() {
                c if c.ends_with(".id)") => {
                    assign_value!(Value::N, value, id)
                }
                c if c.ends_with(".created)") => {
                    assign_value!(Value::Ts, value, created)
                }
                c if c.ends_with(".sender_pk)") => {
                    assign_value!(Value::S, value, sender_pk)
                }
                c if c.ends_with(".statement_timestamp)") => {
                    assign_value!(Value::Ts, value, statement_timestamp)
                }
                c if c.ends_with(".statement_kind)") => {
                    assign_value!(Value::S, value, statement_kind)
                }
                c if c.ends_with(".message)") => {
                    assign_value!(Value::Bs, value, message)
                }
                c if c.ends_with(".user_id)") => match value.value.as_ref() {
                    Some(Value::S(inner)) => user_id = Some(inner.clone()),
                    Some(Value::Null(_)) => user_id = None,
                    None => user_id = None,
                    _ => return Err(anyhow!("invalid column value for 'user_id'")),
                },
                c if c.ends_with(".username)") => match value.value.as_ref() {
                    Some(Value::S(inner)) => username = Some(inner.clone()),
                    Some(Value::Null(_)) => username = None,
                    None => username = None,
                    _ => return Err(anyhow!("invalid column value for 'username'")),
                },
                _ => return Err(anyhow!("invalid column found '{}'", column.as_str())),
            }
        }

        let deserialized_message =
            Message::strand_deserialize(&message).with_context(|| "Error deserializing message")?;
        let serialized = general_purpose::STANDARD_NO_PAD.encode(message);
        Ok(ElectoralLogRow {
            id,
            created,
            statement_timestamp,
            statement_kind,
            message: serde_json::to_string_pretty(&deserialized_message)
                .with_context(|| "Error serializing message to json")?,
            data: serialized,
            user_id,
            username,
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct CastVoteEntry {
    pub statement_timestamp: i64,
    pub statement_kind: String,
    pub ballot_id: String,
    pub username: Option<String>,
    pub message: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct CastVoteMessagesOutput {
    pub list: Vec<CastVoteEntry>,
    pub total: usize,
}

impl CastVoteEntry {
    pub fn from_elog_message(
        entry: &ElectoralLogMessage,
        viewer_user_id: &str,
    ) -> Result<Option<Self>, anyhow::Error> {
        let ballot_id = entry.ballot_id.clone().unwrap_or_default();
        let username = entry.username.clone();
        let message: &Message = &Message::strand_deserialize(&entry.message)
            .map_err(|err| anyhow!("Failed to deserialize message: {:?}", err))?;
        let message = Some(message.to_string());

        Ok(Some(
            CastVoteEntry {
                statement_timestamp: entry.statement_timestamp,
                statement_kind: StatementType::CastVote.to_string(),
                ballot_id,
                username,
                message,
            }
            .shown_to(entry.user_id.as_deref(), viewer_user_id),
        ))
    }

    /// The username and the signed statement (pseudonym, IP and country) tie a
    /// Ballot ID to a voter, so a voter gets them only for their own entries.
    pub fn shown_to(self, entry_user_id: Option<&str>, viewer_user_id: &str) -> Self {
        match entry_user_id {
            Some(entry_user_id) if !entry_user_id.is_empty() && entry_user_id == viewer_user_id => {
                self
            }
            _ => CastVoteEntry {
                username: None,
                message: None,
                ..self
            },
        }
    }
}

#[instrument(err)]
pub async fn list_electoral_log(input: GetElectoralLogBody) -> Result<DataList<ElectoralLogRow>> {
    let mut client: Client = get_immudb_client().await?;
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );

    event!(Level::INFO, "database name = {board_name}");
    client.open_session(&board_name).await?;
    let (clauses, params) = input.as_sql(false)?;
    let (clauses_to_count, count_params) = input.as_sql(true)?;
    info!("clauses ?:= {clauses}");
    let sql = format!(
        r#"
        SELECT
            id,
            created,
            sender_pk,
            statement_timestamp,
            statement_kind,
            message,
            user_id,
            username
        FROM electoral_log_messages
        {clauses}
        "#,
    );
    info!("query: {sql}");
    let sql_query_response = client.streaming_sql_query(&sql, params).await?;

    let limit = input.page_limit(&PgConfig::from_env()?)?;
    info!("list_electoral_log: limit = {}", limit);
    let mut rows: Vec<ElectoralLogRow> = Vec::with_capacity(limit);
    let mut resp_stream = sql_query_response.into_inner();
    while let Some(streaming_batch) = resp_stream.next().await {
        let items = streaming_batch?
            .rows
            .iter()
            .map(ElectoralLogRow::try_from)
            .collect::<Result<Vec<ElectoralLogRow>>>()?;
        rows.extend(items);
    }

    let sql = format!(
        r#"
        SELECT
            COUNT(*)
        FROM electoral_log_messages
        {clauses_to_count}
        "#,
    );
    let sql_query_response = client.sql_query(&sql, count_params).await?;
    let mut rows_iter = sql_query_response
        .get_ref()
        .rows
        .iter()
        .map(Aggregate::try_from);

    let aggregate = rows_iter
        // get the first item
        .next()
        // unwrap the Result and Option
        .ok_or(anyhow!("No aggregate found"))??;

    client.close_session().await?;
    Ok(DataList {
        items: rows,
        total: TotalAggregate {
            aggregate: aggregate,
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
        // immudb evaluates LIKE as a regular expression: anchor it to match a prefix.
        cols_match_select.insert(
            ElectoralLogVarCharColumn::BallotId,
            (SqlCompOperators::Like, format!("^{ballot_id_filter}")),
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

/// The order of a voter's request, keeping only columns every voter can see:
/// sorting by one that's blanked on other voters' rows, such as `username`,
/// would give that row's value away through its position.
fn public_cast_vote_order(
    order_by: Option<HashMap<OrderField, OrderDirection>>,
) -> Option<HashMap<OrderField, OrderDirection>> {
    let public_order: HashMap<_, _> = order_by?
        .into_iter()
        .filter(|(field, _)| {
            matches!(
                field,
                OrderField::Id
                    | OrderField::Created
                    | OrderField::StatementTimestamp
                    | OrderField::StatementKind
                    | OrderField::BallotId
            )
        })
        .collect();
    (!public_order.is_empty()).then_some(public_order)
}

/// Whether a batch that returned `rows_fetched` rows from the board is past the last one.
fn is_last_cast_vote_batch(rows_fetched: usize) -> bool {
    rows_fetched == 0
}

/// Returns the entries for statement_kind = "CastVote" which ballot_id starts with the input
/// ballot_id_filter, which is restricted to an even number of hex characters, so that can be
/// converted to a byte array
#[instrument(skip_all, err)]
pub async fn list_cast_vote_messages(
    input: GetElectoralLogBody,
    ballot_id_filter: &str,
    user_id: &str,
    username: &str,
) -> Result<CastVoteMessagesOutput> {
    let ballot_id_filter = normalize_ballot_id_filter(ballot_id_filter)?;
    let ballot_id_filter = ballot_id_filter.as_str();
    // The limits are used to cut the output after filtering the ballot id.
    // Because ballot_id cannot be filtered at SQL level the sql limit is constant
    let (output_limit, mut offset) = cast_vote_page(input.limit, input.offset);
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );
    info!("database name = {board_name}");
    let order_by = public_cast_vote_order(input.order_by.clone());
    let election_id = input.election_id.clone().unwrap_or_default();

    let limit: i64 = match ballot_id_filter.is_empty() {
        false => IMMUDB_ROWS_LIMIT as i64, // When there is a filter, need to fetch all entries by batches.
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
        let (electoral_log_messages, rows_fetched) = client
            .get_electoral_log_messages_filtered_with_row_count(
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
        // Rows that fail conversion are skipped: only a query that returns no rows at all
        // has reached the end, a batch of skipped rows doesn't.
        if is_last_cast_vote_batch(rows_fetched) {
            break;
        }

        let t_entries = electoral_log_messages.len();
        info!("Got {t_entries} entries. Offset: {offset}, limit: {limit}, total: {total}");
        for message in electoral_log_messages.iter() {
            match CastVoteEntry::from_elog_message(&message, user_id)? {
                Some(entry) if !ballot_id_filter.is_empty() => {
                    // If there is filter exit at the first match
                    filter_matched = true;
                    list.push(entry);
                }
                Some(entry) => {
                    // Add all the entries till the limit, when there is no filter
                    list.push(entry);
                }
                None => {}
            }
            if (list.len() as i64) >= output_limit || filter_matched {
                break;
            }
        }
        offset += limit;
    }

    Ok(CastVoteMessagesOutput { list, total })
}

#[instrument(err)]
pub async fn count_electoral_log(input: GetElectoralLogBody) -> Result<i64> {
    let mut client = get_immudb_client().await?;
    let slug = std::env::var("ENV_SLUG").with_context(|| "missing env var ENV_SLUG")?;
    let board_name = get_event_board(
        input.tenant_id.as_str(),
        input.election_event_id.as_str(),
        &slug,
    );

    info!("board name: {board_name}");
    client.open_session(&board_name).await?;

    let (clauses_to_count, count_params) = input.as_sql(true)?;
    let sql = format!(
        r#"
        SELECT COUNT(*)
        FROM electoral_log_messages
        {clauses_to_count}
        "#,
    );

    info!("query: {sql}");

    let sql_query_response = client.sql_query(&sql, count_params).await?;

    let mut rows_iter = sql_query_response
        .get_ref()
        .rows
        .iter()
        .map(Aggregate::try_from);
    let aggregate = rows_iter
        .next()
        .ok_or_else(|| anyhow!("No aggregate found"))??;

    client.close_session().await?;
    Ok(aggregate.count as i64)
}

#[cfg(test)]
mod page_limit_tests {
    use super::*;

    fn body_with_limit(limit: Option<i64>) -> GetElectoralLogBody {
        GetElectoralLogBody {
            limit,
            ..Default::default()
        }
    }

    #[test]
    fn page_limit_is_capped_by_low_sql_limit() {
        let pg_config = PgConfig::default();
        let low_sql_limit = usize::try_from(pg_config.low_sql_limit).unwrap();
        for limit in [i64::from(i32::MAX), i64::MAX / 1024] {
            assert_eq!(
                body_with_limit(Some(limit)).page_limit(&pg_config).unwrap(),
                low_sql_limit
            );
        }
    }

    #[test]
    fn page_limit_keeps_a_smaller_request() {
        let page_limit = body_with_limit(Some(25)).page_limit(&PgConfig::default());
        assert_eq!(page_limit.unwrap(), 25);
    }

    #[test]
    fn page_limit_defaults_to_default_sql_limit() {
        let pg_config = PgConfig::default();
        assert_eq!(
            body_with_limit(None).page_limit(&pg_config).unwrap(),
            usize::try_from(pg_config.default_sql_limit).unwrap()
        );
    }

    #[test]
    fn page_limit_rejects_a_non_positive_low_sql_limit() {
        for low_sql_limit in [0, -1] {
            let pg_config = PgConfig {
                low_sql_limit,
                ..PgConfig::default()
            };
            assert!(body_with_limit(Some(25)).page_limit(&pg_config).is_err());
        }
    }

    #[test]
    fn page_limit_rejects_zero_and_negative_values() {
        for limit in [0, -1, i64::MIN] {
            assert!(body_with_limit(Some(limit))
                .page_limit(&PgConfig::default())
                .is_err());
        }
    }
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
mod voter_change_log_tests {
    use super::*;
    use crate::tasks::electoral_log::build_keycloak_event_messages;
    use serde_json::json;

    fn admin() -> ElectoralLogAdminContext {
        ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        }
    }

    fn attributes(values: &[(&str, &[&str])]) -> HashMap<String, Vec<String>> {
        values
            .iter()
            .map(|(name, values)| {
                (
                    name.to_string(),
                    values.iter().map(|value| value.to_string()).collect(),
                )
            })
            .collect()
    }

    fn voter() -> User {
        User {
            id: Some("voter-id".to_string()),
            username: Some("voter".to_string()),
            email: Some("voter@example.com".to_string()),
            first_name: Some("Ada".to_string()),
            last_name: Some("Lovelace".to_string()),
            enabled: Some(true),
            attributes: Some(attributes(&[
                (AREA_ID_ATTR_NAME, &["area-a"]),
                (AUTHORIZED_ELECTION_IDS_NAME, &["mayor", "council"]),
                (VOTE_WEIGHT_ATTR_NAME, &["1"]),
                ("date-of-birth", &["1990-01-01"]),
            ])),
            ..User::default()
        }
    }

    /// The entry the log worker builds from a queued event, as JSON.
    fn signed_entry_details(queued: &LogEventInput) -> (String, serde_json::Value) {
        let input: LogEventInput =
            serde_json::from_value(serde_json::to_value(queued).unwrap()).unwrap();
        let LogMessageType::KeycloakEvent(event_type) = &input.message_type else {
            panic!("not a Keycloak event: {:?}", input.message_type);
        };
        let system_sk = StrandSignatureSk::r#gen().unwrap();
        let log = ElectoralLog {
            sd: SigningData::new(system_sk.clone(), "", system_sk.clone()),
            elog_database: "board".to_string(),
            admin_signer: None,
        };
        let entries = build_keycloak_event_messages(
            &log,
            &input,
            event_type,
            input.user_id.clone().unwrap(),
            None,
        )
        .unwrap();
        let [entry] = entries.as_slice() else {
            panic!("{} entries instead of one", entries.len());
        };
        entry.check_column_limits().unwrap();
        assert_eq!(entry.user_id.as_deref(), Some("voter-id"));
        let message = Message::strand_deserialize(&entry.message).unwrap();
        message
            .verify(&StrandSignaturePk::from_sk(&system_sk).unwrap())
            .unwrap();
        let StatementBody::KeycloakUserEvent(details, event_type) = &message.statement.body else {
            panic!("not a Keycloak user event: {:?}", message.statement.body);
        };
        (
            event_type.0.clone(),
            serde_json::from_str(&details.0).unwrap(),
        )
    }

    #[test]
    fn an_edit_records_tally_fields_by_value_and_other_fields_by_name() {
        let edit_attributes = attributes(&[
            (AREA_ID_ATTR_NAME, &["area-b"]),
            (VOTE_WEIGHT_ATTR_NAME, &["5"]),
            (DELEGATE_TO_ATTR_NAME, &["alice"]),
            ("date-of-birth", &["1991-01-01"]),
        ]);
        let changes = VoterChanges::from_edit(
            &voter(),
            &VoterEdit {
                enabled: Some(false),
                attributes: Some(&edit_attributes),
                email: Some("new@example.com"),
                first_name: Some("Ada"),
                last_name: Some("Byron"),
                username: Some("Voter-2"),
            },
        );

        let queued = voter_edit_event(
            "tenant-id",
            "event-id",
            "voter-id",
            Some("voter-2"),
            &admin(),
            VoterChangeSource::AdminPortal,
            &changes,
        )
        .unwrap();
        let (event_type, details) = signed_entry_details(&queued);

        assert_eq!(event_type, "VOTER_EDIT: ADMIN_PORTAL");
        assert_eq!(
            details,
            json!({
                "action": "voter_edited",
                "source": "admin_portal",
                "voter": {"user_id": "voter-id", "username": "voter-2"},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
                "changes": {
                    "enabled": {"previous": true, "new": false},
                    "username": {"previous": "voter", "new": "voter-2"},
                    "attributes": {
                        "area-id": {"previous": ["area-a"], "new": ["area-b"]},
                        "delegate-vote-to": {"previous": [], "new": ["alice"]},
                        "vote-weight": {"previous": ["1"], "new": ["5"]},
                    },
                    "changed_fields": ["date-of-birth", "email", "last_name"],
                },
            })
        );
    }

    #[test]
    fn values_written_again_unchanged_are_no_change() {
        let edit_attributes = attributes(&[
            (AREA_ID_ATTR_NAME, &["area-a"]),
            (AUTHORIZED_ELECTION_IDS_NAME, &["council", "mayor"]),
            ("first-language", &[]),
        ]);
        let changes = VoterChanges::from_edit(
            &voter(),
            &VoterEdit {
                enabled: Some(true),
                attributes: Some(&edit_attributes),
                email: Some("Voter@Example.com"),
                first_name: Some("Ada"),
                last_name: None,
                username: Some("Voter"),
            },
        );

        assert!(changes.is_empty(), "{changes:?}");
        assert!(VoterChanges::from_edit(&voter(), &VoterEdit::default()).is_empty());
    }

    #[test]
    fn a_reconciliation_edit_records_area_enabled_and_attribute_names() {
        let mut changes = VoterChanges::default();
        changes.record_area_name("WARD1-SB1-000", "WARD2-SB1-000");
        changes.record_enabled(false, true);
        changes.record_attributes(
            &HashMap::from([
                ("date-of-birth".to_string(), "1990-01-01".to_string()),
                ("disable-comment".to_string(), "DELETE_CALL".to_string()),
            ]),
            &HashMap::from([
                ("date-of-birth".to_string(), "1991-01-01".to_string()),
                ("disable-comment".to_string(), "DELETE_CALL".to_string()),
            ]),
        );

        let queued = voter_edit_event(
            "tenant-id",
            "event-id",
            "voter-id",
            Some("voter"),
            &admin(),
            VoterChangeSource::Reconciliation,
            &changes,
        )
        .unwrap();
        let (event_type, details) = signed_entry_details(&queued);

        assert_eq!(event_type, "VOTER_EDIT: RECONCILIATION");
        assert_eq!(
            details["changes"],
            json!({
                "enabled": {"previous": false, "new": true},
                "area_name": {"previous": "WARD1-SB1-000", "new": "WARD2-SB1-000"},
                "changed_fields": ["date-of-birth"],
            })
        );
        assert_eq!(details["source"], "reconciliation");
    }

    #[test]
    fn a_delete_names_the_voter_and_the_admin() {
        let queued =
            voter_delete_event("tenant-id", "event-id", "voter-id", None, &admin()).unwrap();
        let (event_type, details) = signed_entry_details(&queued);

        assert_eq!(event_type, "VOTER_DELETE: ADMIN_PORTAL");
        assert_eq!(
            details,
            json!({
                "action": "voter_deleted",
                "voter": {"user_id": "voter-id", "username": null},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
            })
        );
    }

    /// A later step's error keeps the failed entry of the edit before it.
    #[test]
    fn a_later_error_also_names_the_failed_entry() {
        assert_eq!(
            with_entry_error("discard failed".into(), Some("entry failed")),
            "discard failed; entry failed"
        );
        assert_eq!(
            with_entry_error("discard failed".into(), None),
            "discard failed"
        );
    }
}

#[cfg(test)]
mod voter_ballots_discard_tests {
    use super::*;
    use crate::tasks::electoral_log::build_keycloak_event_messages;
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
    fn the_worker_turns_a_queued_discard_into_a_signed_entry_naming_admin_and_ballots() {
        let (valid, in_progress) = (Uuid::new_v4(), Uuid::new_v4());
        let queued = voter_ballots_discard_event(
            "tenant-id",
            "event-id",
            "voter-id",
            Some("voter"),
            &admin(),
            &[valid, in_progress],
        )
        .unwrap();
        // The outbox and the queue keep the event as JSON.
        let input: LogEventInput =
            serde_json::from_value(serde_json::to_value(&queued).unwrap()).unwrap();
        assert_eq!(input.tenant_id, "tenant-id");
        // The worker rejects an internal event of any kind but the voting
        // producers' own.
        let LogMessageType::KeycloakEvent(event_type) = &input.message_type else {
            panic!("not a Keycloak event: {:?}", input.message_type);
        };

        let system_sk = StrandSignatureSk::r#gen().unwrap();
        let log = ElectoralLog {
            sd: SigningData::new(system_sk.clone(), "", system_sk.clone()),
            elog_database: "board".to_string(),
            admin_signer: None,
        };
        let entries = build_keycloak_event_messages(
            &log,
            &input,
            event_type,
            input.user_id.clone().unwrap(),
            None,
        )
        .unwrap();

        let [entry] = entries.as_slice() else {
            panic!("{} entries instead of one", entries.len());
        };
        entry.check_column_limits().unwrap();
        assert_eq!(entry.user_id.as_deref(), Some("voter-id"));
        assert_eq!(entry.username.as_deref(), Some("voter"));
        let message = Message::strand_deserialize(&entry.message).unwrap();
        message
            .verify(&StrandSignaturePk::from_sk(&system_sk).unwrap())
            .unwrap();
        assert_eq!(message.statement.head.event.0, "event-id");
        let StatementBody::KeycloakUserEvent(details, event_type) = &message.statement.body else {
            panic!("not a Keycloak user event: {:?}", message.statement.body);
        };
        assert_eq!(event_type.0, "DISCARD_BALLOTS: VOTER_DISABLED");
        let details: serde_json::Value = serde_json::from_str(&details.0).unwrap();
        assert_eq!(
            details,
            json!({
                "action": "voter_ballots_discarded",
                "voter": {"user_id": "voter-id", "username": "voter"},
                "initiated_by": {"user_id": "admin-id", "username": "admin"},
                "cast_vote_ids": [valid.to_string(), in_progress.to_string()],
            })
        );
    }
}

#[cfg(test)]
mod cast_vote_entry_tests {
    use super::*;

    const ENTRY_USER_ID: &str = "voter-one-id";

    fn cast_vote_row() -> ElectoralLogMessage {
        let signing_data = SigningData::new(
            StrandSignatureSk::r#gen().unwrap(),
            "windmill",
            StrandSignatureSk::r#gen().unwrap(),
        );
        let message = Message::cast_vote_with_channel_message(
            EventIdString("event-id".to_string()),
            ElectionIdString(Some("election-id".to_string())),
            PseudonymHash::new([1; 64]),
            CastVoteHash::new([2; 64]),
            &signing_data,
            VoterIpString("ip: 203.0.113.7".to_string()),
            VoterCountryString("country: ES".to_string()),
            VotingChannelString("ONLINE".to_string()),
            Some(ENTRY_USER_ID.to_string()),
            Some("voter-one".to_string()),
            "area-id".to_string(),
        )
        .unwrap();
        (&message).try_into().unwrap()
    }

    #[test]
    fn a_voter_sees_their_own_entry_in_full() {
        let entry = CastVoteEntry::from_elog_message(&cast_vote_row(), ENTRY_USER_ID)
            .unwrap()
            .unwrap();
        assert_eq!(entry.username.as_deref(), Some("voter-one"));
        assert!(entry.message.unwrap().contains("203.0.113.7"));
    }

    #[test]
    fn a_voters_order_keeps_only_public_columns() {
        let order = HashMap::from([
            (OrderField::BallotId, OrderDirection::Asc),
            (OrderField::Username, OrderDirection::Asc),
            (OrderField::UserId, OrderDirection::Desc),
            (OrderField::Message, OrderDirection::Desc),
        ]);
        let public_order = public_cast_vote_order(Some(order)).unwrap();
        assert_eq!(
            public_order.keys().collect::<Vec<_>>(),
            vec![&OrderField::BallotId]
        );
    }

    #[test]
    fn a_voters_order_by_private_columns_only_is_dropped() {
        let order = HashMap::from([(OrderField::Username, OrderDirection::Asc)]);
        assert!(public_cast_vote_order(Some(order)).is_none());
    }

    #[test]
    fn another_voters_entry_keeps_only_ballot_id_and_timestamp() {
        let row = cast_vote_row();
        let entry = CastVoteEntry::from_elog_message(&row, "voter-two-id")
            .unwrap()
            .unwrap();
        assert_eq!(entry.username, None);
        assert_eq!(entry.message, None);
        assert_eq!(Some(entry.ballot_id), row.ballot_id);
        assert_eq!(entry.statement_timestamp, row.statement_timestamp);
    }

    #[test]
    fn an_entry_without_a_user_id_is_shown_to_no_voter() {
        for (entry_user_id, viewer_user_id) in [(None, "voter-two-id"), (Some(""), ""), (None, "")]
        {
            let mut row = cast_vote_row();
            row.user_id = entry_user_id.map(str::to_string);
            let entry = CastVoteEntry::from_elog_message(&row, viewer_user_id)
                .unwrap()
                .unwrap();
            assert_eq!(entry.username, None);
            assert_eq!(entry.message, None);
        }
    }

    #[test]
    fn ballot_id_filter_accepts_an_even_length_hex_prefix() {
        assert_eq!(normalize_ballot_id_filter("").unwrap(), "");
        assert_eq!(normalize_ballot_id_filter("AB12").unwrap(), "ab12");
        let full_ballot_id = "0a".repeat(BALLOT_ID_LENGTH_BYTES);
        assert_eq!(
            normalize_ballot_id_filter(&full_ballot_id).unwrap(),
            full_ballot_id
        );
    }

    #[test]
    fn ballot_id_filter_rejects_non_hex_odd_or_overlong_input() {
        let overlong = "0a".repeat(BALLOT_ID_LENGTH_BYTES + 1);
        for filter in [".*", "%%", "zz", "abc", "ab 1", "^a", overlong.as_str()] {
            assert!(
                normalize_ballot_id_filter(filter).is_err(),
                "accepted {filter:?}"
            );
        }
    }

    #[test]
    fn a_batch_of_skipped_rows_is_not_the_last_cast_vote_batch() {
        // rows_fetched counts the rows the board returned, including the ones that failed
        // conversion and aren't among the messages.
        assert!(is_last_cast_vote_batch(0));
        assert!(!is_last_cast_vote_batch(1));
        assert!(!is_last_cast_vote_batch(IMMUDB_ROWS_LIMIT as usize));
    }

    #[test]
    fn filtered_select_matches_the_ballot_id_from_its_start() {
        let (count, select) = get_cols_match_count_and_select("election-id", ENTRY_USER_ID, "ab12");
        assert!(!count.contains_key(&ElectoralLogVarCharColumn::BallotId));
        assert_eq!(
            select
                .get(&ElectoralLogVarCharColumn::UserId)
                .map(|(_, value)| value.as_str()),
            Some(ENTRY_USER_ID)
        );
        let (operator, pattern) = select.get(&ElectoralLogVarCharColumn::BallotId).unwrap();
        assert!(matches!(operator, SqlCompOperators::Like));
        assert_eq!(pattern, "^ab12");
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

/// The dispatcher takes every entry the services queue: one it refuses goes to
/// the dead-letter queue instead of the log.
#[cfg(test)]
mod queued_entry_tests {
    use super::*;
    use crate::tasks::electoral_log::verified_internal_message;

    const TENANT: &str = "tenant-id";
    const EVENT: &str = "event-id";

    struct Keys {
        system: StrandSignatureSk,
        admin: StrandSignatureSk,
    }

    impl Keys {
        fn new() -> Self {
            Keys {
                system: StrandSignatureSk::r#gen().unwrap(),
                admin: StrandSignatureSk::r#gen().unwrap(),
            }
        }

        fn system_log(&self) -> ElectoralLog {
            ElectoralLog::for_system_with_signing_key("board", &self.system)
        }

        fn admin_log(&self) -> ElectoralLog {
            ElectoralLog {
                sd: SigningData::new(self.admin.clone(), "", self.system.clone()),
                elog_database: "board".to_string(),
                admin_signer: Some(AdminSigner {
                    user_id: "admin-id".to_string(),
                    username: Some("admin".to_string()),
                }),
            }
        }

        fn dispatched(&self, input: &LogEventInput) -> Result<ElectoralLogMessage> {
            let system_pk = StrandSignaturePk::from_sk(&self.system)?;
            let admin_pk = StrandSignaturePk::from_sk(&self.admin)?;
            // Through JSON, as the outbox and RabbitMQ carry it.
            let input: LogEventInput = serde_json::from_value(serde_json::to_value(input)?)?;
            let admin_pk = input.admin_signer.as_ref().map(|_| &admin_pk);
            verified_internal_message(&input, &system_pk, admin_pk)
        }
    }

    fn some(value: &str) -> Option<String> {
        Some(value.to_string())
    }

    fn channel() -> VotingChannelString {
        VotingChannelString("ONLINE".to_string())
    }

    /// Every entry an admin signs, with the user its row names.
    fn admin_entries(log: &ElectoralLog) -> Result<Vec<(LogEventInput, &'static str)>> {
        let event = || EVENT.to_string();
        let elections = || Some(vec!["election-id".to_string()]);
        let (id, name) = (|| some("admin-id"), || some("admin"));
        let admin = ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: name(),
            authorized_election_ids: None,
            area_id: None,
        };
        let results = ResultsPublicationDetails {
            publication_id: ResultsPublicationIdString("publication-id".to_string()),
            action: ResultsPublicationAction::Publish,
            route_scope: ResultsPublicationRouteScopeString("election".to_string()),
            route_election_id: ElectionIdString(some("election-id")),
            access: ResultsPublicationAccessString("public".to_string()),
            visibility_scope: ResultsPublicationVisibilityScopeString("full".to_string()),
            contest_ids: vec![],
        };
        let password_change = voter_password_change_body(
            "voter-id",
            Some("voter"),
            &admin,
            VoterPasswordChangeSource::AdminPortal,
        )?;
        let phone = || "+34600000000".to_string();
        let contest = || "contest-id".to_string();
        let resolution = || "resolution-id".to_string();
        let trustee = || "trustee1".to_string();
        let publication = || "publication-id".to_string();
        Ok(vec![
            (
                log.phone_blacklist_entry_created_event(TENANT, event(), phone(), id(), name())?,
                "admin-id",
            ),
            (
                log.phone_blacklist_entry_deleted_event(TENANT, event(), phone(), id(), name())?,
                "admin-id",
            ),
            (
                log.results_publication_action_event(TENANT, event(), results, id(), name())?,
                "admin-id",
            ),
            (
                log.election_published_event(
                    TENANT,
                    event(),
                    elections(),
                    publication(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.election_open_event(
                    TENANT,
                    event(),
                    some("election-id"),
                    None,
                    channel(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.election_open_event(
                    TENANT,
                    event(),
                    None,
                    elections(),
                    channel(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.election_pause_event(TENANT, event(), None, channel(), id(), name())?,
                "admin-id",
            ),
            (
                log.election_pause_event(
                    TENANT,
                    event(),
                    some("election-id"),
                    channel(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.election_close_event(
                    TENANT,
                    event(),
                    None,
                    elections(),
                    channel(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.election_close_event(
                    TENANT,
                    event(),
                    some("election-id"),
                    None,
                    channel(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.keygen_event(TENANT, event(), id(), name(), some("election-id"))?,
                "admin-id",
            ),
            (
                log.key_insertion_start_event(TENANT, event(), id(), name(), elections())?,
                "admin-id",
            ),
            (
                log.key_insertion_event(TENANT, event(), trustee(), id(), name(), elections())?,
                "admin-id",
            ),
            (
                log.tally_open_event(TENANT, event(), elections(), id(), name())?,
                "admin-id",
            ),
            (
                log.tally_tie_resolved_event(
                    TENANT,
                    event(),
                    elections(),
                    contest(),
                    resolution(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.tally_tie_resolution_updated_event(
                    TENANT,
                    event(),
                    elections(),
                    contest(),
                    resolution(),
                    id(),
                    name(),
                )?,
                "admin-id",
            ),
            (
                log.send_template_event(
                    TENANT,
                    some("message"),
                    event(),
                    some("voter-id"),
                    some("voter"),
                    None,
                    some("area-id"),
                )?,
                "voter-id",
            ),
            (
                log.user_event(
                    TENANT,
                    event(),
                    "UPDATE_PASSWORD".to_string(),
                    password_change,
                    some("voter-id"),
                    some("voter"),
                )?,
                "voter-id",
            ),
        ])
    }

    /// Every entry the system signs, with the user its row names.
    fn system_entries(log: &ElectoralLog) -> Result<Vec<(LogEventInput, Option<&'static str>)>> {
        let event = || EVENT.to_string();
        let elections = || Some(vec!["election-id".to_string()]);
        let resolutions = || vec!["resolution-id".to_string()];
        let failure = Message::ballot_publication_failure_message(
            EventIdString(event()),
            BallotPublicationFailure {
                publication_id: BallotPublicationIdString("publication-id".to_string()),
                task_id: "task-id".to_string(),
                stage: BallotPublicationStage::Publish,
                error: ErrorMessageString("error".to_string()),
            },
            &log.sd,
            some("admin"),
        )?;
        Ok(vec![
            (
                log.election_open_event(
                    TENANT,
                    event(),
                    some("election-id"),
                    None,
                    channel(),
                    None,
                    None,
                )?,
                None,
            ),
            (
                log.election_pause_event(TENANT, event(), None, channel(), None, None)?,
                None,
            ),
            (
                log.election_close_event(
                    TENANT,
                    event(),
                    None,
                    elections(),
                    channel(),
                    None,
                    None,
                )?,
                None,
            ),
            (
                log.tally_close_event(
                    TENANT,
                    event(),
                    elections(),
                    some("admin-id"),
                    some("admin"),
                )?,
                Some("admin-id"),
            ),
            (
                log.tally_resumed_with_resolution_event(
                    TENANT,
                    event(),
                    elections(),
                    resolutions(),
                )?,
                None,
            ),
            (
                log.tally_paused_pending_resolution_event(
                    TENANT,
                    event(),
                    elections(),
                    resolutions(),
                )?,
                None,
            ),
            (
                log.external_api_request_event(
                    TENANT,
                    event(),
                    None,
                    some("voter-id"),
                    some("voter"),
                    some("area-id"),
                    ExtApiRequestDirection::Inbound,
                    ExtApiName::Datafix,
                    "operation".to_string(),
                )?,
                Some("voter-id"),
            ),
            (
                log.external_reconciliation_event(
                    TENANT,
                    event(),
                    ExternalReconciliationKind::ChangesApplied,
                    1,
                    2,
                    "sha256".to_string(),
                    None,
                    some("admin-id"),
                    some("admin"),
                )?,
                Some("admin-id"),
            ),
            (log.queued(TENANT, &failure)?, None),
        ])
    }

    #[test]
    fn the_dispatcher_takes_every_entry_an_admin_signs() {
        let keys = Keys::new();
        for (input, user_id) in admin_entries(&keys.admin_log()).unwrap() {
            let queued: ElectoralLogMessage = deserialize_str(&input.body.as_raw()).unwrap();
            let kind = queued.statement_kind;
            let row = keys
                .dispatched(&input)
                .unwrap_or_else(|err| panic!("{kind} refused: {err:#}"));
            assert_eq!(row.statement_kind, kind);
            assert_eq!(row.user_id.as_deref(), Some(user_id), "{kind}");
        }
    }

    #[test]
    fn the_dispatcher_takes_every_entry_the_system_signs() {
        let keys = Keys::new();
        for (input, user_id) in system_entries(&keys.system_log()).unwrap() {
            let queued: ElectoralLogMessage = deserialize_str(&input.body.as_raw()).unwrap();
            let kind = queued.statement_kind;
            let row = keys
                .dispatched(&input)
                .unwrap_or_else(|err| panic!("{kind} refused: {err:#}"));
            assert_eq!(row.statement_kind, kind);
            if user_id.is_some() {
                assert_eq!(row.user_id.as_deref(), user_id, "{kind}");
            }
        }
    }

    #[test]
    fn an_admin_key_has_one_announcement_whatever_entry_brings_it() -> Result<()> {
        let keys = Keys::new();
        let system_pk = StrandSignaturePk::from_sk(&keys.system)?.to_der_b64_string()?;
        let admin_pk = StrandSignaturePk::from_sk(&keys.admin)?.to_der_b64_string()?;
        let admin = keys.admin_log().admin_signer.unwrap();

        // The dispatcher's own log builds it, and so does a direct write's.
        let dispatched = keys
            .system_log()
            .admin_key_announcement(TENANT, &admin, &admin_pk)?;
        let direct = keys
            .admin_log()
            .admin_key_announcement(TENANT, &admin, &admin_pk)?;
        assert_eq!(dispatched.delivery_id, direct.delivery_id);
        assert_eq!(dispatched.payload_hash, direct.payload_hash);
        for announcement in [&dispatched, &direct] {
            let [row] = announcement.messages.as_slice() else {
                panic!("{} rows", announcement.messages.len());
            };
            assert_eq!(row.statement_kind, "AdminPublicKey");
            assert_eq!(row.sender_pk, system_pk);
            assert_eq!(row.user_id.as_deref(), Some("admin-id"));
        }

        let other_pk =
            StrandSignaturePk::from_sk(&StrandSignatureSk::r#gen()?)?.to_der_b64_string()?;
        let other = keys
            .system_log()
            .admin_key_announcement(TENANT, &admin, &other_pk)?;
        assert_ne!(other.delivery_id, dispatched.delivery_id);
        Ok(())
    }

    #[test]
    fn a_direct_write_announces_its_admin_first() -> Result<()> {
        let keys = Keys::new();
        let details = || "{}".to_string();
        let entry = |log: &ElectoralLog| {
            log.build_keycloak_event_message(
                EVENT.to_string(),
                "SECRET_ATTRIBUTE".to_string(),
                details(),
                None,
                None,
                None,
            )
        };
        let kinds = |write: &DirectEntry| -> Vec<String> {
            write
                .deliveries
                .iter()
                .flat_map(|delivery| &delivery.messages)
                .map(|row| row.statement_kind.clone())
                .collect()
        };

        let log = keys.admin_log();
        let by_admin = log.direct_entry(TENANT, entry(&log)?)?;
        assert_eq!(kinds(&by_admin), ["AdminPublicKey", "KeycloakUserEvent"]);
        assert_eq!(by_admin.board, "board");

        let log = keys.system_log();
        let by_system = log.direct_entry(TENANT, entry(&log)?)?;
        assert_eq!(kinds(&by_system), ["KeycloakUserEvent"]);
        Ok(())
    }
}

#[cfg(test)]
mod outbox_tests {
    use super::*;
    use crate::services::electoral_log_outbox::record_after_failed_commit;
    use crate::services::insert_cast_vote::hash_voter_id;
    use strand::hash::HashWrapper;

    /// Runs `test` in the runtime that these tests share, as they share the
    /// pool: a connection dies with the runtime that opened it.
    fn run(test: impl std::future::Future<Output = Result<()>>) -> Result<()> {
        static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
        RUNTIME
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
                    .expect("a runtime for the outbox tests")
            })
            .block_on(test)
    }

    async fn outbox_client() -> Result<deadpool_postgres::Client> {
        let mut client = get_hasura_pool().await.get().await?;
        let transaction = client.transaction().await?;
        transaction
            .batch_execute(
                "SELECT pg_advisory_xact_lock(13928);
                 CREATE SCHEMA IF NOT EXISTS sequent_backend;
                 CREATE TABLE IF NOT EXISTS sequent_backend.electoral_log_outbox (
                     id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                     tenant_id UUID NOT NULL,
                     election_event_id UUID NOT NULL,
                     input JSONB NOT NULL,
                     created_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 )",
            )
            .await?;
        transaction.commit().await?;
        Ok(client)
    }

    #[test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    fn an_entry_is_kept_only_if_its_change_is() -> Result<()> {
        run(async {
            let mut client = outbox_client().await?;
            let (tenant, election_event) = (Uuid::new_v4(), Uuid::new_v4());
            let system_sk = StrandSignatureSk::r#gen()?;
            let event = || {
                ElectoralLog::for_system_with_signing_key("board", &system_sk).tally_close_event(
                    &tenant.to_string(),
                    election_event.to_string(),
                    None,
                    None,
                    None,
                )
            };

            let transaction = client.transaction().await?;
            let _undone = store_event(&transaction, event()?).await?;
            transaction.rollback().await?;
            let transaction = client.transaction().await?;
            let kept = store_event(&transaction, event()?).await?;
            transaction.commit().await?;

            let ids: Vec<Uuid> = client
                .query(
                    "DELETE FROM sequent_backend.electoral_log_outbox
                     WHERE tenant_id = $1 AND election_event_id = $2 RETURNING id",
                    &[&tenant, &election_event],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            assert_eq!(ids, [kept.id]);
            Ok(())
        })
    }

    #[test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    fn the_entry_of_a_change_saved_elsewhere_survives_a_failed_commit() -> Result<()> {
        run(async {
            let mut client = outbox_client().await?;
            let (tenant, election_event) = (Uuid::new_v4(), Uuid::new_v4());
            let system_sk = StrandSignatureSk::r#gen()?;
            let event = ElectoralLog::for_system_with_signing_key("board", &system_sk)
                .tally_close_event(
                    &tenant.to_string(),
                    election_event.to_string(),
                    None,
                    None,
                    None,
                )?;

            let transaction = client.transaction().await?;
            let entry = store_event(&transaction, event).await?;
            // Checked at the commit, which it makes fail.
            transaction
                .batch_execute(
                    "CREATE TEMP TABLE twin (
                         id INT PRIMARY KEY,
                         other INT REFERENCES twin DEFERRABLE INITIALLY DEFERRED
                     );
                     INSERT INTO twin VALUES (1, 2)",
                )
                .await?;
            assert!(transaction.commit().await.is_err());
            record_after_failed_commit(client, entry.clone()).await;

            let rows = outbox_client()
                .await?
                .query(
                    "DELETE FROM sequent_backend.electoral_log_outbox
                     WHERE tenant_id = $1 AND election_event_id = $2 RETURNING id, input",
                    &[&tenant, &election_event],
                )
                .await?;
            let [row] = rows.as_slice() else {
                panic!("{} outbox rows instead of one", rows.len());
            };
            assert_ne!(row.get::<_, Uuid>(0), entry.id);
            assert_eq!(
                row.get::<_, serde_json::Value>(1),
                serde_json::to_value(&entry.input)?
            );
            Ok(())
        })
    }

    /// The row is committed, as the code under test commits a transaction of
    /// its own, and removed as it is read.
    #[test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    fn a_refused_vote_entry_is_stored_in_the_outbox() -> Result<()> {
        run(async {
            let client = outbox_client().await?;

            let (tenant, election_event) = (Uuid::new_v4(), Uuid::new_v4());
            let system_sk = StrandSignatureSk::r#gen()?;
            ElectoralLog::for_system_with_signing_key("board", &system_sk)
                .post_cast_vote_error(
                    tenant.to_string(),
                    election_event.to_string(),
                    Some("election-id".to_string()),
                    PseudonymHash(HashWrapper::new(hash_voter_id("voter-id")?)),
                    "error".to_string(),
                    "ip".to_string(),
                    "country".to_string(),
                    "voter-id".to_string(),
                    Some("voter".to_string()),
                    "area-id".to_string(),
                )
                .await?;

            let rows = client
                .query(
                    "DELETE FROM sequent_backend.electoral_log_outbox
                     WHERE tenant_id = $1 AND election_event_id = $2 RETURNING input",
                    &[&tenant, &election_event],
                )
                .await?;
            let [row] = rows.as_slice() else {
                panic!("{} outbox rows instead of one", rows.len());
            };
            let input: LogEventInput = deserialize_value(row.try_get(0)?)?;
            assert_eq!(input.user_id.as_deref(), Some("voter-id"));
            let LogEventBody::Plain(body) = &input.body else {
                panic!("not a plain body: {:?}", input.body);
            };
            let message: ElectoralLogMessage = deserialize_str(body)?;
            assert_eq!(message.statement_kind, "CastVoteError");
            Ok(())
        })
    }
}
