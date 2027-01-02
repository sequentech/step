// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The electoral-log entries of an action, recorded in the action's own
//! transaction: the entries exist if and only if the action does, and the
//! action never waits for the log.
//!
//! An entry is written to the electoral-log outbox
//! ([`crate::services::electoral_log_outbox`]), whose relay hands it to the
//! batch task once the transaction has committed; the batch task adds the
//! board's signature and stores it. So recording needs neither the board nor
//! its signer. An administrator's first action does need the signer of the
//! tenant's log, for the announcement of their key.
//!
//! Make the [`ActionLog`] as late in the transaction as possible, once the
//! change is written: from then until the transaction ends, other writes to the
//! same log wait. After the commit, ask for the outbox to be posted now
//! ([`crate::tasks::audit_log_outbox::kick_audit_log_outbox`]); beat posts it
//! anyway.

use crate::domain::readiness::ReadinessReport;
use crate::services::audit_log::AuditActor;
use crate::services::electoral_log::flatten_election_ids;
use crate::services::electoral_log_board::{ensure_tenant_log, get_board_public_key, tenant_board};
use crate::services::electoral_log_deferral::scope_key;
use crate::services::electoral_log_outbox::{
    admin_key_announcement, checked_announcement, insert_outbox_row, lock_scope_to_write,
};
use crate::services::electoral_log_pending::{PendingOrigin, PendingStatement};
use crate::services::vault;
use anyhow::{ensure, Context, Result};
use base64::engine::general_purpose;
use base64::Engine;
use deadpool_postgres::Transaction;
use electoral_log::messages::draft::MessageDraft;
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::*;
use electoral_log::messages::statement::{StatementEventType, StatementLogType};
use sequent_core::election_config::manifest::sha256_hex;
use tracing::{instrument, warn};
use voting_crypto::signing::{SigningKey, VerificationKey};

/// Who signs an action's entries.
enum ActionSigner {
    /// The board alone, when it stores them.
    System,
    /// The administrator who acts, now, with their vault key.
    Admin {
        key: SigningKey,
        user_id: String,
        /// Their key's announcement for the tenant's log.
        announcement: Vec<u8>,
    },
}

/// Records an action's entries in its transaction. See the module
/// documentation.
pub struct ActionLog<'a> {
    hasura_transaction: &'a Transaction<'a>,
    tenant_id: String,
    election_event_id: String,
    signer: ActionSigner,
}

/// The announcement of the administrator's `public_key` in the tenant's log. The
/// tenant log's signer signs it the first time and the vault keeps it, so the
/// administrator's next actions go on while an external signer is down.
async fn announcement_of(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    user_id: &str,
    public_key: &str,
) -> Result<Vec<u8>> {
    let name = format!("admin_key_announcement-{tenant_id}-{user_id}-{public_key}");
    let mut kept = vault::read_secret(hasura_transaction, tenant_id, None, &name).await?;
    if kept.is_none() {
        // Only its creators take turns, so one is saved.
        hasura_transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended($1, 0))",
                &[&name],
            )
            .await
            .context("Error locking the administrator's key announcement")?;
        kept = vault::read_secret(hasura_transaction, tenant_id, None, &name).await?;
    }
    if let Some(kept) = &kept {
        // Checked with the log's recorded key, which needs no signer.
        let board = tenant_board(tenant_id)?;
        let system_pk = get_board_public_key(hasura_transaction, tenant_id, None, &board).await?;
        let checked = general_purpose::STANDARD
            .decode(kept)
            .context("It is not base64")
            .and_then(|bytes| {
                checked_announcement(&bytes, tenant_id, user_id, public_key, &system_pk)
                    .map(|_| bytes)
            });
        match checked {
            Ok(bytes) => return Ok(bytes),
            Err(error) => {
                warn!("The kept announcement of {user_id}'s key is signed again: {error:#}")
            }
        }
    }
    let tenant_log = ensure_tenant_log(hasura_transaction, tenant_id)
        .await
        .context("Error getting the tenant log for the administrator's key")?;
    let announcement =
        admin_key_announcement(&tenant_log.system, tenant_id, user_id, None, public_key)
            .context("Error signing the administrator's key announcement")?;
    if kept.is_none() {
        let value = general_purpose::STANDARD.encode(&announcement);
        vault::save_secret(hasura_transaction, tenant_id, None, &name, &value)
            .await
            .context("Error keeping the administrator's key announcement")?;
    }
    Ok(announcement)
}

