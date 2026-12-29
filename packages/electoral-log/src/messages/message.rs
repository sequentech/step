// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::ElectoralLogMessage;
use anyhow::{bail, ensure, Context, Result};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};

use strand::hash::{hash_to_array, Hash, HashWrapper, STRAND_HASH_LENGTH_BYTES};
use strand::serialization::{StrandDeserialize, StrandSerialize};
use strand::signature::StrandSignature;
use strand::signature::StrandSignaturePk;
use strand::signature::StrandSignatureSk;
use strand::util::StrandError;
use tracing::instrument;

use crate::messages::statement::Statement;
use crate::messages::statement::StatementBody;
use crate::messages::statement::StatementHead;

use super::newtypes::*;
use crate::messages::newtypes::{
    CertificateAuthEventAction, CertificateSubjectDnsString, EventIdString,
};
use std::fmt;

/// We use this when the statement is not related to any election event
/// For the moment the only case is admin_public_key_message, which is
/// a cross-event statement
pub const GENERIC_EVENT: &'static str = "Generic Event";

/// The optional fields are skipped when serializing because the JSON of a
/// message is what the Logs tab, the CSV and the PDF export show: an entry that
/// does not apply to an election, an area or a ballot reads better without the
/// null placeholders. Borsh, which is what is signed and stored, is unaffected.
#[derive(BorshSerialize, BorshDeserialize, Serialize, Deserialize, std::fmt::Debug)]
pub struct Message {
    pub sender: Sender,
    pub sender_signature: StrandSignature,
    pub system_signature: StrandSignature,
    pub statement: Statement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub election_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
        area_id: Option<String>,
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
            area_id,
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
            &sd.sender_sk,
            &sd.sender_name,
            &sd.system_sk,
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
            .take(STRAND_HASH_LENGTH_BYTES / 2)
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

