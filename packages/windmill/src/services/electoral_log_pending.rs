// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries that trusted producers write down for the batch task
//! to sign with the board's key and store ([`PendingStatement`]). They carry no
//! board signature and no placeholder of one.
//!
//! **Who writes them.** An action records its entries in its own transaction
//! ([`crate::services::electoral_log_action::ActionLog`]), so they exist only if
//! the action does. A producer with no change of its own to save with the entry
//! (a refused ballot, a failed publication, an enrollment problem) writes it
//! in a transaction of its own ([`PendingStatement::queue`]). Both write to the
//! action database's outbox (`services::electoral_log_outbox`), whose relay
//! brings the entry here once it is committed.
//!
//! **Where it lives.** In the waiting table (`step_queue.electoral_log_waiting`,
//! `pgmq-broker`'s `setup.sql`), which only the workers' database role may
//! write: Keycloak and Harvest (the producer role) can't add or change a
//! row. The event queue only carries a reference to it, `{"pending_statement_ref":
//! "<delivery ID>"}` in an `Internal` event (no new message type: a worker of
//! an earlier release dead-letters it as a malformed record, replayable,
//! never stores it). So writing to the queues, as Keycloak can, gives no way
//! to have a board sign a statement: a forged reference names no row, or a
//! row a worker wrote. Every row also carries a MAC under a key of the tenant's
//! vault ([`pending_mac`]), so writing the tables is not enough either.
//! Harvest runs as the producer role: it writes the outbox, never this table.
//!
//! **What the batch task checks** before signing ([`PendingStatement::read`]):
//! the row exists under the event's delivery ID and scope; it is this type
//! (versioned, unknown fields refused); its kind is allowed and comes from
//! its own origin; it is bound to
//! the event's tenant and election event, under a delivery ID of its origin;
//! its time is not in the future and not long before the row was written
//! (the row's own `created_at`, which the producer does not choose); its
//! identifiers are short and printable. It then makes the message, with the
//! statement's own time, signs it with the board's system signer only (never an
//! administrator's or a voter's key), and stores it under the queued delivery
//! ID; while the signer is unavailable it waits durably like any event
//! (`services::electoral_log_deferral`). Anything else is poison: dead-lettered,
//! never signed.
//!
//! **Administrator-signed entries.** The administrator's proof is made at the
//! time of the action, with their own vault key, over the exact statement, and
//! carried unchanged; only the board's attestation waits. The outbox's relay
//! makes sure the tenant's log announces the administrator's key before it
//! brings the entry here. The batch task never looks an administrator's key up:
//! it checks the signature with the key the row names, and that this key is the
//! one the tenant's log announces for that administrator (an `AdminPublicKey`
//! entry signed by the tenant log's system key); a signature that doesn't
//! verify is refused, and a key not announced (yet) makes the entry wait, never
//! attested meanwhile.

use crate::tasks::electoral_log::{LogEventBody, LogEventInput, LogMessageType};
use anyhow::{anyhow, ensure, Context, Result};
use electoral_log::messages::draft::MessageDraft;
use electoral_log::messages::message::{Message, SigningData};
use electoral_log::messages::newtypes::CertificateAuthEventAction;
use electoral_log::messages::newtypes::{
    BallotPublicationFailure, CastVoteErrorString, ElectionIdString, ErrorMessageString,
    EventIdString, KeycloakEventTypeString, PseudonymHash, VoterCountryString, VoterIpString,
};
use electoral_log::messages::statement::StatementBody;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use voting_crypto::signing::{Signature, VerificationKey};

/// The only version of [`PendingStatement`].
pub const PENDING_STATEMENT_VERSION: u32 = 1;
/// How far in the future a statement's time may be (clock skew between
/// workers).
pub const MAX_FUTURE_SECS: u64 = 300;
/// The longest text field a pending statement may carry.
pub const MAX_FIELD_CHARS: usize = 16 * 1024;
/// The prefix of a pending statement's delivery ID: `pending:<origin>:<uuid>`.
pub const DELIVERY_PREFIX: &str = "pending:";
/// The longest user ID, username, area or election ID a pending statement may carry.
pub const MAX_ID_CHARS: usize = 256;
/// How long before it was first queued a statement may say it happened.
pub const MAX_LAG_SECS: u64 = 600;
/// The only key of an `Internal` body that refers to a pending statement.
pub const PENDING_REF_KEY: &str = "pending_statement_ref";

/// The body of the `Internal` event that refers to a pending statement.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingRef {
    pending_statement_ref: String,
}

/// Whether an `Internal` event's body refers to a pending statement (rather
/// than carrying a signed record), and which.
pub fn pending_ref(body: &str) -> Option<String> {
    let is_ref = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| {
            value
                .as_object()
                .map(|object| object.contains_key(PENDING_REF_KEY))
        })
        .unwrap_or(false);
    // A body with the key that isn't exactly a reference refers to nothing.
    is_ref.then(|| {
        serde_json::from_str::<PendingRef>(body)
            .map(|reference| reference.pending_statement_ref)
            .unwrap_or_default()
    })
}

/// Alert class of an operator's cancellation of a waiting entry.
pub const ALERT_ENTRY_CANCELLED: &str = "electoral-log-entry-cancelled";