impl<'a> ActionLog<'a> {
    /// For entries the system signs. An entry may still name who acted.
    #[instrument(skip(hasura_transaction), err)]
    pub async fn for_the_system(
        hasura_transaction: &'a Transaction<'a>,
        tenant_id: &str,
        election_event_id: &str,
    ) -> Result<Self> {
        lock_scope_to_write(hasura_transaction, &scope_key(tenant_id, election_event_id)).await?;
        Ok(ActionLog {
            hasura_transaction,
            tenant_id: tenant_id.to_string(),
            election_event_id: election_event_id.to_string(),
            signer: ActionSigner::System,
        })
    }

    /// For entries the administrator `user_id` signs. Their key is made the
    /// first time, in this transaction, with `election_ids` and `area_id` as the
    /// elections and the area they may act in.
    #[instrument(skip(hasura_transaction), err)]
    pub async fn for_admin_user(
        hasura_transaction: &'a Transaction<'a>,
        tenant_id: &str,
        election_event_id: &str,
        user_id: &str,
        username: Option<String>,
        election_ids: Option<Vec<String>>,
        area_id: Option<String>,
    ) -> Result<Self> {
        // The scope's lock first, before any time is read: entries keep the
        // order their actions have.
        let log = Self::for_the_system(hasura_transaction, tenant_id, election_event_id).await?;
        let key = vault::get_admin_user_signing_key(
            hasura_transaction,
            tenant_id,
            user_id,
            username,
            flatten_election_ids(election_ids),
            area_id,
        )
        .await
        .context("Error getting the administrator's signing key for the electoral log")?;
        let public_key = VerificationKey::from_sk(&key)?.to_b64_string()?;
        let announcement =
            announcement_of(hasura_transaction, tenant_id, user_id, &public_key).await?;
        Ok(ActionLog {
            signer: ActionSigner::Admin {
                key,
                user_id: user_id.to_string(),
                announcement,
            },
            ..log
        })
    }

    /// Records the entry `build` makes.
    async fn record(&self, build: impl FnOnce(&SigningData) -> Result<Message>) -> Result<()> {
        self.record_as(&PendingOrigin::Action.delivery_id(), build)
            .await
    }

    /// Records the entry `build` makes, once for `key` in this log: written
    /// again it adds nothing.
    async fn record_once(
        &self,
        key: &str,
        build: impl FnOnce(&SigningData) -> Result<Message>,
    ) -> Result<()> {
        let scope = scope_key(&self.tenant_id, &self.election_event_id);
        self.record_as(&PendingOrigin::Action.delivery_id_once(&scope, key), build)
            .await
    }

    async fn record_as(
        &self,
        delivery_id: &str,
        build: impl FnOnce(&SigningData) -> Result<Message>,
    ) -> Result<()> {
        let (draft, admin, announcement) = match &self.signer {
            ActionSigner::System => (MessageDraft::of_the_system(build)?, None, None),
            ActionSigner::Admin {
                key,
                user_id,
                announcement,
            } => (
                MessageDraft::signed_by(key, build)?,
                Some(user_id.clone()),
                Some(announcement.as_slice()),
            ),
        };
        let entry =
            PendingStatement::of_action(&self.tenant_id, &self.election_event_id, draft, admin);
        insert_outbox_row(self.hasura_transaction, delivery_id, &entry, announcement)
            .await
            .context("Error recording the action in the electoral log")
    }

    fn event(&self) -> EventIdString {
        EventIdString(self.election_event_id.clone())
    }