    pub fn election_published_message(
        event: EventIdString,
        election: ElectionIdString,
        ballot_pub_id: BallotPublicationIdString,
        sd: &SigningData,
        user_id: Option<String>,
        username: Option<String>,
    ) -> Result<Self> {
        let body = StatementBody::ElectionPublish(election.clone(), ballot_pub_id);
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
            &sd.sender_sk,
            &sd.sender_name,
            &sd.system_sk,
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
        sender_sk: &StrandSignatureSk,
        sender_name: &str,
        system_sk: &StrandSignatureSk,
        user_id: Option<String>,
        username: Option<String>,
        election_id: Option<String>,
        area_id: Option<String>,
        ballot_id: Option<String>,
    ) -> Result<Message> {
        let bytes = statement.strand_serialize()?;
        let sender_signature: StrandSignature = sender_sk.sign(&bytes)?;
        let system_signature: StrandSignature = system_sk.sign(&bytes)?;
        let sender_pk = StrandSignaturePk::from_sk(&sender_sk)?;
        let sender = Sender::new(sender_name.to_string(), sender_pk);

        Ok(Message {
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

    pub fn verify(&self, system_pk: &StrandSignaturePk) -> Result<()> {
        let bytes = self.statement.strand_serialize()?;
        self.sender.pk.verify(&self.sender_signature, &bytes)?;
        system_pk.verify(&self.system_signature, &bytes)?;

        Ok(())
    }
}

impl TryFrom<&Message> for ElectoralLogMessage {
    type Error = anyhow::Error;

    fn try_from(message: &Message) -> Result<ElectoralLogMessage> {
        let version = match &message.statement.body {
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
            message: message.strand_serialize()?,
            sender_pk: message.sender.pk.to_der_b64_string()?,
            version,
            user_id: message.user_id.clone(),
            username: message.username.clone(),
            election_id: message.election_id.clone(),
            area_id: message.area_id.clone(),
            ballot_id: message.ballot_id.clone(),
        })
    }
}

/// The pseudonym a voter's cast votes and public key are recorded under.
pub fn hash_voter_id(voter_id: &str) -> Result<Hash, StrandError> {
    let bytes = voter_id.to_string().strand_serialize()?;
    hash_to_array(&bytes)
}

/// The admin a queued message claims as its sender, with the public key the
/// vault holds for them.
#[derive(Clone, Copy, Debug)]
pub struct AdminSender<'a> {
    pub user_id: &'a str,
    pub pk: &'a StrandSignaturePk,
}

/// The voter a `KeycloakUserEvent` signed by an admin names in its details.
#[derive(Deserialize)]
struct SignedVoterDetails {
    voter: ExternalApiSubject,
}

impl Message {
    /// Makes the unsigned metadata of a verified queued message agree with its
    /// signed statement and its sender. `Message::verify` only covers the
    /// statement, so what the statement holds overwrites the metadata, and
    /// what can be checked against it is rejected when it disagrees. The match
    /// has no catch-all: a new kind of statement is queued only once it is
    /// decided here what its metadata can be checked against.
    ///
    /// `admin_id` is the admin whose key signed the message, `None` when the
    /// system key did.
    ///
    /// Some metadata has no signed source and is kept as queued, unverified:
    /// a `username` the statement does not hold, a voter's `area_id`, the
    /// recipient of a communication, the election of a keys-ceremony or
    /// key-insertion entry, and the admin the system names when it closes a
    /// tally, runs a reconciliation or fails to publish. The `user_id` of a
    /// voter or an admin is bound, so a forged username or area shows up
    /// against their account.
    fn bind_metadata_to_statement(&mut self, admin_id: Option<&str>) -> Result<()> {
        self.ballot_id = None;
        self.artifact = None;
        // Unsigned too: only a cast vote has a sender name, its voter's.
        self.sender.name = String::new();
        match &self.statement.body {
            StatementBody::CastVote(election, pseudonym, vote_h, _, _)
            | StatementBody::CastVoteWithChannel(election, pseudonym, vote_h, _, _, _) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = election.0.clone();
                self.ballot_id = Some(
                    vote_h
                        .0
                        .clone()
                        .into_inner()
                        .iter()
                        .take(STRAND_HASH_LENGTH_BYTES / 2)
                        .map(|b| format!("{:02x}", b))
                        .collect(),
                );
                self.ensure_user_has_pseudonym(pseudonym)?;
                self.sender.name = self.user_id.clone().unwrap_or_default();
            }
            StatementBody::CastVoteError(election, pseudonym, _, _, _) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = election.0.clone();
                self.ensure_user_has_pseudonym(pseudonym)?;
            }
            StatementBody::VoterPublicKey(_, _, pseudonym, _) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = None;
                self.username = None;
                self.ensure_user_has_pseudonym(pseudonym)?;
            }
            StatementBody::ExternalApiRequest(_, subject, _, _, _) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = None;
                self.user_id = subject.user_id.clone();
                self.username = subject.username.clone();
            }
            // An admin changes the voting period, or the system does on schedule.
            StatementBody::ElectionVotingPeriodOpen(election, _)
            | StatementBody::ElectionVotingPeriodPause(election, _)
            | StatementBody::ElectionVotingPeriodClose(election, _) => {
                self.election_id = election.0.clone();
                self.bind_actor(admin_id);
            }
            StatementBody::ElectionEventVotingPeriodOpen(_, _, _)
            | StatementBody::ElectionEventVotingPeriodPause(_, _)
            | StatementBody::ElectionEventVotingPeriodClose(_, _, _) => {
                self.election_id = None;
                self.bind_actor(admin_id);
            }
            StatementBody::ElectionPublish(election, _)
            | StatementBody::TallyOpen(election)
            | StatementBody::TallyTieResolved(election, _, _)
            | StatementBody::TallyTieResolutionUpdated(election, _, _) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                self.election_id = election.0.clone();
                self.bind_actor(admin_id);
            }
            StatementBody::ResultsPublicationAction(details) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                self.election_id = details.route_election_id.0.clone();
                self.bind_actor(admin_id);
            }
            StatementBody::PhoneBlacklistUpdated(_, _) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                self.election_id = None;
                self.bind_actor(admin_id);
            }
            StatementBody::KeyGeneration
            | StatementBody::KeyInsertionStart
            | StatementBody::KeyInsertionCeremony(_) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                self.bind_actor(admin_id);
            }
            StatementBody::TallyClose(election)
            | StatementBody::TallyResumedWithResolution(election, _)
            | StatementBody::TallyPausedPendingResolution(election, _) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = election.0.clone();
                self.area_id = None;
            }
            StatementBody::ExternalReconciliation(_, _, _, _, _, _)
            | StatementBody::BallotPublicationFailure(_) => {
                self.ensure_sent_by_the_system(admin_id)?;
                self.election_id = None;
                self.area_id = None;
            }
            StatementBody::SendCommunications(_) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                self.election_id = None;
            }
            StatementBody::KeycloakUserEvent(details, _) => {
                self.ensure_sent_by_an_admin(admin_id)?;
                let details: SignedVoterDetails = serde_json::from_str(&details.0)
                    .context("The signed details of the user event name no voter")?;
                self.election_id = None;
                self.area_id = None;
                self.user_id = details.voter.user_id;
                self.username = details.voter.username;
            }
            StatementBody::SendTemplate
            | StatementBody::AdminPublicKey(_, _, _)
            | StatementBody::CertificateAuthEvent(_, _) => bail!(
                "{} statements are not queued by internal producers",
                self.statement.head.kind
            ),
        }
        Ok(())
    }

    /// Binds an entry about an action to the admin who signed it, or to nobody
    /// when the system acted on its own.
    fn bind_actor(&mut self, admin_id: Option<&str>) {
        self.area_id = None;
        self.user_id = admin_id.map(str::to_string);
        if admin_id.is_none() {
            self.username = None;
        }
    }

    fn ensure_sent_by_the_system(&self, admin_id: Option<&str>) -> Result<()> {
        ensure!(
            admin_id.is_none(),
            "{} statements are only sent by the system key",
            self.statement.head.kind
        );
        Ok(())
    }

    fn ensure_sent_by_an_admin(&self, admin_id: Option<&str>) -> Result<()> {
        ensure!(
            admin_id.is_some(),
            "{} statements are only sent by an admin's key",
            self.statement.head.kind
        );
        Ok(())
    }

    fn ensure_user_has_pseudonym(&self, pseudonym: &PseudonymHash) -> Result<()> {
        let Some(user_id) = &self.user_id else {
            bail!("The message names no voter for its statement");
        };
        ensure!(
            &PseudonymHash(HashWrapper::new(hash_voter_id(user_id)?)) == pseudonym,
            "The user of the message is not the voter of its statement"
        );
        Ok(())
    }
}