/// An operator gives up a waiting entry (one that can't be signed and holds its
/// log, such as an administrator-signed entry whose key the tenant log never
/// announces): its row is removed, so its reference is dead-lettered (the
/// statement goes with the dead letter) and its log's direct posts resume. It
/// is logged as an error under [`ALERT_ENTRY_CANCELLED`], naming who and why;
/// the entry is lost for the log, so record the decision. Returns whether it
/// was waiting.
pub async fn cancel_waiting_entry(
    delivery_id: &str,
    requested_by: &str,
    reason: &str,
) -> Result<bool> {
    use crate::services::electoral_log_deferral::WAITING_TABLE;
    anyhow::ensure!(
        !requested_by.trim().is_empty(),
        "Name who cancels the entry"
    );
    anyhow::ensure!(!reason.trim().is_empty(), "Say why the entry is cancelled");
    let client = crate::services::database::try_get_queue_pool()
        .await?
        .get()
        .await
        .context("Error connecting to the task-queue database")?;
    let removed = client
        .query_opt(
            &format!(
                "DELETE FROM {WAITING_TABLE} WHERE delivery_id = $1 \
                 RETURNING scope, statement::text"
            ),
            &[&delivery_id],
        )
        .await
        .context("Error cancelling a waiting entry")?;
    if let Some(row) = &removed {
        let scope: String = row.get(0);
        let statement: Option<String> = row.get(1);
        tracing::error!(
            alert = ALERT_ENTRY_CANCELLED,
            delivery_id,
            scope,
            requested_by,
            reason,
            statement = statement.unwrap_or_default(),
            "A waiting electoral-log entry was cancelled by an operator"
        );
    }
    Ok(removed.is_some())
}

/// A pending statement as a worker wrote it in the waiting table.
#[derive(Clone, Debug)]
pub struct StoredPending {
    pub statement: serde_json::Value,
    pub scope: String,
    /// When the row was written, in milliseconds since the epoch.
    pub created_ms: i64,
    /// A system-signed statement's MAC ([`pending_mac`]).
    pub mac: Option<Vec<u8>>,
}

/// The domain of a pending statement's MAC.
const MAC_DOMAIN: &[u8] = b"electoral-log pending v1";

/// A system-signed pending statement's MAC: HMAC-SHA256 under the tenant's
/// `electoral-log-pending-mac:<tenant id>` vault secret, over the domain, the delivery ID
/// (length-prefixed) and the statement's JSON as its type writes it.
pub fn pending_mac(
    key: &[u8; 32],
    delivery_id: &str,
    statement: &PendingStatement,
) -> Result<Vec<u8>> {
    use hmac::{Hmac, Mac};
    let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key)
        .map_err(|_| anyhow!("Unusable pending-statement MAC key"))?;
    mac.update(MAC_DOMAIN);
    mac.update(&(delivery_id.len() as u64).to_be_bytes());
    mac.update(delivery_id.as_bytes());
    mac.update(&serde_json::to_vec(statement).context("Error serializing a pending statement")?);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// Checks a system-signed pending statement's MAC (constant time).
pub fn verify_pending_mac(
    key: &[u8; 32],
    delivery_id: &str,
    statement: &PendingStatement,
    mac: Option<&[u8]>,
) -> Result<()> {
    use hmac::{Hmac, Mac};
    let given = mac.ok_or_else(|| anyhow!("The pending statement has no MAC"))?;
    let mut expected = <Hmac<sha2::Sha256> as Mac>::new_from_slice(key)
        .map_err(|_| anyhow!("Unusable pending-statement MAC key"))?;
    expected.update(MAC_DOMAIN);
    expected.update(&(delivery_id.len() as u64).to_be_bytes());
    expected.update(delivery_id.as_bytes());
    expected
        .update(&serde_json::to_vec(statement).context("Error serializing a pending statement")?);
    expected
        .verify_slice(given)
        .map_err(|_| anyhow!("The pending statement's MAC doesn't verify"))
}

/// The pending statement of `delivery_id`, if a worker wrote one.
pub async fn load<C: tokio_postgres::GenericClient + Sync>(
    client: &C,
    delivery_id: &str,
) -> Result<Option<StoredPending>> {
    use crate::services::electoral_log_deferral::WAITING_TABLE;
    Ok(client
        .query_opt(
            &format!(
                "SELECT statement, scope, (extract(epoch FROM created_at) * 1000)::bigint, mac \
                 FROM {WAITING_TABLE} WHERE delivery_id = $1 AND statement IS NOT NULL"
            ),
            &[&delivery_id],
        )
        .await
        .context("Error reading a pending statement")?
        .map(|row| StoredPending {
            statement: row.get(0),
            scope: row.get(1),
            created_ms: row.get(2),
            mac: row.get(3),
        }))
}

/// `text`, cut to what a pending statement's text field may carry.
pub fn bounded_text(text: &str) -> String {
    text.chars().take(MAX_FIELD_CHARS).collect()
}

/// An optional field's text, empty when absent.
fn optional_text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

/// Which trusted producer queued a statement. Each may queue one kind.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PendingOrigin {
    /// A refused ballot's audit (`insert_cast_vote`, `post_cast_vote_error`).
    CastVoteRefusal,
    /// The enrollment-windows problems (`enrollment_windows`).
    EnrollmentWindows,
    /// A ballot publication's failure (`log_ballot_publication_failure`).
    BallotPublication,
    /// A certificate-authority import or deletion (`certificate_authority`),
    /// signed by its administrator at the time of the action.
    CertificateAuthority,
    /// An action's entry, recorded in its own transaction
    /// (`services::electoral_log_action`).
    Action,
}

impl PendingOrigin {
    pub fn as_str(&self) -> &'static str {
        match self {
            PendingOrigin::CastVoteRefusal => "cast-vote-refusal",
            PendingOrigin::EnrollmentWindows => "enrollment-windows",
            PendingOrigin::BallotPublication => "ballot-publication",
            PendingOrigin::CertificateAuthority => "certificate-authority",
            PendingOrigin::Action => "action",
        }
    }

    /// A new delivery ID of this origin.
    pub fn delivery_id(&self) -> String {
        self.delivery_id_of(Uuid::new_v4())
    }

    /// The delivery ID of this origin that `key` always gives in the log of
    /// `scope`, for an entry recorded once however often it is written.
    pub fn delivery_id_once(&self, scope: &str, key: &str) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(format!("{scope}\n{key}"));
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        self.delivery_id_of(Uuid::from_bytes(id))
    }

    fn delivery_id_of(&self, id: Uuid) -> String {
        format!("{DELIVERY_PREFIX}{}:{id}", self.as_str())
    }
}