    /// A ballot publication. For an event imported from a signed configuration
    /// package the entry carries `configuration`: the manifest SHA-256 and the
    /// digest of each design published.
    #[instrument(skip(self), err)]
    pub async fn election_published(
        &self,
        election_ids: Option<Vec<String>>,
        ballot_publication_id: String,
        configuration: Option<PublishedConfiguration>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::election_published_message(
                self.event(),
                ElectionIdString(flatten_election_ids(election_ids)),
                BallotPublicationIdString(ballot_publication_id),
                configuration,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// Voting opened for `election_id`, or for the event.
    #[instrument(skip(self), err)]
    pub async fn election_open(
        &self,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::election_open_message(
                self.event(),
                election_id.map(|id| ElectionIdString(Some(id))),
                elections_ids,
                voting_channel,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// Voting paused for `election_id`, or for the event.
    #[instrument(skip(self), err)]
    pub async fn election_pause(
        &self,
        election_id: Option<String>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::election_pause_message(
                self.event(),
                election_id.map(|id| ElectionIdString(Some(id))),
                voting_channel,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// Voting closed for `election_id`, or for the event.
    #[instrument(skip(self), err)]
    pub async fn election_close(
        &self,
        election_id: Option<String>,
        elections_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::election_close_message(
                self.event(),
                election_id.map(|id| ElectionIdString(Some(id))),
                elections_ids,
                voting_channel,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// The generation of an election's keys.
    #[instrument(skip(self), err)]
    pub async fn keygen(
        &self,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
    ) -> Result<()> {
        self.record(|sd| Message::keygen_message(self.event(), sd, user_id, username, election_id))
            .await
    }

    /// The start of the insertion of the trustees' keys.
    #[instrument(skip(self), err)]
    pub async fn key_insertion_start(
        &self,
        user_id: Option<String>,
        username: Option<String>,
        election_ids: Option<Vec<String>>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::key_insertion_start(
                self.event(),
                sd,
                user_id,
                username,
                flatten_election_ids(election_ids),
            )
        })
        .await
    }

    /// The insertion of a trustee's key.
    #[instrument(skip(self), err)]
    pub async fn key_insertion(
        &self,
        trustee_name: String,
        user_id: Option<String>,
        username: Option<String>,
        election_ids: Option<Vec<String>>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::key_insertion_message(
                self.event(),
                TrusteeNameString(trustee_name),
                sd,
                user_id,
                username,
                flatten_election_ids(election_ids),
            )
        })
        .await
    }

    /// The opening of a tally.
    #[instrument(skip(self), err)]
    pub async fn tally_open(
        &self,
        election_ids: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| Message::tally_open_message(self.event(), election, sd, user_id, username))
            .await
    }

    /// The end of a tally.
    #[instrument(skip(self), err)]
    pub async fn tally_close(
        &self,
        election_ids: Option<Vec<String>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| {
            Message::tally_close_message(self.event(), election, sd, user_id, username)
        })
        .await
    }

    /// A tally counted again with the decisions of its ties.
    #[instrument(skip(self), err)]
    pub async fn tally_resumed_with_resolution(
        &self,
        election_ids: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| {
            Message::tally_resumed_with_resolution(self.event(), election, resolution_ids, sd)
        })
        .await
    }

    /// A tally that waits for the decisions of its ties.
    #[instrument(skip(self), err)]
    pub async fn tally_paused_pending_resolution(
        &self,
        election_ids: Option<Vec<String>>,
        resolution_ids: Vec<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| {
            Message::tally_paused_pending_resolutions(self.event(), election, resolution_ids, sd)
        })
        .await
    }