impl ElectoralLogMessage {
    /// Returns the row of the signed message this row carries, once its system
    /// signature verifies with `system_pk`, its sender signature verifies with
    /// the key of its sender (`admin`'s, or the system key without one) and
    /// its statement belongs to `election_event_id`. The columns are derived
    /// from the message after its unsigned metadata is bound to the statement
    /// (see `Message::bind_metadata_to_statement`).
    pub fn rebuild_verified(
        &self,
        system_pk: &StrandSignaturePk,
        admin: Option<AdminSender<'_>>,
        election_event_id: &str,
    ) -> Result<ElectoralLogMessage> {
        let mut message = Message::strand_deserialize(&self.message)?;
        message.verify(system_pk)?;
        let sender_pk = message.sender.pk.to_der_b64_string()?;
        match admin {
            Some(admin) => ensure!(
                sender_pk == admin.pk.to_der_b64_string()?,
                "Message was not sent by the key of admin '{}'",
                admin.user_id
            ),
            None => ensure!(
                sender_pk == system_pk.to_der_b64_string()?,
                "Message was not sent by the system key"
            ),
        }
        ensure!(
            message.statement.head.event.0 == election_event_id,
            "Message for election event '{}' is not for election event '{}'",
            message.statement.head.event.0,
            election_event_id
        );
        message.bind_metadata_to_statement(admin.map(|admin| admin.user_id))?;
        ElectoralLogMessage::try_from(&message)
    }
}

#[derive(BorshSerialize, BorshDeserialize, Deserialize, Serialize, Clone, std::fmt::Debug)]
pub struct Sender {
    pub name: String,
    pub pk: StrandSignaturePk,
}
impl Sender {
    pub fn new(name: String, pk: StrandSignaturePk) -> Sender {
        Sender { name, pk }
    }
}

pub struct SigningData {
    sender_sk: StrandSignatureSk,
    sender_name: String,
    system_sk: StrandSignatureSk,
}
impl SigningData {
    pub fn new(
        sender_sk: StrandSignatureSk,
        sender_name: &str,
        system_sk: StrandSignatureSk,
    ) -> SigningData {
        SigningData {
            sender_sk,
            sender_name: sender_name.to_string(),
            system_sk,
        }
    }

    /// What signs the system's own messages where this signs an admin's.
    pub fn for_the_system(&self) -> SigningData {
        SigningData::new(self.system_sk.clone(), "", self.system_sk.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::statement::StatementType;

    #[test]
    fn publication_failures_are_signed_errors_with_task_and_publication_context() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk);
        for stage in [
            BallotPublicationStage::Generate,
            BallotPublicationStage::Publish,
        ] {
            let mut message = Message::ballot_publication_failure_message(
                EventIdString("event-id".to_string()),
                BallotPublicationFailure {
                    publication_id: BallotPublicationIdString("publication-id".to_string()),
                    task_id: "task-id".to_string(),
                    stage,
                    error: ErrorMessageString("Publication failure reason".to_string()),
                },
                &signing_data,
                Some("Admin".to_string()),
            )?;
            message.verify(&system_pk)?;
            assert_eq!(message.statement.head.log_type.to_string(), "ERROR");
            assert_eq!(
                message.statement.head.kind.to_string(),
                "BallotPublicationFailure"
            );
            assert_eq!(message.username.as_deref(), Some("Admin"));
            assert!(message.statement.head.description.contains("task-id"));
            assert!(message
                .statement
                .head
                .description
                .contains("publication-id"));
            assert!(message
                .statement
                .head
                .description
                .contains("Publication failure reason"));
            let encoded = borsh::to_vec(&message)?;
            let decoded: Message = borsh::from_slice(&encoded)?;
            decoded.verify(&system_pk)?;
            let row: ElectoralLogMessage = (&message).try_into()?;
            let persisted: Message = borsh::from_slice(&row.message)?;
            persisted.verify(&system_pk)?;
            assert!(persisted
                .statement
                .head
                .description
                .contains("Publication failure reason"));
            if let StatementBody::BallotPublicationFailure(details) = &mut message.statement.body {
                details.error.0 = "Changed error".to_string();
            }
            assert!(message.verify(&system_pk).is_err());
        }
        Ok(())
    }