/// Whether an action may record this statement. Never a voter's ballot, a seal,
/// a key's announcement or a checkpoint: those have writers of their own.
fn is_action_statement(statement: &StatementBody) -> bool {
    matches!(
        statement,
        StatementBody::ElectionPublish(..)
            | StatementBody::ElectionPublishWithConfiguration(..)
            | StatementBody::ElectionVotingPeriodOpen(..)
            | StatementBody::ElectionVotingPeriodPause(..)
            | StatementBody::ElectionVotingPeriodClose(..)
            | StatementBody::ElectionEventVotingPeriodOpen(..)
            | StatementBody::ElectionEventVotingPeriodPause(..)
            | StatementBody::ElectionEventVotingPeriodClose(..)
            | StatementBody::KeyGeneration
            | StatementBody::KeyInsertionStart
            | StatementBody::KeyInsertionCeremony(..)
            | StatementBody::TallyOpen(..)
            | StatementBody::TallyClose(..)
            | StatementBody::TallyResumedWithResolution(..)
            | StatementBody::TallyPausedPendingResolution(..)
            | StatementBody::TallyTieResolved(..)
            | StatementBody::TallyTieResolutionUpdated(..)
            | StatementBody::ResultsPublicationAction(..)
            | StatementBody::ExternalReconciliation(..)
            | StatementBody::ExternalApiRequest(..)
            | StatementBody::MonitoringConfigChanged(..)
            | StatementBody::ConfigurationPackageWithContentHash(..)
            | StatementBody::ReportGenerated(..)
            | StatementBody::ApprovalMatrixUpdated(..)
            | StatementBody::KeycloakUserEvent(..)
            | StatementBody::Audit(..)
    )
}

/// The statement to make, as typed fields; never statement bytes.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PendingStatementBody {
    /// `Message::cast_vote_error_message`.
    /// No IP or country is kept (refused ballots record neither).
    CastVoteError {
        election_id: Option<String>,
        pseudonym: PseudonymHash,
        error: String,
        voter_id: String,
        area_id: String,
    },
    /// `Message::keycloak_user_event` of type
    /// [`crate::services::enrollment_windows::PROBLEM_LOG_EVENT_TYPE`], as the
    /// enrollment windows' own post.
    EnrollmentProblems { problems: String },
    /// `Message::ballot_publication_failure_message`.
    BallotPublicationFailure {
        failure: BallotPublicationFailure,
        username: Option<String>,
    },
    /// `Message::certificate_auth_event_message`, already signed by its
    /// administrator: the statement is rebuilt from these fields at the
    /// statement's time, the administrator's signature over it is checked
    /// with `admin_public_key` (which the batch task also checks is announced
    /// for `user_id` in the tenant's log), and only the board's signature is
    /// added. Never re-signed with another key.
    AdminCertificateEvent {
        action: CertificateAuthEventAction,
        subject_dns: Vec<String>,
        user_id: String,
        username: Option<String>,
        /// The administrator's public key, as their tenant log announces it.
        admin_public_key: String,
        /// The administrator's signature over the statement.
        admin_signature: String,
    },
    /// An action's entry ([`is_action_statement`]), made by the same builder as
    /// a direct post of it and complete but for the board's signature.
    Entry {
        draft: Box<MessageDraft>,
        /// Who signed the draft, when an administrator did (the entry's own
        /// user may be another: the voter whose password they changed, say).
        admin_user_id: Option<String>,
    },
}

impl PendingStatementBody {
    /// The origin allowed to queue this kind.
    pub fn origin(&self) -> PendingOrigin {
        match self {
            PendingStatementBody::CastVoteError { .. } => PendingOrigin::CastVoteRefusal,
            PendingStatementBody::EnrollmentProblems { .. } => PendingOrigin::EnrollmentWindows,
            PendingStatementBody::BallotPublicationFailure { .. } => {
                PendingOrigin::BallotPublication
            }
            PendingStatementBody::AdminCertificateEvent { .. } => {
                PendingOrigin::CertificateAuthority
            }
            PendingStatementBody::Entry { .. } => PendingOrigin::Action,
        }
    }

    /// For a statement its administrator signed: who, and with which key.
    pub fn admin(&self) -> Option<(&str, &str)> {
        match self {
            PendingStatementBody::AdminCertificateEvent {
                user_id,
                admin_public_key,
                ..
            } => Some((user_id.as_str(), admin_public_key.as_str())),
            PendingStatementBody::Entry {
                draft,
                admin_user_id: Some(user_id),
            } => draft
                .sender
                .as_ref()
                .map(|sender| (user_id.as_str(), sender.public_key.as_str())),
            _ => None,
        }
    }

    /// The message, made with `sd` for election event `event_id`: the same
    /// builder, with the same fields, as the producer's own post.
    pub fn message(&self, event_id: &str, sd: &SigningData) -> Result<Message> {
        let event = EventIdString(event_id.to_string());
        match self {
            PendingStatementBody::CastVoteError {
                election_id,
                pseudonym,
                error,
                voter_id,
                area_id,
            } => Message::cast_vote_error_message(
                event,
                ElectionIdString(election_id.clone()),
                pseudonym.clone(),
                CastVoteErrorString(error.clone()),
                sd,
                VoterIpString(String::new()),
                VoterCountryString(String::new()),
                Some(voter_id.clone()),
                area_id.clone(),
            ),
            PendingStatementBody::EnrollmentProblems { problems } => Message::keycloak_user_event(
                event,
                KeycloakEventTypeString(
                    crate::services::enrollment_windows::PROBLEM_LOG_EVENT_TYPE.to_string(),
                ),
                ErrorMessageString(crate::services::privacy_signin::safe_error_text(problems)),
                None,
                None,
                sd,
                None,
            ),
            PendingStatementBody::BallotPublicationFailure { failure, username } => {
                Message::ballot_publication_failure_message(
                    event,
                    failure.clone(),
                    sd,
                    username.clone(),
                )
            }
            PendingStatementBody::AdminCertificateEvent {
                action,
                subject_dns,
                user_id,
                username,
                admin_public_key,
                admin_signature,
            } => {
                let statement = Message::certificate_auth_event_statement(
                    event,
                    action.clone(),
                    subject_dns.clone(),
                );
                let admin_pk = VerificationKey::from_b64_string(admin_public_key)
                    .context("The administrator's public key is unreadable")?;
                let signature = Signature::from_b64_string(admin_signature)
                    .context("The administrator's signature is unreadable")?;
                // The administrator's own signature, checked, then the board's.
                sd.attest(
                    statement,
                    "",
                    admin_pk,
                    signature,
                    Some(user_id.clone()),
                    username.clone(),
                )
            }
            PendingStatementBody::Entry { draft, .. } => draft.complete(sd),
        }
    }

