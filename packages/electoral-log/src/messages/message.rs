// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::ElectoralLogMessage;
use anyhow::Result;
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};

use crate::signer::{software, MessageSigner, SharedSigner};
use tracing::instrument;
use voting_crypto::hash::HASH_LENGTH_BYTES;
use voting_crypto::signing::Signature;
use voting_crypto::signing::SigningKey;
use voting_crypto::signing::VerificationKey;
use voting_crypto::RecordSerialize;

use crate::database_seal::BallotDatabaseSealManifest;
use crate::messages::statement::Statement;
use crate::messages::statement::StatementBody;
use crate::messages::statement::StatementEventType;
use crate::messages::statement::StatementHead;
use crate::messages::statement::{
    ballot_box_seal_failed_description, ballot_box_sealed_description,
    tally_ballot_box_rejected_description, tally_ballot_box_verified_description,
};
use crate::seal::BallotBoxSealManifest;
use voting_crypto::hash::Hash;

use super::newtypes::*;
use crate::messages::newtypes::{
    CertificateAuthEventAction, CertificateSubjectDnsString, EventIdString,
};
use std::fmt;

/// We use this when the statement is not related to any election event
/// For the moment the only case is admin_public_key_message, which is
/// a cross-event statement
pub const GENERIC_EVENT: &'static str = "Generic Event";

#[derive(BorshSerialize, BorshDeserialize, Serialize, Deserialize, std::fmt::Debug)]
pub struct Message {
    /// The signature scheme of its signatures
    /// ([`crate::signature::SIGNATURE_VERSION`]); first, so a stored
    /// message's bytes start with it.
    pub signature_version: u8,
    pub sender: Sender,
    pub sender_signature: Signature,
    pub system_signature: Signature,
    pub statement: Statement,
    pub artifact: Option<Vec<u8>>,
    pub user_id: Option<String>,
    pub username: Option<String>,
    pub election_id: Option<String>,
    pub area_id: Option<String>,
    pub ballot_id: Option<String>,
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match serde_json::to_string(self) {
            Ok(json_str) => write!(f, "{}", json_str),
            Err(_) => Err(fmt::Error),
        }
    }
}