    #[test]
    fn results_publication_message_keeps_actor_and_action_details() -> Result<()> {
        let signing_data = SigningData::new(
            StrandSignatureSk::r#gen()?,
            "admin",
            StrandSignatureSk::r#gen()?,
        );
        let details = ResultsPublicationDetails {
            publication_id: ResultsPublicationIdString("publication-id".to_string()),
            action: ResultsPublicationAction::Revoke,
            route_scope: ResultsPublicationRouteScopeString("event".to_string()),
            route_election_id: ElectionIdString(None),
            access: ResultsPublicationAccessString("public".to_string()),
            visibility_scope: ResultsPublicationVisibilityScopeString("full_event".to_string()),
            contest_ids: vec![ContestIdString("contest-id".to_string())],
        };

        let message = Message::results_publication_action_message(
            EventIdString("event-id".to_string()),
            details,
            &signing_data,
            Some("user-id".to_string()),
            Some("username".to_string()),
        )?;

        assert_eq!(message.user_id.as_deref(), Some("user-id"));
        assert_eq!(message.username.as_deref(), Some("username"));
        assert!(matches!(
            message.statement.body,
            StatementBody::ResultsPublicationAction(ResultsPublicationDetails {
                action: ResultsPublicationAction::Revoke,
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn external_api_request_message_carries_the_voter_area() -> Result<()> {
        let signing_data = SigningData::new(
            StrandSignatureSk::r#gen()?,
            "windmill",
            StrandSignatureSk::r#gen()?,
        );
        let message = Message::external_api_request_message(
            EventIdString("event-id".to_string()),
            ElectionIdString(None),
            &signing_data,
            Some("voter-id".to_string()),
            Some("voter-name".to_string()),
            ExtApiRequestDirection::Inbound,
            ExtApiName::Datafix,
            "voter_id=voter-name; ReplacePin Succeeded (temporary=false)".to_string(),
            Some("area-id".to_string()),
        )?;

        assert_eq!(message.area_id.as_deref(), Some("area-id"));
        assert_eq!(message.election_id, None);
        let row: ElectoralLogMessage = (&message).try_into()?;
        assert_eq!(row.area_id.as_deref(), Some("area-id"));
        assert_eq!(
            message.statement.head.description,
            "Inbound request ReplacePin Succeeded."
        );
        Ok(())
    }

    #[test]
    fn message_json_omits_the_fields_the_entry_has_no_value_for() -> Result<()> {
        let signing_data = SigningData::new(
            StrandSignatureSk::r#gen()?,
            "windmill",
            StrandSignatureSk::r#gen()?,
        );
        let message = Message::external_api_request_message(
            EventIdString("event-id".to_string()),
            ElectionIdString(None),
            &signing_data,
            None, /* voter_id: the voter does not exist yet */
            Some("voter-name".to_string()),
            ExtApiRequestDirection::Inbound,
            ExtApiName::Datafix,
            "voter_id=voter-name; AddVoter Failed: Area not found for W-1 (error_code=area-not-found)"
                .to_string(),
            None, /* area_id */
        )?;

        let json: serde_json::Value = serde_json::from_str(&message.to_string())?;
        let object = json.as_object().expect("the message is a JSON object");
        for field in ["artifact", "user_id", "election_id", "area_id", "ballot_id"] {
            assert!(!object.contains_key(field), "{field} should not be written");
        }
        assert_eq!(object["username"], "voter-name");

        let subject = &json["statement"]["body"]["ExternalApiRequest"][1];
        assert!(!subject
            .as_object()
            .expect("the subject is a JSON object")
            .contains_key("user_id"));
        assert_eq!(subject["username"], "voter-name");
        Ok(())
    }

    #[test]
    fn only_channel_aware_cast_votes_use_schema_version_two() -> Result<()> {
        let signing_data = SigningData::new(
            StrandSignatureSk::r#gen()?,
            "windmill",
            StrandSignatureSk::r#gen()?,
        );
        let legacy = Message::cast_vote_message(
            EventIdString("event-id".to_string()),
            ElectionIdString(Some("election-id".to_string())),
            PseudonymHash::new([1; 64]),
            CastVoteHash::new([2; 64]),
            &signing_data,
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            Some("voter-id".to_string()),
            None,
            "area-id".to_string(),
        )?;
        let with_channel = Message::cast_vote_with_channel_message(
            EventIdString("event-id".to_string()),
            ElectionIdString(Some("election-id".to_string())),
            PseudonymHash::new([1; 64]),
            CastVoteHash::new([2; 64]),
            &signing_data,
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            VotingChannelString("TELEPHONE".to_string()),
            Some("voter-id".to_string()),
            None,
            "area-id".to_string(),
        )?;

        let legacy_row: ElectoralLogMessage = (&legacy).try_into()?;
        let with_channel_row: ElectoralLogMessage = (&with_channel).try_into()?;
        assert_eq!(legacy_row.version, "1");
        assert_eq!(with_channel_row.version, "2");
        assert_eq!(
            with_channel.statement.head.description,
            "Inserted cast vote. Voting channel: TELEPHONE."
        );
        Ok(())
    }

    const EVENT_ID: &str = "event-id";

    fn pseudonym(voter_id: &str) -> Result<PseudonymHash> {
        Ok(PseudonymHash(HashWrapper::new(hash_voter_id(voter_id)?)))
    }

    fn signed_cast_vote(event_id: &str, system_sk: &StrandSignatureSk) -> Result<Message> {
        let signing_data = SigningData::new(system_sk.clone(), "voter-id", system_sk.clone());
        Message::cast_vote_with_channel_message(
            EventIdString(event_id.to_string()),
            ElectionIdString(Some("election-id".to_string())),
            pseudonym("voter-id")?,
            CastVoteHash::new([2; 64]),
            &signing_data,
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            VotingChannelString("ONLINE".to_string()),
            Some("voter-id".to_string()),
            Some("voter".to_string()),
            "area-id".to_string(),
        )
    }

    fn signed_cast_vote_row(
        event_id: &str,
        system_sk: &StrandSignatureSk,
    ) -> Result<ElectoralLogMessage> {
        (&signed_cast_vote(event_id, system_sk)?).try_into()
    }

    /// The row a publisher queues after editing the unsigned metadata of the
    /// embedded message, with both signatures left as they were.
    fn row_with_edited_message(
        mut message: Message,
        edit: impl FnOnce(&mut Message),
    ) -> Result<ElectoralLogMessage> {
        edit(&mut message);
        let row: ElectoralLogMessage = (&message).try_into()?;
        Ok(row)
    }

    fn same_columns_except_created(left: &ElectoralLogMessage, right: &ElectoralLogMessage) {
        assert_eq!(
            &ElectoralLogMessage {
                created: right.created,
                ..left.clone()
            },
            right
        );
    }

    #[test]
    fn rebuild_verified_keeps_a_row_signed_with_the_event_key() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let message = signed_cast_vote(EVENT_ID, &system_sk)?;
        let row: ElectoralLogMessage = (&message).try_into()?;

        let rebuilt = row.rebuild_verified(&system_pk, None, EVENT_ID)?;

        same_columns_except_created(&rebuilt, &ElectoralLogMessage::try_from(&message)?);
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_row_signed_with_another_system_key() -> Result<()> {
        let row = signed_cast_vote_row(EVENT_ID, &StrandSignatureSk::r#gen()?)?;
        let event_pk = StrandSignaturePk::from_sk(&StrandSignatureSk::r#gen()?)?;

        assert!(row.rebuild_verified(&event_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_row_for_another_election_event() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let row = signed_cast_vote_row("other-event-id", &system_sk)?;

        assert!(row.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_row_without_a_signed_message() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let row = ElectoralLogMessage {
            message: b"xx".to_vec(),
            ..signed_cast_vote_row(EVENT_ID, &system_sk)?
        };

        assert!(row.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_ignores_the_outer_columns() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let message = signed_cast_vote(EVENT_ID, &system_sk)?;
        let row: ElectoralLogMessage = (&message).try_into()?;
        let edited = ElectoralLogMessage {
            sender_pk: "sender-pk".to_string(),
            statement_timestamp: 0,
            statement_kind: StatementType::ElectionVotingPeriodClose.to_string(),
            version: crate::get_schema_version(),
            user_id: Some("other-voter-id".to_string()),
            username: Some("other-voter".to_string()),
            election_id: Some("other-election-id".to_string()),
            area_id: Some("other-area-id".to_string()),
            ballot_id: Some("ff".repeat(STRAND_HASH_LENGTH_BYTES / 2)),
            ..row.clone()
        };

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        same_columns_except_created(&rebuilt, &ElectoralLogMessage::try_from(&message)?);
        Ok(())
    }

    #[test]
    fn rebuild_verified_keeps_the_queued_username_and_area_of_a_cast_vote() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let edited = row_with_edited_message(signed_cast_vote(EVENT_ID, &system_sk)?, |m| {
            m.username = Some("other-voter".to_string());
            m.area_id = Some("other-area-id".to_string());
        })?;

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        assert_eq!(rebuilt.user_id.as_deref(), Some("voter-id"));
        assert_eq!(rebuilt.username.as_deref(), Some("other-voter"));
        assert_eq!(rebuilt.area_id.as_deref(), Some("other-area-id"));
        let message = Message::strand_deserialize(&rebuilt.message)?;
        assert_eq!(message.username.as_deref(), Some("other-voter"));
        assert_eq!(message.area_id.as_deref(), Some("other-area-id"));
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_statement_internal_producers_do_not_queue() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let message = Message::certificate_auth_event_message(
            EventIdString(EVENT_ID.to_string()),
            CertificateAuthEventAction::Import,
            vec!["CN=ca".to_string()],
            &keys.signing_data(),
            Some("admin-id".to_string()),
            Some("admin".to_string()),
        )?;
        let row: ElectoralLogMessage = (&message).try_into()?;

        assert!(row
            .rebuild_verified(&keys.system_pk, Some(keys.sender("admin-id")), EVENT_ID)
            .is_err());
        Ok(())
    }

    /// The keys that sign an admin's entries: the admin's and the system's.
    struct AdminKeys {
        admin_sk: StrandSignatureSk,
        admin_pk: StrandSignaturePk,
        system_sk: StrandSignatureSk,
        system_pk: StrandSignaturePk,
    }

    impl AdminKeys {
        fn generate() -> Result<Self> {
            let admin_sk = StrandSignatureSk::r#gen()?;
            let system_sk = StrandSignatureSk::r#gen()?;
            Ok(Self {
                admin_pk: StrandSignaturePk::from_sk(&admin_sk)?,
                system_pk: StrandSignaturePk::from_sk(&system_sk)?,
                admin_sk,
                system_sk,
            })
        }

        fn signing_data(&self) -> SigningData {
            SigningData::new(self.admin_sk.clone(), "", self.system_sk.clone())
        }

        fn sender<'a>(&'a self, user_id: &'a str) -> AdminSender<'a> {
            AdminSender {
                user_id,
                pk: &self.admin_pk,
            }
        }
    }

    fn blacklist_entry(keys: &AdminKeys) -> Result<Message> {
        Message::phone_blacklist_entry_created_message(
            EventIdString(EVENT_ID.to_string()),
            PhoneE164String("+34600000000".to_string()),
            &keys.signing_data(),
            Some("admin-id".to_string()),
            Some("admin".to_string()),
        )
    }

    #[test]
    fn rebuild_verified_keeps_an_entry_signed_by_its_admin() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let row: ElectoralLogMessage = (&blacklist_entry(&keys)?).try_into()?;

        let rebuilt =
            row.rebuild_verified(&keys.system_pk, Some(keys.sender("admin-id")), EVENT_ID)?;

        same_columns_except_created(&rebuilt, &row);
        assert_eq!(rebuilt.sender_pk, keys.admin_pk.to_der_b64_string()?);
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_an_admin_entry_claimed_as_the_systems() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let row: ElectoralLogMessage = (&blacklist_entry(&keys)?).try_into()?;

        assert!(row
            .rebuild_verified(&keys.system_pk, None, EVENT_ID)
            .is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_an_entry_signed_with_another_admins_key() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let row: ElectoralLogMessage = (&blacklist_entry(&keys)?).try_into()?;
        let other_pk = StrandSignaturePk::from_sk(&StrandSignatureSk::r#gen()?)?;
        let other = AdminSender {
            user_id: "other-admin-id",
            pk: &other_pk,
        };

        assert!(row
            .rebuild_verified(&keys.system_pk, Some(other), EVENT_ID)
            .is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_an_admin_entry_without_the_system_signature() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let row: ElectoralLogMessage = (&blacklist_entry(&keys)?).try_into()?;
        let other_system_pk = StrandSignaturePk::from_sk(&StrandSignatureSk::r#gen()?)?;

        assert!(row
            .rebuild_verified(&other_system_pk, Some(keys.sender("admin-id")), EVENT_ID)
            .is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_names_the_signing_admin_whatever_the_queued_user() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let edited = row_with_edited_message(blacklist_entry(&keys)?, |m| {
            m.user_id = Some("other-admin-id".to_string());
            m.election_id = Some("other-election-id".to_string());
            m.area_id = Some("other-area-id".to_string());
        })?;

        let rebuilt =
            edited.rebuild_verified(&keys.system_pk, Some(keys.sender("admin-id")), EVENT_ID)?;

        assert_eq!(rebuilt.user_id.as_deref(), Some("admin-id"));
        assert_eq!(rebuilt.election_id, None);
        assert_eq!(rebuilt.area_id, None);
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_an_admins_action_signed_only_by_the_system() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let message = Message::keygen_message(
            EventIdString(EVENT_ID.to_string()),
            &SigningData::new(system_sk.clone(), "", system_sk.clone()),
            Some("admin-id".to_string()),
            Some("admin".to_string()),
            None,
        )?;
        let row: ElectoralLogMessage = (&message).try_into()?;

        assert!(row.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_vote_signed_by_an_admin() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let message = Message::cast_vote_error_message(
            EventIdString(EVENT_ID.to_string()),
            ElectionIdString(Some("election-id".to_string())),
            pseudonym("voter-id")?,
            CastVoteErrorString("error".to_string()),
            &keys.signing_data(),
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            Some("voter-id".to_string()),
            "area-id".to_string(),
        )?;
        let row: ElectoralLogMessage = (&message).try_into()?;

        assert!(row
            .rebuild_verified(&keys.system_pk, Some(keys.sender("admin-id")), EVENT_ID)
            .is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_names_nobody_for_a_scheduled_voting_period_change() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let message = Message::election_open_message(
            EventIdString(EVENT_ID.to_string()),
            Some(ElectionIdString(Some("election-id".to_string()))),
            None,
            VotingChannelString("ONLINE".to_string()),
            &SigningData::new(system_sk.clone(), "", system_sk.clone()),
            None,
            None,
        )?;
        let edited = row_with_edited_message(message, |m| {
            m.user_id = Some("admin-id".to_string());
            m.username = Some("admin".to_string());
            m.election_id = Some("other-election-id".to_string());
        })?;

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        assert_eq!(rebuilt.user_id, None);
        assert_eq!(rebuilt.username, None);
        assert_eq!(rebuilt.election_id.as_deref(), Some("election-id"));
        Ok(())
    }

    #[test]
    fn rebuild_verified_takes_the_voter_of_a_user_event_from_its_signed_details() -> Result<()> {
        let keys = AdminKeys::generate()?;
        let user_event = |details: &str| {
            Message::keycloak_user_event(
                EventIdString(EVENT_ID.to_string()),
                KeycloakEventTypeString("UPDATE_PASSWORD: ADMIN_PORTAL".to_string()),
                ErrorMessageString(details.to_string()),
                Some("other-voter-id".to_string()),
                Some("other-voter".to_string()),
                &keys.signing_data(),
                None,
            )
        };
        let named: ElectoralLogMessage =
            (&user_event(r#"{"voter":{"user_id":"voter-id","username":"voter"}}"#)?).try_into()?;
        let unnamed: ElectoralLogMessage = (&user_event("null")?).try_into()?;
        let sender = Some(keys.sender("admin-id"));

        let rebuilt = named.rebuild_verified(&keys.system_pk, sender, EVENT_ID)?;

        assert_eq!(rebuilt.user_id.as_deref(), Some("voter-id"));
        assert_eq!(rebuilt.username.as_deref(), Some("voter"));
        assert!(unnamed
            .rebuild_verified(&keys.system_pk, sender, EVENT_ID)
            .is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_takes_the_statement_columns_of_an_edited_embedded_message() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let row = signed_cast_vote_row(EVENT_ID, &system_sk)?;
        let edited = row_with_edited_message(signed_cast_vote(EVENT_ID, &system_sk)?, |m| {
            m.election_id = Some("other-election-id".to_string());
            m.ballot_id = Some("ff".repeat(STRAND_HASH_LENGTH_BYTES / 2));
            m.artifact = Some(b"forged".to_vec());
        })?;
        assert_ne!(edited.election_id, row.election_id);

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        assert_eq!(rebuilt.election_id.as_deref(), Some("election-id"));
        assert_eq!(rebuilt.ballot_id, row.ballot_id);
        let message = Message::strand_deserialize(&rebuilt.message)?;
        assert_eq!(message.artifact, None);
        assert_eq!(message.election_id, rebuilt.election_id);
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_an_edited_user_id() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let edited = row_with_edited_message(signed_cast_vote(EVENT_ID, &system_sk)?, |m| {
            m.user_id = Some("other-voter-id".to_string());
        })?;

        assert!(edited.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_cast_vote_without_its_user() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let edited = row_with_edited_message(signed_cast_vote(EVENT_ID, &system_sk)?, |m| {
            m.user_id = None;
        })?;

        assert!(edited.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_names_a_cast_vote_after_its_voter_whatever_the_queued_name() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        for name in ["voter-id", "", "admin"] {
            let edited = row_with_edited_message(signed_cast_vote(EVENT_ID, &system_sk)?, |m| {
                m.sender.name = name.to_string();
            })?;

            let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

            let message = Message::strand_deserialize(&rebuilt.message)?;
            assert_eq!(message.sender.name, "voter-id", "queued name {name:?}");
        }
        Ok(())
    }

    #[test]
    fn rebuild_verified_leaves_a_voter_public_key_without_a_sender_name() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk.clone());
        let message = Message::voter_public_key_message(
            TenantIdString("tenant-id".to_string()),
            EventIdString(EVENT_ID.to_string()),
            pseudonym("voter-id")?,
            PublicKeyDerB64("pk".to_string()),
            &signing_data,
            Some("voter-id".to_string()),
            None,
            None,
        )?;
        let edited = row_with_edited_message(message, |m| {
            m.sender.name = "voter-id".to_string();
        })?;

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        let message = Message::strand_deserialize(&rebuilt.message)?;
        assert_eq!(message.sender.name, "");
        Ok(())
    }

    #[test]
    fn rebuild_verified_rejects_a_replaced_sender() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let mut message = signed_cast_vote(EVENT_ID, &system_sk)?;
        let sender_sk = StrandSignatureSk::r#gen()?;
        message.sender = Sender::new(
            "voter-id".to_string(),
            StrandSignaturePk::from_sk(&sender_sk)?,
        );
        message.sender_signature = sender_sk.sign(&message.statement.strand_serialize()?)?;
        let row: ElectoralLogMessage = (&message).try_into()?;

        assert!(row.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_takes_the_subject_of_an_external_api_request_from_the_statement(
    ) -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk.clone());
        let message = Message::external_api_request_message(
            EventIdString(EVENT_ID.to_string()),
            ElectionIdString(None),
            &signing_data,
            Some("voter-id".to_string()),
            Some("voter".to_string()),
            ExtApiRequestDirection::Outbound,
            ExtApiName::Other,
            "operation".to_string(),
            None,
        )?;
        let edited = row_with_edited_message(message, |m| {
            m.user_id = Some("other-voter-id".to_string());
            m.username = Some("other-voter".to_string());
            m.election_id = Some("other-election-id".to_string());
            m.area_id = Some("other-area-id".to_string());
        })?;

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        assert_eq!(rebuilt.user_id.as_deref(), Some("voter-id"));
        assert_eq!(rebuilt.username.as_deref(), Some("voter"));
        assert_eq!(rebuilt.election_id, None);
        assert_eq!(rebuilt.area_id.as_deref(), Some("other-area-id"));
        Ok(())
    }

    #[test]
    fn rebuild_verified_binds_a_voter_public_key_to_its_pseudonym() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk.clone());
        let message = |voter_id: &str| -> Result<Message> {
            Message::voter_public_key_message(
                TenantIdString("tenant-id".to_string()),
                EventIdString(EVENT_ID.to_string()),
                pseudonym("voter-id")?,
                PublicKeyDerB64("pk".to_string()),
                &signing_data,
                Some(voter_id.to_string()),
                Some("voter".to_string()),
                Some("area-id".to_string()),
            )
        };

        let row: ElectoralLogMessage = (&message("voter-id")?).try_into()?;
        let rebuilt = row.rebuild_verified(&system_pk, None, EVENT_ID)?;
        assert_eq!(rebuilt.user_id.as_deref(), Some("voter-id"));
        assert_eq!(rebuilt.username, None);

        let forged: ElectoralLogMessage = (&message("other-voter-id")?).try_into()?;
        assert!(forged.rebuild_verified(&system_pk, None, EVENT_ID).is_err());
        Ok(())
    }

    #[test]
    fn rebuild_verified_binds_a_cast_vote_error_to_its_election() -> Result<()> {
        let system_sk = StrandSignatureSk::r#gen()?;
        let system_pk = StrandSignaturePk::from_sk(&system_sk)?;
        let signing_data = SigningData::new(system_sk.clone(), "", system_sk.clone());
        let message = Message::cast_vote_error_message(
            EventIdString(EVENT_ID.to_string()),
            ElectionIdString(Some("election-id".to_string())),
            pseudonym("voter-id")?,
            CastVoteErrorString("error".to_string()),
            &signing_data,
            VoterIpString("ip".to_string()),
            VoterCountryString("country".to_string()),
            Some("voter-id".to_string()),
            "area-id".to_string(),
        )?;
        let edited = row_with_edited_message(message, |m| {
            m.election_id = Some("other-election-id".to_string());
            m.ballot_id = Some("ff".repeat(STRAND_HASH_LENGTH_BYTES / 2));
        })?;

        let rebuilt = edited.rebuild_verified(&system_pk, None, EVENT_ID)?;

        assert_eq!(rebuilt.election_id.as_deref(), Some("election-id"));
        assert_eq!(rebuilt.ballot_id, None);
        Ok(())
    }
}