    /// The decision of a tie.
    #[instrument(skip(self), err)]
    pub async fn tally_tie_resolved(
        &self,
        election_ids: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| {
            Message::tally_tie_resolved(
                self.event(),
                election,
                ContestIdString(contest_id),
                resolution_id,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// The change of a tie's decision.
    #[instrument(skip(self), err)]
    pub async fn tally_tie_resolution_updated(
        &self,
        election_ids: Option<Vec<String>>,
        contest_id: String,
        resolution_id: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        let election = ElectionIdString(flatten_election_ids(election_ids));
        self.record(|sd| {
            Message::tally_tie_resolution_updated(
                self.event(),
                election,
                ContestIdString(contest_id),
                resolution_id,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// An action on a results publication.
    #[instrument(skip(self), err)]
    pub async fn results_publication_action(
        &self,
        details: ResultsPublicationDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::results_publication_action_message(
                self.event(),
                details,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// A new version of the event's approval matrix, once per version and
    /// digest.
    #[instrument(skip(self), err)]
    pub async fn approval_matrix_updated(
        &self,
        version: u32,
        sha256: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record_once(&approval_matrix_key(version, &sha256), |sd| {
            Message::approval_matrix_updated_message(
                self.event(),
                ApprovalMatrixVersion(version),
                ApprovalMatrixDigestString(sha256),
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// A change to the event's monitoring dashboards, once per generation and
    /// change.
    #[instrument(skip(self), err)]
    pub async fn monitoring_config_changed(
        &self,
        details: MonitoringConfigChangeDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record_once(&monitoring_config_key(&details)?, |sd| {
            Message::monitoring_config_changed_message(self.event(), details, sd, user_id, username)
        })
        .await
    }

    /// The import of a signed configuration package, once per package revision
    /// and manifest.
    #[instrument(skip(self), err)]
    pub async fn configuration_package(
        &self,
        details: ConfigurationPackageImportDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record_once(&configuration_package_key(&details.package), |sd| {
            Message::configuration_package_with_content_hash_message(
                self.event(),
                details,
                sd,
                user_id,
                username,
            )
        })
        .await
    }

    /// The hash manifest of a generated report, once per manifest.
    #[instrument(skip(self), err)]
    pub async fn report_generated(
        &self,
        details: ReportGeneratedDetails,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record_once(&report_generated_key(&details), |sd| {
            Message::report_generated_message(self.event(), details, sd, user_id, username)
        })
        .await
    }

    /// A step of the reconciliation of a third-party voter registry: a patch
    /// made, or the Sequent-side differences applied (see
    /// `services::external::reconciliation`). `artifact` is the JSON of the old
    /// and new values applied, for a `ChangesApplied` entry.
    #[instrument(skip(self, artifact), fields(kind = %kind), err)]
    pub async fn external_reconciliation(
        &self,
        kind: ExternalReconciliationKind,
        sequence: i64,
        generated_at: i64,
        input_sha256: String,
        output_sha256: Option<String>,
        artifact: Option<Vec<u8>>,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::external_reconciliation_message(
                self.event(),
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

    /// The full evidence of a readiness check that passed.
    pub async fn readiness_verified(
        &self,
        report: &ReadinessReport,
        actor: &AuditActor,
    ) -> Result<()> {
        self.record(|sd| readiness_verified_message(self.event(), report, actor, sd))
            .await
    }

    /// What was done to an account, `user_id`, in Keycloak.
    #[instrument(skip_all, err)]
    pub async fn keycloak_event(
        &self,
        event_type: String,
        details: String,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<()> {
        self.record(|sd| {
            Message::keycloak_user_event(
                self.event(),
                KeycloakEventTypeString(event_type),
                ErrorMessageString(crate::services::privacy_signin::safe_error_text(&details)),
                user_id,
                username,
                sd,
                None,
            )
        })
        .await
    }
}

/// The ReadinessVerified entry. It is the person's USER entry when one ran the
/// check, and the system's otherwise, like a generated report.
fn readiness_verified_message(
    event: EventIdString,
    report: &ReadinessReport,
    actor: &AuditActor,
    sd: &SigningData,
) -> Result<Message> {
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
        log_type: StatementLogType::INFO,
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
        event,
        entry,
        u64::try_from(timestamp)?,
        sd,
        actor.user_id.clone(),
        actor.username.clone(),
        None,
        None,
    )
}

/// What names a version of an approval matrix.
fn approval_matrix_key(version: u32, sha256: &str) -> String {
    format!("approval-matrix:{version}:{sha256}")
}

/// What names a change of the monitoring dashboards.
fn monitoring_config_key(details: &MonitoringConfigChangeDetails) -> Result<String> {
    let change = serde_json::to_vec(details).context("Error serializing the monitoring change")?;
    Ok(format!(
        "monitoring-config:{}:{}",
        details.generation,
        sha256_hex(&change)
    ))
}

/// What names the import of a configuration package.
fn configuration_package_key(details: &ConfigurationPackageDetails) -> String {
    format!(
        "configuration-package:{}:{}:{}",
        details.external_id, details.revision, details.manifest_sha256
    )
}

/// What names a report's hash manifest.
fn report_generated_key(details: &ReportGeneratedDetails) -> String {
    format!("report-generated:{}", details.report_manifest_sha256)
}

#[cfg(test)]
#[path = "electoral_log_action_tests.rs"]
mod tests;