impl Message {
    /// Authority-signed receipt binding; the row carries no private identity.
    pub fn ballot_received_message(
        pseudonym: &str,
        evidence: super::privacy::BallotReceivedEvidence,
        system_key: &dyn MessageSigner,
    ) -> Result<Self> {
        let receipt: serde_json::Value = serde_json::from_str(&evidence.received_ballot_json)?;
        let ballot_id = receipt
            .get("ballot_id")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("Received evidence has no Ballot ID"))?
            .to_owned();
        let event = evidence.election_event_id.clone();
        let election = evidence.election_id.clone();
        Self::private_ballot_message(
            &event,
            &election,
            pseudonym,
            Some(ballot_id),
            StatementBody::BallotReceived(evidence),
            None,
            system_key,
        )
    }

    pub fn privacy_cast_vote_message(
        pseudonym: &str,
        evidence: super::privacy::BallotCastEvidence,
        system_key: &dyn MessageSigner,
    ) -> Result<Self> {
        let event = evidence.election_event_id.clone();
        let election = evidence.election_id.clone();
        let ballot_id = evidence.ballot_id.clone();
        Self::private_ballot_message(
            &event,
            &election,
            pseudonym,
            Some(ballot_id),
            StatementBody::PrivacyCastVote(evidence),
            None,
            system_key,
        )
    }

    pub fn private_ballot_event_message(
        event: &str,
        pseudonym: &str,
        evidence: super::privacy::PrivateBallotEvent,
        system_key: &dyn MessageSigner,
    ) -> Result<Self> {
        let election = evidence.election_id.clone();
        let ballot_id = evidence.ballot_id.clone();
        Self::private_ballot_message(
            event,
            &election,
            pseudonym,
            ballot_id,
            StatementBody::PrivateBallotEvent(evidence),
            None,
            system_key,
        )
    }

    /// Uses the persisted occurrence time so delayed/retried audit evidence
    /// always signs identical bytes and reports when auditing actually happened.
    pub fn private_ballot_event_message_at(
        event: &str,
        pseudonym: &str,
        evidence: super::privacy::PrivateBallotEvent,
        occurred_at: u64,
        system_key: &dyn MessageSigner,
    ) -> Result<Self> {
        let election = evidence.election_id.clone();
        let ballot_id = evidence.ballot_id.clone();
        Self::private_ballot_message(
            event,
            &election,
            pseudonym,
            ballot_id,
            StatementBody::PrivateBallotEvent(evidence),
            Some(occurred_at),
            system_key,
        )
    }

    fn private_ballot_message(
        event: &str,
        election: &str,
        pseudonym: &str,
        ballot_id: Option<String>,
        body: StatementBody,
        occurred_at: Option<u64>,
        system_key: &dyn MessageSigner,
    ) -> Result<Self> {
        let hash = super::privacy::pseudonym_hash(pseudonym)
            .ok_or_else(|| anyhow::anyhow!("Invalid canonical pseudonym"))?;
        let expected = match &body {
            StatementBody::BallotReceived(e) => &e.pseudonym_hash,
            StatementBody::PrivacyCastVote(e) => &e.pseudonym_hash,
            StatementBody::PrivateBallotEvent(e) => &e.pseudonym_hash,
            _ => anyhow::bail!("Not a private ballot statement"),
        };
        anyhow::ensure!(
            &hash == expected,
            "Pseudonym does not match signed evidence"
        );
        let mut head = StatementHead::from_body(EventIdString(event.into()), &body);
        if let Some(occurred_at) = occurred_at {
            head.timestamp = occurred_at;
        }
        let receipt_time = match &body {
            StatementBody::BallotReceived(e) => Some((&e.received_ballot_json, "received_at")),
            StatementBody::PrivacyCastVote(e) => Some((&e.cast_receipt_json, "cast_at")),
            _ => None,
        };
        if let Some((receipt, field)) = receipt_time {
            let receipt: serde_json::Value = serde_json::from_str(receipt)?;
            let timestamp = receipt
                .get(field)
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| anyhow::anyhow!("Private ballot receipt has no timestamp"))?;
            head.timestamp = chrono::DateTime::parse_from_rfc3339(timestamp)?
                .timestamp()
                .try_into()
                .map_err(|_| anyhow::anyhow!("Private ballot receipt timestamp precedes epoch"))?;
        }
        Self::sign(
            Statement::new(head, body),
            None,
            system_key,
            pseudonym,
            system_key,
            None,
            Some(pseudonym.into()),
            Some(election.into()),
            None,
            ballot_id,
        )
    }

    pub fn pseudonym_resolved_message(
        event: &str,
        resolution: super::privacy::PseudonymResolution,
        signing: &SigningData,
    ) -> Result<Self> {
        let actor = resolution.actor_id.clone();
        Self::from_body(
            EventIdString(event.into()),
            StatementBody::PseudonymResolved(resolution),
            signing,
            Some(actor),
            None,
            None,
            None,
            None,
        )
    }

    pub fn forensic_read_message(
        event: &str,
        read: super::privacy::ForensicRead,
        signing: &SigningData,
    ) -> Result<Self> {
        let actor = read.actor_id.clone();
        Self::from_body(
            EventIdString(event.into()),
            StatementBody::ForensicRead(read),
            signing,
            Some(actor),
            None,
            None,
            None,
            None,
        )
    }

    #[instrument(skip_all, err)]
    pub fn external_api_request_message(
        event_id: EventIdString,
        election_id: ElectionIdString,
        sd: &SigningData,
        voter_id: Option<String>,
        voter_username: Option<String>,
        direction: ExtApiRequestDirection,
        api_name: ExtApiName,
        operation: String,
    ) -> Result<Self> {
        let subject = ExternalApiSubject {
            user_id: voter_id.clone(),
            username: voter_username.clone(),
        };
        let body = StatementBody::ExternalApiRequest(
            event_id.clone(),
            subject,
            direction,
            api_name,
            operation,
        );
        Self::from_body(
            event_id,
            body,
            sd,
            voter_id.clone(),
            voter_username.clone(), /* username */
            election_id.0,
            None,
            None,
        )
    }
    /// Records a third-party voter registry reconciliation run event (patch
    /// generation or applying the Sequent-side diff) — see
    /// `StatementBody::ExternalReconciliation`. Named for the general
    /// capability, not the specific integration (Datafix) that first needed
    /// it.
    /// Unlike most `Message::*_message` constructors, this calls [`Self::sign`]
    /// directly instead of [`Self::from_body`] so `artifact` (the JSON of
    /// old/new values applied, for a `ChangesApplied` entry) can be carried —
    /// `from_body` always signs with `artifact: None`.
    #[instrument(skip_all, err)]
    pub fn external_reconciliation_message(
        event_id: EventIdString,
        kind: ExternalReconciliationKind,
        sequence: ExternalReconciliationSequenceString,
        generated_at: ExternalReconciliationGeneratedAtString,
        input_hash: ExternalReconciliationInputHashString,
        output_hash: ExternalReconciliationOutputHashString,
        artifact: Option<Vec<u8>>,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ExternalReconciliation(
            event_id.clone(),
            kind,
            sequence,
            generated_at,
            input_hash,
            output_hash,
        );
        let head = StatementHead::from_body(event_id, &body);
        let statement = Statement::new(head, body);

        Message::sign(
            statement,
            artifact,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            None, /* election_id: a reconciliation run is event-wide, not tied to one election */
            None, /* area_id */
            None, /* ballot_id */
        )
    }

    pub fn cast_vote_message(
        event: EventIdString,
        election: ElectionIdString,
        pseudonym_h: PseudonymHash,
        vote_h: CastVoteHash,
        sd: &SigningData,
        ip: VoterIpString,
        country: VoterCountryString,
        voter_id: Option<String>,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<Self> {
        let body =
            StatementBody::CastVote(election.clone(), pseudonym_h, vote_h.clone(), ip, country);
        Self::cast_vote_message_from_body(
            event,
            election,
            vote_h,
            body,
            sd,
            voter_id,
            voter_username,
            area_id,
        )
    }

    pub fn cast_vote_with_channel_message(
        event: EventIdString,
        election: ElectionIdString,
        pseudonym_h: PseudonymHash,
        vote_h: CastVoteHash,
        sd: &SigningData,
        ip: VoterIpString,
        country: VoterCountryString,
        voting_channel: VotingChannelString,
        voter_id: Option<String>,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<Self> {
        let body = StatementBody::CastVoteWithChannel(
            election.clone(),
            pseudonym_h,
            vote_h.clone(),
            ip,
            country,
            voting_channel,
        );
        Self::cast_vote_message_from_body(
            event,
            election,
            vote_h,
            body,
            sd,
            voter_id,
            voter_username,
            area_id,
        )
    }

    fn cast_vote_message_from_body(
        event: EventIdString,
        election: ElectionIdString,
        vote_h: CastVoteHash,
        body: StatementBody,
        sd: &SigningData,
        voter_id: Option<String>,
        voter_username: Option<String>,
        area_id: String,
    ) -> Result<Self> {
        let ballot_id: String = vote_h
            .0
            .into_inner()
            .iter()
            .take(HASH_LENGTH_BYTES / 2)
            .map(|b| format!("{:02x}", b))
            .collect();

        Self::from_body(
            event,
            body,
            sd,
            voter_id.clone(),
            voter_username.clone(), /* username */
            election.0,
            Some(area_id),
            Some(ballot_id),
        )
    }

    pub fn cast_vote_error_message(
        event: EventIdString,
        election: ElectionIdString,
        pseudonym_h: PseudonymHash,
        error: CastVoteErrorString,
        sd: &SigningData,
        ip: VoterIpString,
        country: VoterCountryString,
        voter_id: Option<String>,
        area_id: String,
    ) -> Result<Self> {
        let body = StatementBody::CastVoteError(election.clone(), pseudonym_h, error, ip, country);
        Self::from_body(
            event,
            body,
            sd,
            voter_id,
            None, /* username */
            election.0,
            Some(area_id),
            None,
        )
    }

    /// `configuration` is the signed configuration the event was imported
    /// from, with the designs this publication published; `None` for an
    /// event that was not imported from a package.
    pub fn election_published_message(
        event: EventIdString,
        election: ElectionIdString,
        ballot_pub_id: BallotPublicationIdString,
        configuration: Option<PublishedConfiguration>,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = match configuration {
            Some(configuration) => StatementBody::ElectionPublishWithConfiguration(
                election.clone(),
                ballot_pub_id,
                configuration,
            ),
            None => StatementBody::ElectionPublish(election.clone(), ballot_pub_id),
        };
        Self::from_body(event, body, sd, user_id, username, election.0, None, None)
    }

    pub fn election_open_message(
        event: EventIdString,
        election: Option<ElectionIdString>,
        election_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        match election {
            Some(election) => {
                let body =
                    StatementBody::ElectionVotingPeriodOpen(election.clone(), voting_channel);
                Self::from_body(event, body, sd, user_id, username, election.0, None, None)
            }
            None => {
                let body = StatementBody::ElectionEventVotingPeriodOpen(
                    event.clone(),
                    ElectionsIdsString(election_ids.clone()),
                    voting_channel,
                );
                Self::from_body(event, body, sd, user_id, username, None, None, None)
            }
        }
    }

    pub fn election_pause_message(
        event: EventIdString,
        election: Option<ElectionIdString>,
        voting_channel: VotingChannelString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        match election {
            Some(election) => {
                let body =
                    StatementBody::ElectionVotingPeriodPause(election.clone(), voting_channel);
                Self::from_body(event, body, sd, user_id, username, election.0, None, None)
            }
            None => {
                let body =
                    StatementBody::ElectionEventVotingPeriodPause(event.clone(), voting_channel);
                Self::from_body(event, body, sd, user_id, username, None, None, None)
            }
        }
    }

    pub fn election_close_message(
        event: EventIdString,
        election: Option<ElectionIdString>,
        election_ids: Option<Vec<String>>,
        voting_channel: VotingChannelString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        match election {
            Some(election) => {
                let body =
                    StatementBody::ElectionVotingPeriodClose(election.clone(), voting_channel);
                Self::from_body(event, body, sd, user_id, username, election.0, None, None)
            }
            None => {
                let body = StatementBody::ElectionEventVotingPeriodClose(
                    event.clone(),
                    ElectionsIdsString(election_ids.clone()),
                    voting_channel,
                );
                Self::from_body(event, body, sd, user_id, username, None, None, None)
            }
        }
    }

    pub fn keycloak_user_event(
        event: EventIdString,
        event_type: KeycloakEventTypeString,
        error: ErrorMessageString,
        user_id: Option<String>,
        username: Option<String>,
        sd: &SigningData,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::KeycloakUserEvent(error, event_type);
        Self::from_body(event, body, sd, user_id, username, None, area_id, None)
    }

    /// A Keycloak event stamped with when Keycloak saw it, not with when the
    /// entry is posted.
    #[allow(clippy::too_many_arguments)]
    pub fn keycloak_user_event_at(
        event: EventIdString,
        event_type: KeycloakEventTypeString,
        error: ErrorMessageString,
        timestamp: Timestamp,
        user_id: Option<String>,
        username: Option<String>,
        sd: &SigningData,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::KeycloakUserEvent(error, event_type);
        let head = StatementHead {
            timestamp,
            ..StatementHead::from_body(event, &body)
        };
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            None,
            area_id,
            None,
        )
    }

    pub fn keygen_message(
        event: EventIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::KeyGeneration;
        Self::from_body(event, body, sd, user_id, username, election_id, None, None)
    }

    pub fn key_insertion_start(
        event: EventIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        elections_ids: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::KeyInsertionStart;
        Self::from_body(
            event,
            body,
            sd,
            user_id,
            username,
            elections_ids,
            None,
            None,
        )
    }

    pub fn key_insertion_message(
        event: EventIdString,
        trustee_name: TrusteeNameString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        elections_ids: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::KeyInsertionCeremony(trustee_name);
        Self::from_body(
            event,
            body,
            sd,
            user_id,
            username,
            elections_ids,
            None,
            None,
        )
    }

    pub fn tally_open_message(
        event: EventIdString,
        election: ElectionIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::TallyOpen(election.clone());
        Self::from_body(event, body, sd, user_id, username, election.0, None, None)
    }

    pub fn tally_close_message(
        event: EventIdString,
        election: ElectionIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::TallyClose(election.clone());
        Self::from_body(event, body, sd, user_id, username, election.0, None, None)
    }

    pub fn phone_blacklist_entry_created_message(
        event: EventIdString,
        phone: PhoneE164String,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::PhoneBlacklistUpdated(phone, PhoneBlacklistAction::CreateEntry);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    pub fn phone_blacklist_entry_deleted_message(
        event: EventIdString,
        phone: PhoneE164String,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::PhoneBlacklistUpdated(phone, PhoneBlacklistAction::DeleteEntry);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    pub fn monitoring_config_changed_message(
        event: EventIdString,
        details: MonitoringConfigChangeDetails,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::MonitoringConfigChanged(event.clone(), details);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    pub fn configuration_package_message(
        event: EventIdString,
        details: ConfigurationPackageDetails,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ConfigurationPackage(event.clone(), details);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    pub fn configuration_package_with_content_hash_message(
        event: EventIdString,
        details: ConfigurationPackageImportDetails,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ConfigurationPackageWithContentHash(event.clone(), details);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    /// The hash manifest of a generated report. The entry is the user's
    /// when one asked for the report, and the system's otherwise.
    pub fn report_generated_message(
        event: EventIdString,
        details: ReportGeneratedDetails,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ReportGenerated(event.clone(), details);
        let event_type = match (&user_id, &username) {
            (None, None) => StatementEventType::SYSTEM,
            _ => StatementEventType::USER,
        };
        let head = StatementHead {
            event_type,
            ..StatementHead::from_body(event, &body)
        };
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            None,
            None,
            None,
        )
    }

    pub fn approval_matrix_updated_message(
        event: EventIdString,
        version: ApprovalMatrixVersion,
        digest: ApprovalMatrixDigestString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ApprovalMatrixUpdated(event.clone(), version, digest);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    /// One audit entry, in the log of `event` (a tenant or an election
    /// event). `timestamp` is when the action happened (the outbox row's
    /// `occurred_at`), not when the entry is posted.
    #[allow(clippy::too_many_arguments)]
    pub fn audit_message(
        event: EventIdString,
        entry: AuditLogEntry,
        timestamp: Timestamp,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::Audit(entry);
        let head = StatementHead {
            timestamp,
            ..StatementHead::from_body(event, &body)
        };
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            election_id,
            area_id,
            None,
        )
    }

    /// One entry of a signing step. The worker that posts the outbox calls
    /// it twice per step: for the USER entry with the person's user id and
    /// username, and for the SYSTEM entry with those of the person the step
    /// is about, if it names one. `timestamp` is when
    /// the step happened (the outbox row's `occurred_at`), not when the
    /// entry is posted.
    #[allow(clippy::too_many_arguments)]
    pub fn signing_message(
        event: EventIdString,
        entry: SigningLogEntry,
        timestamp: Timestamp,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::Signing(entry);
        let head = StatementHead {
            timestamp,
            ..StatementHead::from_body(event, &body)
        };
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            election_id,
            area_id,
            None,
        )
    }

    pub fn results_publication_action_message(
        event: EventIdString,
        details: ResultsPublicationDetails,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let election_id = details.route_election_id.0.clone();
        let body = StatementBody::ResultsPublicationAction(details);
        Self::from_body(event, body, sd, user_id, username, election_id, None, None)
    }

    pub fn ballot_publication_failure_message(
        event: EventIdString,
        details: BallotPublicationFailure,
        sd: &SigningData,
        username: Option<String>,
    ) -> Result<Self> {
        Self::from_body(
            event,
            StatementBody::BallotPublicationFailure(details),
            sd,
            None,
            username,
            None,
            None,
            None,
        )
    }

    pub fn electoral_log_checkpoint_message(
        event: EventIdString,
        details: ElectoralLogCheckpointV2,
        sd: &SigningData,
    ) -> Result<Self> {
        Self::from_body(
            event,
            StatementBody::ElectoralLogCheckpointV2(details),
            sd,
            None,
            None,
            None,
            None,
            None,
        )
    }

    pub fn electoral_log_continuation_message(
        event: EventIdString,
        details: ElectoralLogContinuation,
        sd: &SigningData,
    ) -> Result<Self> {
        Self::from_body(
            event,
            StatementBody::ElectoralLogContinuation(details),
            sd,
            None,
            None,
            None,
            None,
            None,
        )
    }

    pub fn send_template(
        event: EventIdString,
        _election: ElectionIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        message: Option<String>,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::SendCommunications(message);
        Self::from_body(event, body, sd, user_id, username, None, area_id, None)
    }

    pub fn voter_public_key_message(
        tenant_id: TenantIdString,
        event: EventIdString,
        user_hash: PseudonymHash,
        pk: PublicKeyDerB64,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::VoterPublicKey(tenant_id, event.clone(), user_hash, pk);
        Self::from_body(event, body, sd, user_id, username, None, area_id, None)
    }

    pub fn tally_resumed_with_resolution(
        event: EventIdString,
        election: ElectionIdString,
        resolution_ids: Vec<String>,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::TallyResumedWithResolution(
            election.clone(),
            ResolutionIdsString(resolution_ids),
        );
        Self::from_body(event, body, sd, None, None, election.0, None, None)
    }

    pub fn tally_paused_pending_resolutions(
        event: EventIdString,
        election: ElectionIdString,
        resolution_ids: Vec<String>,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::TallyPausedPendingResolution(
            election.clone(),
            ResolutionIdsString(resolution_ids),
        );
        Self::from_body(event, body, sd, None, None, election.0, None, None)
    }

    pub fn tally_tie_resolved(
        event: EventIdString,
        election: ElectionIdString,
        contest: ContestIdString,
        resolution_id: String,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::TallyTieResolved(
            election.clone(),
            contest,
            ResolutionIdsString(vec![resolution_id]),
        );
        Self::from_body(event, body, sd, user_id, username, election.0, None, None)
    }

    pub fn tally_tie_resolution_updated(
        event: EventIdString,
        election: ElectionIdString,
        contest: ContestIdString,
        resolution_id: String,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::TallyTieResolutionUpdated(
            election.clone(),
            contest,
            ResolutionIdsString(vec![resolution_id]),
        );
        Self::from_body(event, body, sd, user_id, username, election.0, None, None)
    }

    /// The statement of a certificate-authority event, unsigned: what its
    /// sender (the administrator) signs. Its time is [`crate::timestamp`].
    pub fn certificate_auth_event_statement(
        event: EventIdString,
        action: CertificateAuthEventAction,
        subject_dns: Vec<String>,
    ) -> Statement {
        let body =
            StatementBody::CertificateAuthEvent(action, CertificateSubjectDnsString(subject_dns));
        Statement::new(StatementHead::from_body(event, &body), body)
    }

    /// A message whose sender already signed `statement` (the sender's own,
    /// unchanged signature); only the system signature is made now. The
    /// sender's signature is checked first: a message is never attested for
    /// a signature that doesn't verify.
    #[allow(clippy::too_many_arguments)]
    pub fn with_sender_signature(
        statement: Statement,
        sender_name: &str,
        sender_pk: VerificationKey,
        sender_signature: Signature,
        system: &dyn MessageSigner,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
        ballot_id: Option<String>,
    ) -> Result<Message> {
        use crate::signature::{sign, verify, Domain};
        let bytes = statement.record_serialize()?;
        verify(&sender_pk, &sender_signature, Domain::Statement, &bytes)
            .map_err(|error| anyhow::anyhow!("the sender's signature doesn't verify: {error}"))?;
        let system_signature = sign(system, Domain::Statement, &bytes)?;
        Ok(Message {
            signature_version: crate::signature::SIGNATURE_VERSION,
            sender: Sender::new(sender_name.to_string(), sender_pk),
            sender_signature,
            system_signature,
            statement,
            artifact: None,
            user_id,
            username,
            election_id,
            area_id,
            ballot_id,
        })
    }

    pub fn certificate_auth_event_message(
        event: EventIdString,
        action: CertificateAuthEventAction,
        subject_dns: Vec<String>,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let subjects = CertificateSubjectDnsString(subject_dns);
        let body = StatementBody::CertificateAuthEvent(action, subjects);
        Self::from_body(event, body, sd, user_id, username, None, None, None)
    }

    pub fn admin_public_key_message(
        tenant_id: TenantIdString,
        user_id: Option<String>,
        username: Option<String>,
        pk: PublicKeyDerB64,
        sd: &SigningData,
        elections_ids: Option<String>,
        area_id: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::AdminPublicKey(tenant_id, user_id.clone(), pk);
        let event = EventIdString(GENERIC_EVENT.to_string());

        Self::from_body(
            event,
            body,
            sd,
            user_id,
            username,
            elections_ids,
            area_id,
            None,
        )
    }

    /// The `BallotBoxSealed` entry of a sealed ballot box (VOTE-FREEZE). Every
    /// field comes from the built manifest, and the head's timestamp is its
    /// seal time, so the statement and the manifest cannot disagree. The
    /// row's election_id and area_id are set.
    pub fn ballot_box_sealed_message(
        manifest: &BallotBoxSealManifest,
        seal_hash: Hash,
        election_name: &str,
        area_name: &str,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::BallotBoxSealed(
            ElectionIdString(Some(manifest.election_id.clone())),
            AreaIdString(manifest.area_id.clone()),
            SealHash::new(seal_hash),
            manifest.ballots_in_box(),
            manifest.ballots_counted(),
            manifest.close_request_id.clone(),
        );
        let mut head =
            StatementHead::from_body(EventIdString(manifest.election_event_id.clone()), &body);
        head.timestamp = manifest.sealed_at;
        head.description = ballot_box_sealed_description(
            election_name,
            area_name,
            manifest.ballots_counted(),
            manifest.ballots_in_box(),
        );
        Self::sign_ballot_box(head, body, sd, &manifest.election_id, &manifest.area_id)
    }

    /// The `BallotDatabaseSealed` entry of an election event whose ballot
    /// boxes are all sealed (VOTE-FREEZE). Every field comes from the built
    /// manifest, and the head's timestamp is its seal time. The row has no
    /// election and no area.
    pub fn ballot_database_sealed_message(
        manifest: &BallotDatabaseSealManifest,
        database_hash: Hash,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::BallotDatabaseSealed(
            SealHash::new(database_hash),
            manifest.boxes.len() as u64,
            manifest.ballots_in_database,
            manifest.ballots_counted(),
        );
        let mut head =
            StatementHead::from_body(EventIdString(manifest.election_event_id.clone()), &body);
        head.timestamp = manifest.sealed_at;
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            None,
            None,
            None,
            None,
            None,
        )
    }

    /// A cast ballot's new status, signed by the system. The record names the
    /// ballot's voter and Ballot ID, as its cast-vote record does, so that readers
    /// find a ballot's records together.
    #[allow(clippy::too_many_arguments)]
    pub fn ballot_status_changed_message(
        event: EventIdString,
        election_id: &str,
        area_id: &str,
        voter_id: &str,
        ballot_id: &str,
        status: BallotStatusChange,
        reason: String,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::BallotStatusChanged(
            ElectionIdString(Some(election_id.to_string())),
            AreaIdString(area_id.to_string()),
            ballot_id.to_string(),
            status,
            reason,
        );
        let head = StatementHead::from_body(event, &body);
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            Some(voter_id.to_string()),
            None,
            Some(election_id.to_string()),
            Some(area_id.to_string()),
            Some(ballot_id.to_string()),
        )
    }

    /// The ERROR entry of a ballot box that could not be sealed; the box
    /// stays locked (VOTE-FREEZE).
    pub fn ballot_box_seal_failed_message(
        event: EventIdString,
        election_id: &str,
        area_id: &str,
        election_name: &str,
        area_name: &str,
        reason: String,
        sd: &SigningData,
    ) -> Result<Self> {
        let description = ballot_box_seal_failed_description(election_name, area_name, &reason);
        let body = StatementBody::BallotBoxSealFailed(
            ElectionIdString(Some(election_id.to_string())),
            AreaIdString(area_id.to_string()),
            reason,
        );
        let mut head = StatementHead::from_body(event, &body);
        head.description = description;
        Self::sign_ballot_box(head, body, sd, election_id, area_id)
    }

    /// The tally checked a ballot box against its seal (VOTE-FREEZE).
    pub fn tally_ballot_box_verified_message(
        event: EventIdString,
        election_id: &str,
        area_id: &str,
        election_name: &str,
        area_name: &str,
        seal_hash: Hash,
        counted: u64,
        tally_session_id: String,
        sd: &SigningData,
    ) -> Result<Self> {
        let body = StatementBody::TallyBallotBoxVerified(
            ElectionIdString(Some(election_id.to_string())),
            AreaIdString(area_id.to_string()),
            SealHash::new(seal_hash),
            counted,
            tally_session_id,
        );
        let mut head = StatementHead::from_body(event, &body);
        head.description = tally_ballot_box_verified_description(election_name, area_name, counted);
        Self::sign_ballot_box(head, body, sd, election_id, area_id)
    }

    /// The ERROR entry of a ballot box that does not match its seal
    /// (VOTE-FREEZE); `what_differs` says how, e.g. `SealDiff::describe`.
    pub fn tally_ballot_box_rejected_message(
        event: EventIdString,
        election_id: &str,
        area_id: &str,
        election_name: &str,
        area_name: &str,
        what_differs: String,
        tally_session_id: String,
        sd: &SigningData,
    ) -> Result<Self> {
        let description =
            tally_ballot_box_rejected_description(election_name, area_name, &what_differs);
        let body = StatementBody::TallyBallotBoxRejected(
            ElectionIdString(Some(election_id.to_string())),
            AreaIdString(area_id.to_string()),
            what_differs,
            tally_session_id,
        );
        let mut head = StatementHead::from_body(event, &body);
        head.description = description;
        Self::sign_ballot_box(head, body, sd, election_id, area_id)
    }

    /// The key the election event's cast votes are sealed to, signed by the
    /// event's system key.
    pub fn cast_vote_seal_key_published_message(
        pin: crate::cast_vote_seal::CastVoteSealKeyPin,
        sd: &SigningData,
    ) -> Result<Self> {
        let event = EventIdString(pin.election_event_id.clone());
        Self::from_body(
            event,
            StatementBody::CastVoteSealKeyPublished(pin),
            sd,
            None,
            None,
            None,
            None,
            None,
        )
    }

    fn sign_ballot_box(
        head: StatementHead,
        body: StatementBody,
        sd: &SigningData,
        election_id: &str,
        area_id: &str,
    ) -> Result<Self> {
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            None,
            None,
            Some(election_id.to_string()),
            Some(area_id.to_string()),
            None,
        )
    }

    /// One entry of a tenant's log. It belongs to no election event, so its
    /// head names `GENERIC_EVENT`. `timestamp` is when the activity happened,
    /// not when the entry is posted.
    pub fn tenant_activity_message(
        entry: TenantActivityEntry,
        timestamp: Timestamp,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::TenantActivity(entry);
        let head = StatementHead {
            timestamp,
            ..StatementHead::from_body(EventIdString(GENERIC_EVENT.to_string()), &body)
        };
        Message::sign(
            Statement::new(head, body),
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            None,
            None,
            None,
        )
    }

    fn from_body(
        event: EventIdString,
        body: StatementBody,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
        ballot_id: Option<String>,
    ) -> Result<Self> {
        let head = StatementHead::from_body(event, &body);
        let statement = Statement::new(head, body);

        Message::sign(
            statement,
            None,
            sd.sender.as_ref(),
            &sd.sender_name,
            sd.system.as_ref(),
            user_id,
            username,
            election_id,
            area_id,
            ballot_id,
        )
    }

    pub fn sign(
        statement: Statement,
        artifact: Option<Vec<u8>>,
        sender: &dyn MessageSigner,
        sender_name: &str,
        system: &dyn MessageSigner,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
        ballot_id: Option<String>,
    ) -> Result<Message> {
        let bytes = statement.record_serialize()?;
        let sender_signature: Signature =
            crate::signature::sign(sender, crate::signature::Domain::Statement, &bytes)?;
        // The same signer object in both roles (a system-authored message)
        // signs once: one key signing the same bytes gives a valid signature
        // for both, and a remote signer would make a second round trip.
        // `ptr::eq` compares the vtable too, so two different signer types
        // that happen to share an address are never taken as one.
        #[allow(ambiguous_wide_pointer_comparisons)]
        let same_signer = std::ptr::eq(sender, system);
        let system_signature: Signature = if same_signer {
            sender_signature.clone()
        } else {
            crate::signature::sign(system, crate::signature::Domain::Statement, &bytes)?
        };
        let sender_pk = sender.public_key()?;
        let sender = Sender::new(sender_name.to_string(), sender_pk);

        Ok(Message {
            signature_version: crate::signature::SIGNATURE_VERSION,
            sender,
            sender_signature,
            system_signature,
            statement,
            artifact,
            user_id,
            username,
            election_id,
            area_id,
            ballot_id,
        })
    }

    /// Refuses a message whose signatures are of another scheme than this
    /// build's.
    pub fn check_signature_version(&self) -> Result<()> {
        if self.signature_version != crate::signature::SIGNATURE_VERSION {
            return Err(anyhow::anyhow!(
                "the message's signatures are of scheme v{}, not v{} (refused)",
                self.signature_version,
                crate::signature::SIGNATURE_VERSION
            ));
        }
        Ok(())
    }

    pub fn verify(&self, system_pk: &VerificationKey) -> Result<()> {
        use crate::signature::{verify, Domain};
        self.check_signature_version()?;
        let bytes = self.statement.record_serialize()?;
        verify(
            &self.sender.pk,
            &self.sender_signature,
            Domain::Statement,
            &bytes,
        )?;
        verify(system_pk, &self.system_signature, Domain::Statement, &bytes)?;

        Ok(())
    }
}