    /// The identifier fields (user IDs, usernames, areas, elections,
    /// publications, tasks), to bound their size and form.
    fn identifiers(&self) -> Vec<&str> {
        match self {
            PendingStatementBody::CastVoteError {
                election_id,
                voter_id,
                area_id,
                ..
            } => vec![optional_text(election_id), voter_id, area_id],
            PendingStatementBody::EnrollmentProblems { .. } => vec![],
            PendingStatementBody::BallotPublicationFailure { failure, username } => vec![
                failure.publication_id.0.as_str(),
                failure.task_id.as_str(),
                optional_text(username),
            ],
            PendingStatementBody::AdminCertificateEvent {
                user_id,
                username,
                admin_public_key,
                admin_signature,
                ..
            } => vec![
                user_id,
                optional_text(username),
                admin_public_key,
                admin_signature,
            ],
            PendingStatementBody::Entry {
                draft,
                admin_user_id,
            } => {
                let mut identifiers = vec![
                    optional_text(admin_user_id),
                    optional_text(&draft.user_id),
                    optional_text(&draft.username),
                    optional_text(&draft.area_id),
                ];
                if let Some(sender) = &draft.sender {
                    identifiers.extend([sender.public_key.as_str(), sender.signature.as_str()]);
                }
                identifiers
            }
        }
    }

    /// The free-text fields, to bound their size.
    fn texts(&self) -> Vec<&str> {
        match self {
            PendingStatementBody::CastVoteError { error, .. } => vec![error],
            PendingStatementBody::EnrollmentProblems { problems } => vec![problems],
            PendingStatementBody::BallotPublicationFailure { failure, .. } => {
                vec![failure.error.0.as_str()]
            }
            PendingStatementBody::AdminCertificateEvent { subject_dns, .. } => {
                subject_dns.iter().map(String::as_str).collect()
            }
            // Made by our own builders, some of a size only its action knows
            // (a readiness report, the elections of a large event).
            PendingStatementBody::Entry { .. } => vec![],
        }
    }

    /// Checks an action's entry: a statement an action may record, of this
    /// election event and time, and signed by an administrator only if it names
    /// them.
    fn check_entry(&self, election_event_id: &str, occurred_at: u64) -> Result<()> {
        let PendingStatementBody::Entry {
            draft,
            admin_user_id,
        } = self
        else {
            return Ok(());
        };
        ensure!(
            is_action_statement(&draft.statement.body),
            "An action may not record a {} statement",
            draft.statement.head.kind
        );
        ensure!(
            draft.statement.head.event.0 == election_event_id,
            "The entry's statement is of another election event"
        );
        ensure!(
            draft.timestamp() == occurred_at,
            "The entry's statement is of another time"
        );
        ensure!(
            draft.sender.is_some() == admin_user_id.is_some(),
            "The entry doesn't say whose signature it carries"
        );
        Ok(())
    }
}

/// An unsigned statement queued by a trusted producer, bound to where and
/// when it belongs. See the module documentation.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct PendingStatement {
    /// [`PENDING_STATEMENT_VERSION`].
    pub version: u32,
    pub origin: PendingOrigin,
    pub tenant_id: String,
    pub election_event_id: String,
    /// When it happened, in seconds since the Unix epoch: the statement's time.
    pub occurred_at: u64,
    pub statement: PendingStatementBody,
}

impl PendingStatement {
    /// A statement of `statement`'s own origin, happening now.
    pub fn new(tenant_id: &str, election_event_id: &str, statement: PendingStatementBody) -> Self {
        PendingStatement {
            version: PENDING_STATEMENT_VERSION,
            origin: statement.origin(),
            tenant_id: tenant_id.to_string(),
            election_event_id: election_event_id.to_string(),
            occurred_at: electoral_log::timestamp(),
            statement,
        }
    }

    /// An action's entry, happening when its statement says.
    pub fn of_action(
        tenant_id: &str,
        election_event_id: &str,
        draft: MessageDraft,
        admin_user_id: Option<String>,
    ) -> Self {
        let occurred_at = draft.timestamp();
        PendingStatement {
            occurred_at,
            ..PendingStatement::new(
                tenant_id,
                election_event_id,
                PendingStatementBody::Entry {
                    draft: Box::new(draft),
                    admin_user_id,
                },
            )
        }
    }

    /// Checks it as the batch task will ([`PendingStatement::read`]), before it
    /// is written: what can't be signed later is refused with its action, not
    /// dead-lettered after it.
    pub fn check_before_writing(&self, delivery_id: &str) -> Result<()> {
        let now = electoral_log::timestamp();
        let written_ms = i64::try_from(now.saturating_mul(1000)).unwrap_or(i64::MAX);
        self.validate(&self.reference_event(delivery_id)?, written_ms, now)
            .context("This electoral-log entry could never be signed")
    }

    /// The scope its entry belongs to.
    pub fn scope(&self) -> String {
        crate::services::electoral_log_deferral::scope_key(&self.tenant_id, &self.election_event_id)
    }

    /// The event-queue event that refers to it under `delivery_id`.
    pub fn reference_event(&self, delivery_id: &str) -> Result<LogEventInput> {
        Ok(LogEventInput {
            delivery_id: Some(delivery_id.to_string()),
            election_event_id: self.election_event_id.clone(),
            message_type: LogMessageType::Internal,
            user_id: None,
            username: None,
            tenant_id: self.tenant_id.clone(),
            body: LogEventBody::Plain(
                serde_json::to_string(&PendingRef {
                    pending_statement_ref: delivery_id.to_string(),
                })
                .context("Error serializing a pending statement reference")?,
            ),
            event_time_ms: None,
            details: None,
            admin_event: None,
            deferral: None,
        })
    }

    /// Writes it to the action database's outbox in a short transaction of its
    /// own, under its scope's lock (exclusive), for an entry with no change of
    /// its own to be saved with; the outbox's relay hands it to the electoral
    /// log. Its log's direct posts are refused until it is stored. Works from
    /// Harvest as from Windmill (both reach the action database and the vault).
    /// Never call it while a transaction of the caller holds the same scope's
    /// lock: it would wait for that transaction, and be refused. Returns its
    /// delivery ID.
    pub async fn queue(&self) -> Result<String> {
        let delivery_id = self.origin.delivery_id();
        self.queue_as(&delivery_id).await?;
        Ok(delivery_id)
    }

    /// [`Self::queue`] under a delivery ID of its origin.
    pub async fn queue_as(&self, delivery_id: &str) -> Result<()> {
        // An administrator-signed entry goes through its action's outbox, never here.
        ensure!(
            self.statement.admin().is_none(),
            "An administrator-signed entry is recorded through its action's outbox"
        );
        let mut client = crate::services::database::get_hasura_pool()
            .await
            .get()
            .await
            .context("Error connecting to the action database")?;
        let tx = client
            .transaction()
            .await
            .context("Error starting the pending statement's transaction")?;
        // As an action takes it: a direct post comes either before this entry or
        // after it is stored.
        crate::services::electoral_log_outbox::lock_scope_to_write(&tx, &self.scope()).await?;
        crate::services::electoral_log_outbox::insert_outbox_row(&tx, delivery_id, self, None)
            .await?;
        tx.commit()
            .await
            .context("Error committing a pending statement")?;
        crate::tasks::audit_log_outbox::kick_audit_log_outbox();
        tracing::info!(
            origin = self.origin.as_str(),
            delivery_id,
            "The electoral-log entry is queued, to be signed and stored"
        );
        Ok(())
    }

    /// Writes its waiting row and its reference on the event queue, in one
    /// task-queue transaction under its scope's exclusive lock. `relayed`, for
    /// an entry relayed from an action's outbox (`electoral_log_outbox`), is
    /// when it was written there and its place (`seq`): the row keeps them, so
    /// its order and time checks are the action's, however late the relay. An
    /// entry already waiting under this delivery ID is left as it is (a relay
    /// repeated after a crash adds nothing). Workers only: the producer role
    /// may not write the table.
    pub async fn write_waiting(
        &self,
        delivery_id: &str,
        relayed: Option<(i64, i64)>,
        mac: Option<&[u8]>,
    ) -> Result<()> {
        use crate::services::electoral_log_deferral::{lock_scopes, WAITING_TABLE};
        let reference = crate::services::electoral_log_dead_letter::event_message(
            &self.reference_event(delivery_id)?,
        )?;
        let statement =
            serde_json::to_value(self).context("Error serializing a pending statement")?;
        let queue = crate::services::celery_app::Queue::ElectoralLogEvent.queue_name();
        let (created_ms, order): (Option<i64>, i64) = match relayed {
            Some((created_ms, seq)) => (Some(created_ms), seq),
            None => (None, 0),
        };
        let mut client = crate::services::database::try_get_queue_pool()
            .await?
            .get()
            .await
            .context("Error connecting to the task-queue database")?;
        let tx = client
            .transaction()
            .await
            .context("Error starting the pending statement's transaction")?;
        lock_scopes(&*tx, &[self.scope()]).await?;
        let written = tx
            .query(
                &format!(
                    "INSERT INTO {WAITING_TABLE} \
                     (delivery_id, scope, since_ms, ord, due_at, statement, created_at, mac) \
                     VALUES ($1, $2, \
                     COALESCE($4::bigint, (extract(epoch FROM clock_timestamp()) * 1000)::bigint), \
                     $5::bigint, clock_timestamp(), $3, \
                     COALESCE(to_timestamp($4::bigint / 1000.0::double precision), clock_timestamp()), \
                     $6) \
                     ON CONFLICT (delivery_id) DO NOTHING RETURNING delivery_id"
                ),
                &[&delivery_id, &self.scope(), &statement, &created_ms, &order, &mac],
            )
            .await
            .context("Error writing a pending statement")?;
        if !written.is_empty() {
            let msg_id: i64 = tx
                .query_one(
                    "SELECT pgmq.send($1::text, $2::jsonb)",
                    &[&queue, &reference],
                )
                .await
                .context("Error queueing a pending statement's reference")?
                .get(0);
            // The row's copy on the queue is that exact message.
            tx.execute(
                &format!("UPDATE {WAITING_TABLE} SET copy_msg_id = $1 WHERE delivery_id = $2"),
                &[&msg_id, &delivery_id],
            )
            .await
            .context("Error recording a pending statement's reference")?;
        }
        tx.commit()
            .await
            .context("Error committing a pending statement")?;
        Ok(())
    }