impl TryFrom<&Message> for ElectoralLogMessage {
    type Error = anyhow::Error;

    fn try_from(message: &Message) -> Result<ElectoralLogMessage> {
        let version = match &message.statement.body {
            StatementBody::BallotReceived(_)
            | StatementBody::PrivacyCastVote(_)
            | StatementBody::PseudonymResolved(_)
            | StatementBody::ForensicRead(_)
            | StatementBody::PrivateBallotEvent(_) => "3".into(),
            StatementBody::CastVoteWithChannel(_, _, _, _, _, _) => {
                crate::get_cast_vote_channel_schema_version()
            }
            _ => crate::get_schema_version(),
        };

        Ok(ElectoralLogMessage {
            id: 0,
            created: crate::timestamp() as i64,
            statement_timestamp: message.statement.head.timestamp as i64,
            statement_kind: message.statement.head.kind.to_string(),
            message: message.record_serialize()?,
            sender_pk: message.sender.pk.to_b64_string()?,
            version,
            user_id: message.user_id.clone(),
            username: message.username.clone(),
            election_id: message.election_id.clone(),
            area_id: message.area_id.clone(),
            ballot_id: message.ballot_id.clone(),
            ballot: None,
        })
    }
}

#[derive(BorshSerialize, BorshDeserialize, Deserialize, Serialize, Clone, std::fmt::Debug)]
pub struct Sender {
    pub name: String,
    pub pk: VerificationKey,
}
impl Sender {
    pub fn new(name: String, pk: VerificationKey) -> Sender {
        Sender { name, pk }
    }
}