    /// Reads and checks the pending statement a reference event names (see
    /// the module documentation), before anything is signed.
    /// Its MAC is checked with the tenant's `mac_key` (no key: refused),
    /// whoever signs it; an administrator-signed one also carries its
    /// administrator's signature.
    pub fn read(
        input: &LogEventInput,
        stored: Option<StoredPending>,
        mac_key: Option<[u8; 32]>,
        now: u64,
    ) -> Result<PendingStatement> {
        ensure!(
            input.message_type == LogMessageType::Internal,
            "Not an internal event"
        );
        let delivery_id = input.delivery_id.as_deref().unwrap_or_default();
        ensure!(
            pending_ref(&input.body.as_raw()).as_deref() == Some(delivery_id),
            "The reference names another delivery than its event's"
        );
        let stored = stored
            .ok_or_else(|| anyhow!("No worker queued a pending statement {delivery_id:?}"))?;
        let pending: PendingStatement =
            serde_json::from_value(stored.statement).context("Not a pending statement")?;
        ensure!(
            stored.scope == pending.scope(),
            "The pending statement is not of its row's scope"
        );
        // Every statement (an administrator-signed one too: its MAC binds its
        // delivery ID, so a copy under another ID is refused).
        let key = mac_key.ok_or_else(|| anyhow!("The tenant has no pending-statement MAC key"))?;
        verify_pending_mac(&key, delivery_id, &pending, stored.mac.as_deref())?;
        pending.validate(input, stored.created_ms, now)?;
        Ok(pending)
    }

    fn validate(&self, input: &LogEventInput, created_ms: i64, now: u64) -> Result<()> {
        ensure!(
            self.version == PENDING_STATEMENT_VERSION,
            "Unknown pending statement version {}",
            self.version
        );
        ensure!(
            self.statement.origin() == self.origin,
            "A {} statement may not be queued by {}",
            statement_kind(&self.statement),
            self.origin.as_str()
        );
        Uuid::parse_str(&self.tenant_id).context("Invalid pending statement tenant")?;
        Uuid::parse_str(&self.election_event_id)
            .context("Invalid pending statement election event")?;
        ensure!(
            self.tenant_id == input.tenant_id && self.election_event_id == input.election_event_id,
            "The pending statement is bound to another tenant or election event than its event"
        );
        let delivery_id = input.delivery_id.as_deref().unwrap_or_default();
        let uuid = delivery_id
            .strip_prefix(DELIVERY_PREFIX)
            .and_then(|rest| rest.strip_prefix(self.origin.as_str()))
            .and_then(|rest| rest.strip_prefix(':'))
            .ok_or_else(|| anyhow!("The pending statement's delivery ID is not of its origin"))?;
        Uuid::parse_str(uuid)
            .context("The pending statement's delivery ID is not of its origin")?;
        ensure!(self.occurred_at > 0, "The pending statement has no time");
        ensure!(
            self.occurred_at <= now.saturating_add(MAX_FUTURE_SECS),
            "The pending statement's time is in the future"
        );
        let written = u64::try_from(created_ms / 1000).unwrap_or(0);
        ensure!(
            self.occurred_at.saturating_add(MAX_LAG_SECS) >= written
                && self.occurred_at <= written.saturating_add(MAX_FUTURE_SECS),
            "The pending statement's time is not when it was written"
        );
        self.statement
            .check_entry(&self.election_event_id, self.occurred_at)?;
        for identifier in self.statement.identifiers() {
            ensure!(
                identifier.chars().count() <= MAX_ID_CHARS
                    && !identifier.chars().any(char::is_control),
                "A pending statement identifier is too long or not printable"
            );
        }
        for text in self.statement.texts() {
            ensure!(
                text.chars().count() <= MAX_FIELD_CHARS,
                "A pending statement field is too long"
            );
        }
        Ok(())
    }

    /// The statement, signed with `sd` (the board's system signer) at the
    /// time it happened.
    pub fn sign(&self, sd: &SigningData) -> Result<Message> {
        electoral_log::with_timestamp(self.occurred_at, || {
            self.statement.message(&self.election_event_id, sd)
        })
    }
}

fn statement_kind(statement: &PendingStatementBody) -> &'static str {
    match statement {
        PendingStatementBody::CastVoteError { .. } => "cast-vote-error",
        PendingStatementBody::EnrollmentProblems { .. } => "enrollment-problems",
        PendingStatementBody::BallotPublicationFailure { .. } => "ballot-publication-failure",
        PendingStatementBody::AdminCertificateEvent { .. } => "admin-certificate-event",
        PendingStatementBody::Entry { .. } => "entry",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use electoral_log::messages::newtypes::{BallotPublicationIdString, BallotPublicationStage};
    use voting_crypto::signing::{SigningKey, VerificationKey};

    const TENANT: &str = "90505c8a-23a9-4cdf-a26b-4e19f6a097d5";
    const EVENT: &str = "fdd21db2-dd68-4974-90eb-7f2750b2b5df";
    const OTHER: &str = "6f0c5c2e-3f43-4a5e-9d55-0d6a3e1f7b21";

    fn failure() -> PendingStatementBody {
        PendingStatementBody::BallotPublicationFailure {
            failure: BallotPublicationFailure {
                publication_id: BallotPublicationIdString("publication".into()),
                task_id: "task".into(),
                stage: BallotPublicationStage::Publish,
                error: ErrorMessageString("refused".into()),
            },
            username: Some("admin".into()),
        }
    }

    /// The tenant's pending-statement MAC key, in these tests.
    const KEY: [u8; 32] = [7; 32];

    /// As the relay writes it: the row (with its MAC) and its reference event.
    fn queued(pending: &PendingStatement) -> (LogEventInput, StoredPending) {
        let delivery_id = pending.origin.delivery_id();
        (
            pending.reference_event(&delivery_id).unwrap(),
            StoredPending {
                statement: serde_json::to_value(pending).unwrap(),
                scope: pending.scope(),
                created_ms: i64::try_from(electoral_log::timestamp()).unwrap() * 1000,
                mac: Some(pending_mac(&KEY, &delivery_id, pending).unwrap()),
            },
        )
    }

    fn reread(input: &LogEventInput, stored: &StoredPending) -> Result<PendingStatement> {
        PendingStatement::read(
            input,
            Some(stored.clone()),
            Some(KEY),
            electoral_log::timestamp(),
        )
    }

    #[test]
    fn a_trusted_statement_is_read_back_and_signed_at_its_time() {
        let mut pending = PendingStatement::new(TENANT, EVENT, failure());
        let at = electoral_log::timestamp() - 30;
        pending.occurred_at = at;
        let (input, stored) = queued(&pending);
        assert!(input
            .delivery_id
            .as_deref()
            .unwrap()
            .starts_with("pending:ballot-publication:"));
        // The event carries a reference only, never the statement: exactly one
        // key, the reference, naming its own delivery ID.
        let body: serde_json::Value = serde_json::from_str(&input.body.as_raw()).unwrap();
        let object = body.as_object().unwrap();
        assert_eq!(object.len(), 1);
        assert_eq!(
            object[PENDING_REF_KEY].as_str(),
            input.delivery_id.as_deref()
        );
        let read = reread(&input, &stored).unwrap();
        let key = SigningKey::generate().unwrap();
        let sd = SigningData::new(key.clone(), "", key.clone());
        let message = read.sign(&sd).unwrap();
        message
            .verify(&VerificationKey::from_sk(&key).unwrap())
            .unwrap();
        assert_eq!(message.statement.head.timestamp, at);
        assert_eq!(message.statement.head.event.0, EVENT);
        // Signed again later (it waited), the statement is the same bytes.
        use voting_crypto::RecordSerialize;
        let again = read.sign(&sd).unwrap();
        assert_eq!(
            again.statement.record_serialize().unwrap(),
            message.statement.record_serialize().unwrap()
        );
    }

    #[test]
    fn a_system_signed_statement_needs_its_mac_under_the_tenants_key() {
        let pending = PendingStatement::new(TENANT, EVENT, failure());
        let (event, stored) = queued(&pending);
        assert!(reread(&event, &stored).is_ok());
        // No MAC (a row written directly, as whoever can write the tables could).
        let mut none = stored.clone();
        none.mac = None;
        assert!(reread(&event, &none).is_err());
        // A MAC under another key (any key but the vault's: a forger who knows
        // only the old public demo master secret can't read the vault's).
        let mut other_key = stored.clone();
        let delivery_id = event.delivery_id.clone().unwrap();
        other_key.mac = Some(pending_mac(&[9; 32], &delivery_id, &pending).unwrap());
        assert!(reread(&event, &other_key).is_err());
        // A MAC over other content, or another delivery ID.
        let mut other = pending.clone();
        other.occurred_at -= 1;
        let mut moved = stored.clone();
        moved.statement = serde_json::to_value(&other).unwrap();
        assert!(reread(&event, &moved).is_err());
        let mut elsewhere = stored.clone();
        elsewhere.mac =
            Some(pending_mac(&KEY, "pending:ballot-publication:other", &pending).unwrap());
        assert!(reread(&event, &elsewhere).is_err());
        // No key for the tenant: refused.
        assert!(
            PendingStatement::read(&event, Some(stored), None, electoral_log::timestamp()).is_err()
        );
    }

    #[test]
    fn the_vault_encryption_under_one_master_key_is_unreadable_with_another() {
        // The MAC key is a vault secret, encrypted under the install's master
        // key: a value encrypted under a generated master key can't be read
        // with the old public demo default.
        use cryptography::utils::symm::{decrypt, encrypt, gen_key, sk_from_bytes};
        let generated = gen_key().unwrap();
        let public_default = sk_from_bytes(&[0x11; 32]).unwrap();
        let sealed = encrypt(generated, &KEY).unwrap();
        assert!(decrypt(&public_default, &sealed).is_err());
    }

    #[test]
    fn an_enrollment_problem_is_of_the_event_type_the_direct_post_uses() {
        use electoral_log::messages::statement::StatementBody;
        let key = SigningKey::generate().unwrap();
        let sd = SigningData::new(key.clone(), "", key);
        let message = PendingStatementBody::EnrollmentProblems {
            problems: "two posts".into(),
        }
        .message(EVENT, &sd)
        .unwrap();
        let StatementBody::KeycloakUserEvent(_, event_type) = &message.statement.body else {
            panic!("not a Keycloak user event");
        };
        assert_eq!(
            event_type.0,
            crate::services::enrollment_windows::PROBLEM_LOG_EVENT_TYPE
        );
    }

    #[test]
    fn a_forged_foreign_or_disallowed_statement_is_refused() {
        let good = PendingStatement::new(TENANT, EVENT, failure());
        let (event, stored) = queued(&good);
        assert!(reread(&event, &stored).is_ok());

        // No row: a reference forged on the queue names nothing a worker wrote.
        assert!(
            PendingStatement::read(&event, None, Some(KEY), electoral_log::timestamp()).is_err()
        );

        // A reference to another delivery than its event's.
        let mut other_ref = event.clone();
        other_ref.delivery_id = Some(PendingOrigin::BallotPublication.delivery_id());
        assert!(reread(&other_ref, &stored).is_err());

        // Carried by an event of another election event or tenant.
        let mut other_event = event.clone();
        other_event.election_event_id = OTHER.into();
        assert!(reread(&other_event, &stored).is_err());
        let mut other_tenant = event.clone();
        other_tenant.tenant_id = OTHER.into();
        assert!(reread(&other_tenant, &stored).is_err());

        // A row of another scope.
        let mut foreign_row = stored.clone();
        foreign_row.scope = format!("{TENANT}/{OTHER}");
        assert!(reread(&event, &foreign_row).is_err());

        // A kind its origin may not queue.
        let mut wrong_origin = good.clone();
        wrong_origin.origin = PendingOrigin::CastVoteRefusal;
        let mut row = stored.clone();
        row.statement = serde_json::to_value(&wrong_origin).unwrap();
        assert!(reread(&event, &row).is_err());

        // An unknown origin, kind or version, or an extra field: not this type.
        let mut value = serde_json::to_value(&good).unwrap();
        value["origin"] = "anyone".into();
        row.statement = value;
        assert!(reread(&event, &row).is_err());
        for kind in [
            "external-api-request",
            "election-published",
            "cast-vote",
            "readiness-verified",
            "checkpoint",
        ] {
            let mut value = serde_json::to_value(&good).unwrap();
            value["statement"]["kind"] = kind.into();
            row.statement = value;
            assert!(reread(&event, &row).is_err(), "{kind}");
        }
        let mut value = serde_json::to_value(&good).unwrap();
        value["statement_bytes"] = "AAAA".into();
        row.statement = value;
        assert!(reread(&event, &row).is_err());
        let mut value = serde_json::to_value(&good).unwrap();
        value["version"] = 2.into();
        row.statement = value;
        assert!(reread(&event, &row).is_err());

        // Another producer's delivery ID.
        let mut squatting = event.clone();
        squatting.delivery_id = Some("readiness:entry".into());
        squatting.body =
            LogEventBody::Plain(r#"{"pending_statement_ref":"readiness:entry"}"#.into());
        assert!(reread(&squatting, &stored).is_err());

        // A time in the future, or long before the row was written.
        let mut future = good.clone();
        future.occurred_at = electoral_log::timestamp() + 3_600;
        let mut row = stored.clone();
        row.statement = serde_json::to_value(&future).unwrap();
        assert!(reread(&event, &row).is_err());
        let mut stale = good.clone();
        stale.occurred_at = electoral_log::timestamp() - MAX_LAG_SECS - 60;
        row.statement = serde_json::to_value(&stale).unwrap();
        assert!(reread(&event, &row).is_err());

        // Not an internal event.
        let mut keycloak = event.clone();
        keycloak.message_type = LogMessageType::KeycloakEvent("LOGIN".into());
        assert!(reread(&keycloak, &stored).is_err());

        // An identifier that isn't printable, a field too long.
        let control = PendingStatement::new(
            TENANT,
            EVENT,
            PendingStatementBody::CastVoteError {
                election_id: None,
                pseudonym: PseudonymHash(voting_crypto::hash::HashWrapper::new(
                    crate::services::insert_cast_vote::hash_voter_id("voter").unwrap(),
                )),
                error: "refused".into(),
                voter_id: "voter\n".into(),
                area_id: "area".into(),
            },
        );
        let (event, row) = queued(&control);
        assert!(reread(&event, &row).is_err());
        let huge = PendingStatement::new(
            TENANT,
            EVENT,
            PendingStatementBody::EnrollmentProblems {
                problems: "x".repeat(MAX_FIELD_CHARS + 1),
            },
        );
        let (event, row) = queued(&huge);
        assert!(reread(&event, &row).is_err());

        // A signed record's body is no reference.
        assert_eq!(pending_ref(r#"{"id":0,"message":[1]}"#), None);
    }

    fn certificate_event(admin: &SigningKey) -> PendingStatement {
        crate::services::electoral_log::admin_signed_certificate_event(
            admin,
            TENANT,
            EVENT,
            CertificateAuthEventAction::Import,
            vec!["CN=one".into()],
            "admin-id",
            Some("admin".into()),
        )
        .unwrap()
    }

    #[test]
    fn an_admin_signed_certificate_event_keeps_the_admin_signature_and_adds_only_the_boards() {
        let admin = SigningKey::generate().unwrap();
        let board = SigningKey::generate().unwrap();
        let pending = certificate_event(&admin);
        let (event, stored) = queued(&pending);
        let read = reread(&event, &stored).unwrap();
        assert_eq!(
            read.statement.admin(),
            Some((
                "admin-id",
                VerificationKey::from_sk(&admin)
                    .unwrap()
                    .to_b64_string()
                    .unwrap()
                    .as_str()
            ))
        );
        // The board's signer (the system key here) attests; the sender is the admin.
        let sd = SigningData::new(board.clone(), "", board.clone());
        let message = read.sign(&sd).unwrap();
        message
            .verify(&VerificationKey::from_sk(&board).unwrap())
            .unwrap();
        assert_eq!(message.sender.pk, VerificationKey::from_sk(&admin).unwrap());
        assert_eq!(message.statement.head.timestamp, pending.occurred_at);
        assert_eq!(message.user_id.as_deref(), Some("admin-id"));
    }

    #[test]
    fn a_tampered_or_foreign_admin_signed_event_is_never_attested() {
        let admin = SigningKey::generate().unwrap();
        let other = SigningKey::generate().unwrap();
        let board = SigningKey::generate().unwrap();
        let sd = SigningData::new(board.clone(), "", board);
        let pending = certificate_event(&admin);

        // Tampered: another subject than the one the admin signed.
        let mut tampered = pending.clone();
        if let PendingStatementBody::AdminCertificateEvent { subject_dns, .. } =
            &mut tampered.statement
        {
            *subject_dns = vec!["CN=two".into()];
        }
        assert!(tampered.sign(&sd).is_err());
        // Another time than the one signed.
        let mut moved = pending.clone();
        moved.occurred_at -= 1;
        assert!(moved.sign(&sd).is_err());
        // Another key named as the admin's.
        let mut foreign = pending.clone();
        if let PendingStatementBody::AdminCertificateEvent {
            admin_public_key, ..
        } = &mut foreign.statement
        {
            *admin_public_key = VerificationKey::from_sk(&other)
                .unwrap()
                .to_b64_string()
                .unwrap();
        }
        assert!(foreign.sign(&sd).is_err());
        // Its MAC binds its delivery ID: the same row under another one (a
        // replay), without a MAC, or with a changed statement, is refused.
        let (event, row) = queued(&pending);
        reread(&event, &row).unwrap();
        let (other_event, _) = queued(&pending);
        assert!(
            reread(&other_event, &row).is_err(),
            "a copy under another delivery ID"
        );
        let mut unmacked = row.clone();
        unmacked.mac = None;
        assert!(reread(&event, &unmacked).is_err(), "no MAC");
        let mut changed = row.clone();
        changed.statement = serde_json::to_value(&tampered).unwrap();
        assert!(reread(&event, &changed).is_err(), "a changed statement");
        // Its own origin only.
        let mut wrong_origin = pending.clone();
        wrong_origin.origin = PendingOrigin::BallotPublication;
        let (event, mut row) = queued(&pending);
        row.statement = serde_json::to_value(&wrong_origin).unwrap();
        assert!(reread(&event, &row).is_err());
    }
}