pub struct SigningData {
    sender: SharedSigner,
    sender_name: String,
    system: SharedSigner,
}
impl SigningData {
    /// A message whose sender already signed `statement`, attested now with
    /// this system signer ([`Message::with_sender_signature`]).
    #[allow(clippy::too_many_arguments)]
    pub fn attest(
        &self,
        statement: Statement,
        sender_name: &str,
        sender_pk: VerificationKey,
        sender_signature: Signature,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Message> {
        Message::with_sender_signature(
            statement,
            sender_name,
            sender_pk,
            sender_signature,
            self.system.as_ref(),
            user_id,
            username,
            None,
            None,
            None,
        )
    }
    pub fn system_public_key(&self) -> Result<VerificationKey> {
        self.system.public_key()
    }
    /// Signs `canonical` with the event system key under `domain`
    /// ([`crate::signature`]): never raw bytes.
    pub fn system_sign(
        &self,
        domain: crate::signature::Domain,
        canonical: &[u8],
    ) -> Result<Signature> {
        crate::signature::sign(self.system.as_ref(), domain, canonical)
    }
    pub fn new(sender_sk: SigningKey, sender_name: &str, system_sk: SigningKey) -> SigningData {
        Self::with_signers(software(sender_sk), sender_name, software(system_sk))
    }
    /// With signers whose keys may be held elsewhere (see [`MessageSigner`]).
    pub fn with_signers(
        sender: SharedSigner,
        sender_name: &str,
        system: SharedSigner,
    ) -> SigningData {
        SigningData {
            sender,
            sender_name: sender_name.to_string(),
            system,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/support/message_tests.rs"]
mod tests;

#[cfg(test)]
mod attest_tests {
    use super::*;

    fn certificate(sd: &SigningData) -> (Statement, Message) {
        let statement = crate::with_timestamp(1_800_000_000, || {
            Message::certificate_auth_event_statement(
                EventIdString("event".into()),
                CertificateAuthEventAction::Import,
                vec!["CN=one".into()],
            )
        });
        let direct = crate::with_timestamp(1_800_000_000, || {
            Message::certificate_auth_event_message(
                EventIdString("event".into()),
                CertificateAuthEventAction::Import,
                vec!["CN=one".into()],
                sd,
                Some("admin-id".into()),
                Some("admin".into()),
            )
        })
        .unwrap();
        (statement, direct)
    }

    #[test]
    fn an_admin_signature_made_earlier_is_attested_into_the_same_message() {
        let admin = SigningKey::generate().unwrap();
        let system = SigningKey::generate().unwrap();
        let sd = SigningData::new(admin.clone(), "", system.clone());
        let (statement, direct) = certificate(&sd);
        let admin_signature = crate::signature::sign(
            &admin,
            crate::signature::Domain::Statement,
            &statement.record_serialize().unwrap(),
        )
        .unwrap();
        let attested = sd
            .attest(
                statement,
                "",
                VerificationKey::from_sk(&admin).unwrap(),
                admin_signature,
                Some("admin-id".into()),
                Some("admin".into()),
            )
            .unwrap();
        attested
            .verify(&VerificationKey::from_sk(&system).unwrap())
            .unwrap();
        assert_eq!(attested.sender_signature, direct.sender_signature);
        assert_eq!(attested.sender.pk, direct.sender.pk);
        assert_eq!(
            attested.statement.record_serialize().unwrap(),
            direct.statement.record_serialize().unwrap()
        );
    }

    #[test]
    fn a_signature_that_does_not_verify_is_never_attested() {
        let admin = SigningKey::generate().unwrap();
        let other = SigningKey::generate().unwrap();
        let system = SigningKey::generate().unwrap();
        let sd = SigningData::new(admin.clone(), "", system.clone());
        let (statement, _) = certificate(&sd);
        let signature = crate::signature::sign(
            &admin,
            crate::signature::Domain::Statement,
            &statement.record_serialize().unwrap(),
        )
        .unwrap();
        let (statement, _) = certificate(&sd);
        // Another key named as the sender.
        assert!(sd
            .attest(
                statement,
                "",
                VerificationKey::from_sk(&other).unwrap(),
                signature.clone(),
                None,
                None,
            )
            .is_err());
        // A tampered statement (another subject).
        let tampered = crate::with_timestamp(1_800_000_000, || {
            Message::certificate_auth_event_statement(
                EventIdString("event".into()),
                CertificateAuthEventAction::Import,
                vec!["CN=two".into()],
            )
        });
        assert!(sd
            .attest(
                tampered,
                "",
                VerificationKey::from_sk(&admin).unwrap(),
                signature,
                None,
                None,
            )
            .is_err());
    }
}
