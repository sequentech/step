// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use super::privacy::{
    BallotCastEvidence, BallotReceivedEvidence, ForensicRead, PrivateBallotEvent,
    PseudonymResolution,
};
use borsh::{BorshDeserialize, BorshSerialize};
use serde::{Deserialize, Serialize};
use std::fmt::Debug;
use strum_macros::Display;

use crate::messages::newtypes::{CertificateAuthEventAction, *};

#[derive(BorshSerialize, BorshDeserialize, Deserialize, Serialize, Debug)]
pub struct Statement {
    pub head: StatementHead,
    pub body: StatementBody,
}
impl Statement {
    pub fn new(head: StatementHead, body: StatementBody) -> Statement {
        Statement { head, body }
    }
}

#[derive(BorshSerialize, BorshDeserialize, Deserialize, Serialize, Debug, Clone)]
pub struct StatementHead {
    pub event: EventIdString,
    pub kind: StatementType,
    pub timestamp: Timestamp,
    pub event_type: StatementEventType,
    pub log_type: StatementLogType,
    pub description: String,
}
impl StatementHead {
    pub fn from_body(event: EventIdString, body: &StatementBody) -> Self {
        let timestamp = crate::timestamp();
        let default_head = StatementHead {
            event,
            kind: StatementType::Unknown,
            timestamp,
            event_type: StatementEventType::SYSTEM,
            log_type: StatementLogType::INFO,
            description: "".to_string(),
        };

        match body {
            StatementBody::CastVoteSealKeyPublished(pin) => StatementHead {
                kind: StatementType::CastVoteSealKeyPublished,
                description: format!(
                    "Cast votes are sealed to HSM key {} version {} (fingerprint {}).",
                    pin.key_id, pin.key_version, pin.fingerprint
                ),
                ..default_head
            },
            StatementBody::BallotReceived(_) => StatementHead {
                kind: StatementType::BallotReceived,
                description: "Ballot received under a pseudonym.".into(),
                ..default_head
            },
            StatementBody::PrivacyCastVote(_) => StatementHead {
                kind: StatementType::CastVote,
                description: "Ballot cast under a pseudonym.".into(),
                ..default_head
            },
            StatementBody::PseudonymResolved(_) => StatementHead {
                kind: StatementType::PseudonymResolved,
                description: "Pseudonym resolved by an authorized operator.".into(),
                event_type: StatementEventType::USER,
                ..default_head
            },
            StatementBody::ForensicRead(_) => StatementHead {
                kind: StatementType::ForensicRead,
                description: "Forensic data read by an authorized operator.".into(),
                event_type: StatementEventType::USER,
                ..default_head
            },
            StatementBody::PrivateBallotEvent(event) => StatementHead {
                kind: match event.outcome {
                    super::privacy::PrivateBallotOutcome::Rejected => StatementType::CastVoteError,
                    super::privacy::PrivateBallotOutcome::Audited => StatementType::BallotAudited,
                },
                description: "Private ballot operation recorded.".into(),
                ..default_head
            },
            StatementBody::CastVote(_, _, _, _, _) => StatementHead {
                kind: StatementType::CastVote,
                description: "Inserted cast vote.".to_string(),
                ..default_head
            },
            StatementBody::CastVoteWithChannel(_, _, _, _, _, channel) => StatementHead {
                kind: StatementType::CastVote,
                description: format!(
                    "Inserted cast vote. Voting channel: {channel}.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::CastVoteError(_, _, _, _, _) => StatementHead {
                kind: StatementType::CastVoteError,
                log_type: StatementLogType::ERROR,
                description: "Error inserting cast vote.".to_string(),
                ..default_head
            },
            StatementBody::ExternalApiRequest(_, _, direction, _, operation) => {
                // Keep the description short. The signed body retains the
                // cast-vote identifier, bounded outcome classification, and
                // template hash used for reconciliation.
                let outcome = operation
                    .rsplit_once("; ")
                    .map(|(_, outcome)| outcome)
                    .unwrap_or(operation)
                    .split(':')
                    .next()
                    .unwrap_or_default()
                    .split(" (")
                    .next()
                    .unwrap_or_default()
                    .trim();
                StatementHead {
                    kind: StatementType::ExternalApiRequest,
                    description: format!("{direction} request {outcome}."),
                    ..default_head
                }
            }
            StatementBody::ElectionPublish(_, _) => StatementHead {
                kind: StatementType::ElectionPublish,
                description: "Election published.".to_string(),
                ..default_head
            },
            StatementBody::ElectionPublishWithConfiguration(_, _, configuration) => StatementHead {
                kind: StatementType::ElectionPublish,
                description: format!(
                    "Election published as approved: configuration {} revision {} (manifest {}, {} designs).",
                    configuration.external_id,
                    configuration.revision,
                    configuration.manifest_sha256,
                    configuration.design_digests.len()
                ),
                ..default_head
            },
            StatementBody::ElectionVotingPeriodOpen(_, channel) => StatementHead {
                kind: StatementType::ElectionVotingPeriodOpen,
                description: format!(
                    "Election voting period opened for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::ElectionVotingPeriodPause(_, channel) => StatementHead {
                kind: StatementType::ElectionVotingPeriodPause,
                description: format!(
                    "Election voting period paused for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::ElectionVotingPeriodClose(_, channel) => StatementHead {
                kind: StatementType::ElectionVotingPeriodClose,
                description: format!(
                    "Election voting period closed for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::ElectionEventVotingPeriodOpen(_, _, channel) => StatementHead {
                kind: StatementType::ElectionEventVotingPeriodOpen,
                description: format!(
                    "Election-event voting period opened for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::ElectionEventVotingPeriodPause(_, channel) => StatementHead {
                kind: StatementType::ElectionEventVotingPeriodPause,
                description: format!(
                    "Election-event voting period paused for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::ElectionEventVotingPeriodClose(_, _, channel) => StatementHead {
                kind: StatementType::ElectionEventVotingPeriodClose,
                description: format!(
                    "Election-event voting period closed for {channel} channel.",
                    channel = channel.0
                ),
                ..default_head
            },
            StatementBody::KeyGeneration => StatementHead {
                kind: StatementType::KeyGeneration,
                description: "Creating keys ceremony.".to_string(),
                ..default_head
            },
            StatementBody::KeyInsertionStart => StatementHead {
                kind: StatementType::KeyInsertionStart,
                description: "Tally ceremony created.".to_string(),
                ..default_head
            },
            StatementBody::KeyInsertionCeremony(_) => StatementHead {
                kind: StatementType::KeyInsertionCeremony,
                description: "Trustees key restored.".to_string(),
                ..default_head
            },
            StatementBody::TallyOpen(_) => StatementHead {
                kind: StatementType::TallyOpen,
                description: "Tally session openned.".to_string(),
                ..default_head
            },
            StatementBody::TallyClose(_) => StatementHead {
                kind: StatementType::TallyClose,
                description: "Tally closed, session completed.".to_string(),
                ..default_head
            },
            StatementBody::TallyResumedWithResolution(_, _) => StatementHead {
                kind: StatementType::TallyResumedWithResolution,
                description: "Tally resumed after tie-break resolution.".to_string(),
                ..default_head
            },
            StatementBody::TallyPausedPendingResolution(_, _) => StatementHead {
                kind: StatementType::TallyPausedPendingResolution,
                description: "Tally paused pending tie-break resolution.".to_string(),
                ..default_head
            },
            StatementBody::TallyTieResolved(_, contest, _) => StatementHead {
                kind: StatementType::TallyTieResolved,
                event_type: StatementEventType::USER,
                description: format!("Tie-break resolved for contest {}.", contest.0),
                ..default_head
            },
            StatementBody::TallyTieResolutionUpdated(_, contest, _) => StatementHead {
                kind: StatementType::TallyTieResolutionUpdated,
                event_type: StatementEventType::USER,
                description: format!("Tie-break resolution updated for contest {}.", contest.0),
                ..default_head
            },
            StatementBody::TallyTieResolutionsSuperseded(_, contest, superseded, by) => {
                StatementHead {
                    kind: StatementType::TallyTieResolutionsSuperseded,
                    // A revision is an administrator's act; a rerun's set-aside is the system's.
                    event_type: if by.0.is_empty() {
                        StatementEventType::SYSTEM
                    } else {
                        StatementEventType::USER
                    },
                    description: tie_resolutions_superseded_description(
                        &contest.0,
                        &superseded.0,
                        &by.0,
                    ),
                    ..default_head
                }
            }
            StatementBody::SendTemplate => StatementHead {
                kind: StatementType::SendTemplate,
                description: "Template sent to user.".to_string(),
                ..default_head
            },
            StatementBody::SendCommunications(_) => StatementHead {
                kind: StatementType::SendCommunications,
                description: "Communication sent to user.".to_string(),
                ..default_head
            },
            StatementBody::KeycloakUserEvent(error_message_string, error_message_type) => {
                let mut description = format!("{}", error_message_type.0);
                // A tenant realm's event carries its details as JSON: the error is a field.
                let details = keycloak_event_details(&error_message_string.0);
                let detailed_error = details
                    .as_ref()
                    .and_then(|details| details["error"].as_str())
                    .map(str::to_string);
                let is_error = error_message_type.0.contains("ERROR")
                    || error_message_type.0.contains("LOCKOUT")
                    || detailed_error.is_some();
                let log_type = if is_error {
                    // Leave the first word in error_message_string which should be the error code.
                    description = match (&details, detailed_error) {
                        (_, Some(error)) => format!("{description} {error}"),
                        // A lockout says it all in its type.
                        (Some(_), None) => description,
                        (None, None) if !error_message_type.0.contains("ERROR") => description,
                        (None, None) => format!(
                            "{} {}",
                            description,
                            error_message_string
                                .0
                                .split_whitespace()
                                .next()
                                .unwrap_or("")
                        ),
                    };
                    StatementLogType::ERROR
                } else {
                    // Remove ":" char from description if exists
                    description = description.replace(":", "");
                    StatementLogType::INFO
                };

                StatementHead {
                    kind: StatementType::KeycloakUserEvent,
                    event_type: StatementEventType::USER,
                    description,
                    log_type,
                    ..default_head
                }
            }
            StatementBody::VoterPublicKey(_, _, _, _) => StatementHead {
                kind: StatementType::VoterPublicKey,
                event_type: StatementEventType::USER,
                description: "Voter has public key.".to_string(),
                ..default_head
            },
            StatementBody::AdminPublicKey(_, _, _) => StatementHead {
                kind: StatementType::AdminPublicKey,
                description: "Admin has public key.".to_string(),
                ..default_head
            },
            StatementBody::CertificateAuthEvent(action, subjects) => {
                let action_str = match action {
                    CertificateAuthEventAction::Import => "imported",
                    CertificateAuthEventAction::Delete => "deleted",
                };
                let subjects_str = subjects.0.join("; ");
                let description = if subjects.0.len() == 1 {
                    format!("CA certificate {action_str}. Subject: {subjects_str}")
                } else {
                    format!("CA certificates {action_str}. Subjects: {subjects_str}")
                };
                StatementHead {
                    kind: StatementType::CertificateAuthEvent,
                    event_type: StatementEventType::USER,
                    description,
                    ..default_head
                }
            }
            StatementBody::PhoneBlacklistUpdated(number, action) => {
                let action_msg = match action {
                    PhoneBlacklistAction::CreateEntry => "added to",
                    PhoneBlacklistAction::DeleteEntry => "deleted from",
                };
                let description = format!("Phone {} {action_msg} the phone blacklist", number.0);
                StatementHead {
                    kind: StatementType::PhoneBlacklistUpdated,
                    description,
                    ..default_head
                }
            }
            StatementBody::ExternalReconciliation(
                _,
                kind,
                sequence,
                _,
                input_hash,
                output_hash,
            ) => {
                let action = match kind {
                    ExternalReconciliationKind::PatchGenerated => "External patch generated",
                    ExternalReconciliationKind::ChangesApplied => "Sequent-side changes applied",
                };
                StatementHead {
                    kind: StatementType::ExternalReconciliation,
                    event_type: StatementEventType::USER,
                    description: format!(
                        "{action} for reconciliation Sequence {} (input {}, output {}).",
                        sequence.0,
                        input_hash.0,
                        output_hash.0.as_deref().unwrap_or("none"),
                    ),
                    ..default_head
                }
            }
            StatementBody::MonitoringConfigChanged(_, details) => StatementHead {
                kind: StatementType::MonitoringConfigChanged,
                event_type: StatementEventType::USER,
                description: monitoring_config_description(details),
                ..default_head
            },
            StatementBody::ConfigurationPackage(_, details) => StatementHead {
                kind: match details.action {
                    ConfigurationPackageAction::Imported => {
                        StatementType::ConfigurationPackageImported
                    }
                },
                event_type: StatementEventType::USER,
                description: match details.action {
                    ConfigurationPackageAction::Imported => format!(
                        "Configuration {} revision {} imported from a signed package (manifest {}).",
                        details.external_id, details.revision, details.manifest_sha256
                    ),
                },
                ..default_head
            },
            StatementBody::ConfigurationPackageWithContentHash(_, details) => StatementHead {
                kind: StatementType::ConfigurationPackageImported,
                event_type: StatementEventType::USER,
                description: format!(
                    "Configuration {} revision {} imported from a signed package.",
                    details.package.external_id, details.package.revision
                ),
                ..default_head
            },
            StatementBody::ReportGenerated(_, details) => StatementHead {
                kind: StatementType::ReportGenerated,
                description: report_generated_description(details),
                ..default_head
            },
            StatementBody::ApprovalMatrixUpdated(_, version, digest) => StatementHead {
                kind: StatementType::ApprovalMatrixUpdated,
                event_type: StatementEventType::USER,
                description: format!(
                    "Enrollment approval matrix version {} saved (SHA-256 {}).",
                    version.0, digest.0
                ),
                ..default_head
            },
            StatementBody::TenantActivity(entry) => StatementHead {
                kind: entry.kind.statement_type(),
                event_type: entry.event_type.clone(),
                log_type: entry.log_type.clone(),
                description: entry.description.clone(),
                ..default_head
            },
            StatementBody::Signing(entry) => StatementHead {
                kind: entry.kind.statement_type(),
                event_type: entry.event_type.clone(),
                log_type: entry.log_type.clone(),
                description: entry.description.clone(),
                ..default_head
            },
            StatementBody::Audit(entry) => StatementHead {
                kind: entry.kind.statement_type(),
                event_type: entry.event_type.clone(),
                log_type: entry.log_type.clone(),
                description: entry.description.clone(),
                ..default_head
            },
            StatementBody::BallotBoxSealed(election, area, _, in_box, counted, _) => {
                StatementHead {
                    kind: StatementType::BallotBoxSealed,
                    description: ballot_box_sealed_description(
                        election.0.as_deref().unwrap_or_default(),
                        &area.0,
                        *counted,
                        *in_box,
                    ),
                    ..default_head
                }
            }
            StatementBody::BallotDatabaseSealed(_, boxes, in_database, counted) => StatementHead {
                kind: StatementType::BallotDatabaseSealed,
                description: ballot_database_sealed_description(*boxes, *in_database, *counted),
                ..default_head
            },
            StatementBody::BallotBoxSealFailed(election, area, reason) => StatementHead {
                kind: StatementType::BallotBoxSealFailed,
                log_type: StatementLogType::ERROR,
                description: ballot_box_seal_failed_description(
                    election.0.as_deref().unwrap_or_default(),
                    &area.0,
                    reason,
                ),
                ..default_head
            },
            StatementBody::TallyBallotBoxVerified(election, area, _, counted, _) => StatementHead {
                kind: StatementType::TallyBallotBoxVerified,
                description: tally_ballot_box_verified_description(
                    election.0.as_deref().unwrap_or_default(),
                    &area.0,
                    *counted,
                ),
                ..default_head
            },
            StatementBody::TallyBallotBoxRejected(election, area, what_differs, _) => {
                StatementHead {
                    kind: StatementType::TallyBallotBoxRejected,
                    log_type: StatementLogType::ERROR,
                    description: tally_ballot_box_rejected_description(
                        election.0.as_deref().unwrap_or_default(),
                        &area.0,
                        what_differs,
                    ),
                    ..default_head
                }
            }
            StatementBody::ResultsPublicationAction(details) => {
                let action = match details.action {
                    ResultsPublicationAction::Publish => "published",
                    ResultsPublicationAction::Revoke => "revoked",
                };
                let route_election = details.route_election_id.0.as_deref().unwrap_or("event");
                StatementHead {
                    kind: StatementType::ResultsPublicationAction,
                    event_type: StatementEventType::USER,
                    description: format!(
                        "Results publication {} {action} for {} route ({route_election}), with {} access, {} visibility, and {} contests.",
                        details.publication_id.0,
                        details.route_scope.0,
                        details.access.0,
                        details.visibility_scope.0,
                        details.contest_ids.len(),
                    ),
                    ..default_head
                }
            }
            StatementBody::BallotPublicationFailure(details) => {
                let stage = match details.stage {
                    BallotPublicationStage::Generate => "generation",
                    BallotPublicationStage::Publish => "publication",
                };
                StatementHead {
                    kind: StatementType::BallotPublicationFailure,
                    log_type: StatementLogType::ERROR,
                    description: format!(
                        "Ballot {stage} failed (publication {}, task {}): {}",
                        details.publication_id.0, details.task_id, details.error.0,
                    ),
                    ..default_head
                }
            }
            StatementBody::ElectoralLogCheckpoint(details) => {
                let reason = checkpoint_reason_description(details.reason);
                StatementHead {
                    kind: StatementType::ElectoralLogCheckpoint,
                    description: format!(
                        "Electoral log checkpoint published ({reason}): {} entries, root {}",
                        details.tree_size, details.root,
                    ),
                    ..default_head
                }
            }
            StatementBody::ElectoralLogCheckpointV2(details) => StatementHead {
                kind: StatementType::ElectoralLogCheckpoint,
                description: format!(
                    "Electoral log checkpoint published ({}): {} entries, root {}",
                    checkpoint_reason_description(details.reason),
                    details.tree_size,
                    details.root,
                ),
                ..default_head
            },
            StatementBody::ElectoralLogContinuation(details) => StatementHead {
                kind: StatementType::ElectoralLogContinuation,
                description: format!(
                    "Electoral log continues log {} ({}) after its {} entries, root {}",
                    details.previous_log_name,
                    details.previous_log_uid,
                    details.tree_size,
                    details.root,
                ),
                ..default_head
            },
        }
    }
}

/// The details of a Keycloak event whose text is a JSON object, as the tenant
/// realm's events carry them; `None` for the plain error text of other events.
fn keycloak_event_details(text: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .filter(serde_json::Value::is_object)
}

fn report_generated_description(details: &ReportGeneratedDetails) -> String {
    let stored = match &details.document_id {
        Some(document_id) => format!(" (document {document_id})"),
        None => String::new(),
    };
    format!(
        "{} report generated with hash manifest {}{stored}, for configuration {} revision {} (manifest {}).",
        details.report_type,
        details.report_manifest_sha256,
        details.external_id,
        details.revision,
        details.manifest_sha256
    )
}

/// `1342` → `1,342`, as the seal descriptions show counts.
pub fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// The statement descriptions name the election and area. `from_body` only
/// has their ids; the message constructors pass their names.
pub fn ballot_box_sealed_description(
    election: &str,
    area: &str,
    counted: u64,
    in_box: u64,
) -> String {
    format!(
        "Ballot box of {election}, {area} sealed: {} of {} ballots counted.",
        group_thousands(counted),
        group_thousands(in_box),
    )
}

pub fn ballot_database_sealed_description(boxes: u64, in_database: u64, counted: u64) -> String {
    format!(
        "Ballot database sealed: {} ballots in {} ballot {}, {} counted.",
        group_thousands(in_database),
        group_thousands(boxes),
        if boxes == 1 { "box" } else { "boxes" },
        group_thousands(counted),
    )
}

pub fn ballot_box_seal_failed_description(election: &str, area: &str, reason: &str) -> String {
    format!(
        "Ballot box of {election}, {area} not sealed, it stays locked: {}.",
        reason.trim_end_matches('.')
    )
}

pub fn tally_ballot_box_verified_description(election: &str, area: &str, counted: u64) -> String {
    format!(
        "Ballot box of {election}, {area} matches its seal: {} ballots counted.",
        group_thousands(counted)
    )
}

pub fn tally_ballot_box_rejected_description(
    election: &str,
    area: &str,
    what_differs: &str,
) -> String {
    format!(
        "The ballot box of {election}, {area} does not match its seal: {}.",
        what_differs.trim_end_matches('.')
    )
}

fn monitoring_config_description(details: &MonitoringConfigChangeDetails) -> String {
    let removed = details
        .revisions
        .iter()
        .filter(|revision| revision.action == MonitoringConfigChangeAction::Delete)
        .count();
    let counts = match details.revisions.len() {
        0 => "no document changed".to_string(),
        written => {
            let saved = written - removed;
            let noun = if saved == 1 { "document" } else { "documents" };
            format!("{saved} {noun} saved and {removed} removed")
        }
    };
    let changes = match (
        details.origin,
        details.preset.as_ref(),
        details.revisions.as_slice(),
    ) {
        (MonitoringConfigOrigin::Preset, Some(preset), _) => format!(
            "reset to preset {} version {}, {counts}",
            preset.id.0, preset.version
        ),
        (MonitoringConfigOrigin::Preset, None, _) => format!("reset to a preset, {counts}"),
        (MonitoringConfigOrigin::Editor, _, []) => format!("Dashboard tab switched, {counts}"),
        (MonitoringConfigOrigin::Editor, _, [revision]) => format!(
            "{} {} revision {} {}",
            revision.kind.0,
            revision.key.0,
            revision.revision,
            match revision.action {
                MonitoringConfigChangeAction::Upsert => "saved",
                MonitoringConfigChangeAction::Delete => "removed",
            }
        ),
        (MonitoringConfigOrigin::Editor, _, _) => counts,
    };
    format!(
        "Monitoring configuration generation {} (dashboard {}): {changes}.",
        details.generation, details.mode
    )
}

/// How a checkpoint's reason reads in its statement's description.
fn checkpoint_reason_description(reason: ElectoralLogCheckpointReason) -> &'static str {
    match reason {
        ElectoralLogCheckpointReason::VotingClosed => "voting closed",
        ElectoralLogCheckpointReason::TallyCompleted => "tally completed",
        ElectoralLogCheckpointReason::VotingOpened => "voting opened",
        ElectoralLogCheckpointReason::Periodic => "periodic",
    }
}

#[derive(BorshSerialize, BorshDeserialize, Deserialize, Serialize, Debug)]
pub enum StatementBody {
    // NOT IMPLEMENTED YET, but please feel free
    // "Emisión de voto (sólo como registro que el sistema almacenó correctamente el voto)
    CastVote(
        ElectionIdString,
        PseudonymHash,
        CastVoteHash,
        VoterIpString,
        VoterCountryString,
    ),
    // NOT IMPLEMENTED YET, but please feel free
    // "Errores en la emisión del voto."
    CastVoteError(
        ElectionIdString,
        PseudonymHash,
        CastVoteErrorString,
        VoterIpString,
        VoterCountryString,
    ),
    // /workspaces/step/packages/harvest/src/main.rs
    //    routes::ballot_publication::publish_ballot
    //
    // "Publicación, apertura y cierre de las elecciones"
    ElectionPublish(ElectionIdString, BallotPublicationIdString),
    // /workspaces/step/packages/harvest/src/main.rs
    //    routes::voting_status::update_event_status,
    //    routes::voting_status::update_election_status,
    //
    // "Publicación, apertura y cierre de las elecciones"
    ElectionVotingPeriodOpen(ElectionIdString, VotingChannelString),
    ElectionVotingPeriodPause(ElectionIdString, VotingChannelString),
    ElectionVotingPeriodClose(ElectionIdString, VotingChannelString),
    ElectionEventVotingPeriodOpen(EventIdString, ElectionsIdsString, VotingChannelString),
    ElectionEventVotingPeriodPause(EventIdString, VotingChannelString),
    ElectionEventVotingPeriodClose(EventIdString, ElectionsIdsString, VotingChannelString),
    // /workspaces/step/packages/windmill/src/celery_app.rs
    // create_keys
    //
    // "Creación de llave criptográfica"
    KeyGeneration,
    // /workspaces/step/packages/harvest/src/main.rs
    // routes::tally_ceremony::authorize_tally_custody
    //
    // "Ingreso de los fragmentos de la llave privada"
    KeyInsertionStart,
    KeyInsertionCeremony(TrusteeNameString),
    // /workspaces/step/packages/windmill/src/celery_app.rs
    // tally_election_event
    //
    // "Apertura y cierre de la bóveda de votos"
    TallyOpen(ElectionIdString),
    // /workspaces/step/packages/windmill/src/celery_app.rs
    // execute_tally_session: falta que Felix ponga SUCCESS cuando se termine, creo, hablar con felix
    //
    // "Apertura y cierre de la bóveda de votos"
    TallyClose(ElectionIdString),
    TallyResumedWithResolution(ElectionIdString, ResolutionIdsString),
    TallyPausedPendingResolution(ElectionIdString, ResolutionIdsString),
    TallyTieResolved(ElectionIdString, ContestIdString, ResolutionIdsString),
    TallyTieResolutionUpdated(ElectionIdString, ContestIdString, ResolutionIdsString),

    SendTemplate,
    SendCommunications(Option<String>),
    KeycloakUserEvent(ErrorMessageString, KeycloakEventTypeString),
    /// Represents the assertion that
    ///     within the given tenant
    ///     within the given election event
    ///     the given user pseudonym hash
    ///     has as their public key the given public key (in der_b64 format)
    VoterPublicKey(
        TenantIdString,
        EventIdString,
        PseudonymHash,
        PublicKeyDerB64,
    ),
    /// Represents the assertion that
    ///     within the given tenant
    ///     the given admin user
    ///     hash has as their public key the given public key (in der_b64 format)
    AdminPublicKey(TenantIdString, Option<String>, PublicKeyDerB64),
    /// Records that one or more CA certificates were imported or deleted for an election event.
    /// Carries the action (Import/Delete) and the subject DNs of the affected certificates.
    CertificateAuthEvent(CertificateAuthEventAction, CertificateSubjectDnsString),
    PhoneBlacklistUpdated(PhoneE164String, PhoneBlacklistAction),
    ResultsPublicationAction(ResultsPublicationDetails),
    /// Records an external request and binds its subject to the signed
    /// statement rather than relying only on searchable message metadata.
    ExternalApiRequest(
        EventIdString,
        ExternalApiSubject,
        ExtApiRequestDirection,
        ExtApiName,
        String,
    ),
    /// Cast-vote statement carrying its source channel. This separate,
    /// append-only variant keeps existing Borsh-encoded `CastVote` messages
    /// deserializable.
    ///
    /// Rollout invariant: every electoral-log reader (including released
    /// `step-cli` and external auditors) must be upgraded before writers emit
    /// this variant. Older readers cannot decode a variant they do not know.
    CastVoteWithChannel(
        ElectionIdString,
        PseudonymHash,
        CastVoteHash,
        VoterIpString,
        VoterCountryString,
        VotingChannelString,
    ),
    /// Records a third-party voter registry reconciliation run event: either
    /// the external-side diff/patch being generated, or the Sequent-side diff
    /// being applied. Named for the general capability, not the specific
    /// integration (Datafix) that first needed it. Doesn't fit
    /// `ExternalApiRequest`'s shape: there is no HTTP call to the external
    /// system involved, since it is offline for the whole freeze period a
    /// reconciliation run happens during. The JSON of every applied voter's
    /// old/new values is carried in `Message.artifact` on the
    /// `ChangesApplied` entry — there is exactly one entry per phase per run,
    /// not one per voter.
    ExternalReconciliation(
        EventIdString,
        ExternalReconciliationKind,
        ExternalReconciliationSequenceString,
        ExternalReconciliationGeneratedAtString,
        ExternalReconciliationInputHashString,
        ExternalReconciliationOutputHashString,
    ),
    // Append new variants so existing signed Borsh statements remain decodable.
    BallotPublicationFailure(BallotPublicationFailure),
    /// Published checkpoint of this board's Merkle log, in the first log format.
    /// Only decoded: writers record `ElectoralLogCheckpointV2`.
    ElectoralLogCheckpoint(ElectoralLogCheckpoint),
    /// Published checkpoint of this board's Merkle log, naming the log by its
    /// identity.
    ///
    /// Rollout invariant: every electoral-log reader (including released
    /// `step-cli` and external auditors) must be upgraded before writers emit
    /// this variant.
    ElectoralLogCheckpointV2(ElectoralLogCheckpointV2),
    /// First record of a log that continues another one. Same rollout invariant.
    ElectoralLogContinuation(ElectoralLogContinuation),
    /// Records a change to an election event's monitoring dashboards
    /// configuration. The digests bind each entry to the stored document.
    MonitoringConfigChanged(EventIdString, MonitoringConfigChangeDetails),
    /// One entry of a step of signing a protected action. The entry sets
    /// the head's kind, event type, log type and description.
    Signing(SigningLogEntry),
    /// A signed configuration package imported into an election event.
    ConfigurationPackage(EventIdString, ConfigurationPackageDetails),
    /// `ElectionPublish` for an event imported from a signed configuration
    /// package: the same statement type, also carrying the configuration's
    /// revision, its manifest SHA-256 and the digest of each design
    /// published. A stored entry continues after the statement body without
    /// delimiting it, so a field added to `ElectionPublish` would break the
    /// entries already written; this separate, append-only variant keeps
    /// them deserializable.
    ///
    /// Rollout invariant: as for `CastVoteWithChannel`, readers must be
    /// upgraded before writers emit this variant. Publications of events
    /// that were not imported from a package keep writing `ElectionPublish`.
    ElectionPublishWithConfiguration(
        ElectionIdString,
        BallotPublicationIdString,
        PublishedConfiguration,
    ),
    /// The hash manifest a report's generation wrote, for an event imported
    /// from a signed configuration package.
    ReportGenerated(EventIdString, ReportGeneratedDetails),
    /// Records a new version of an election event's enrollment approval
    /// matrix. The digest binds the entry to the saved version.
    ApprovalMatrixUpdated(
        EventIdString,
        ApprovalMatrixVersion,
        ApprovalMatrixDigestString,
    ),
    /// A ballot box (election, area) was sealed at close (VOTE-FREEZE):
    /// the seal hash (SHA-512 of the manifest in `crate::seal`), the
    /// ballots in the box, the ballots counted and the Close voting request,
    /// if one closed it. The head's timestamp is the seal time.
    BallotBoxSealed(
        ElectionIdString,
        AreaIdString,
        SealHash,
        u64,
        u64,
        Option<String>,
    ),
    /// A ballot box could not be sealed; it stays locked (VOTE-FREEZE).
    BallotBoxSealFailed(ElectionIdString, AreaIdString, String),
    /// The tally checked a ballot box against its seal: the seal hash, the
    /// ballots counted and the tally session id (VOTE-FREEZE).
    TallyBallotBoxVerified(ElectionIdString, AreaIdString, SealHash, u64, String),
    /// The tally found a ballot box that does not match its seal: what
    /// differs and the tally session id (VOTE-FREEZE).
    TallyBallotBoxRejected(ElectionIdString, AreaIdString, String, String),
    /// One entry of a tenant's log: activity that belongs to no election
    /// event. The entry sets the head's kind, event type, log type and
    /// description.
    TenantActivity(TenantActivityEntry),
    /// One audit entry of an administrative action, in a tenant's log or an
    /// election event's. The entry sets the head's kind, event type, log
    /// type and description.
    ///
    /// Rollout invariant: as for `CastVoteWithChannel`, readers must be
    /// upgraded before writers emit this variant.
    Audit(AuditLogEntry),
    /// A configuration import including the approved content hash. The legacy
    /// `ConfigurationPackage` body is unchanged so existing signatures verify.
    /// Upgrade electoral-log readers before writers emit this variant.
    ConfigurationPackageWithContentHash(EventIdString, ConfigurationPackageImportDetails),
    // Append only: keep all existing signed Borsh discriminants unchanged.
    BallotReceived(BallotReceivedEvidence),
    PrivacyCastVote(BallotCastEvidence),
    PseudonymResolved(PseudonymResolution),
    ForensicRead(ForensicRead),
    PrivateBallotEvent(PrivateBallotEvent),
    /// The election event's cast votes are sealed to this HSM key
    /// (`hsm-seal-v1`); a cast refuses any other key.
    CastVoteSealKeyPublished(crate::cast_vote_seal::CastVoteSealKeyPin),
    /// Every ballot box of the election event is sealed (VOTE-FREEZE): the
    /// database hash (SHA-512 of the manifest in `crate::database_seal`),
    /// the ballot boxes, the ballots in the database and the ballots
    /// counted. The head's timestamp is the seal time.
    BallotDatabaseSealed(SealHash, u64, u64, u64),
    /// Tie-break records of a contest set aside ('superseded'): the second
    /// list names the record whose revision set them aside (an administrator
    /// changed an earlier seat's or round's decision, which shaped them); an
    /// empty list means the tally's rerun no longer came to the ties they
    /// waited for. Appended so existing signed Borsh statements stay
    /// decodable.
    TallyTieResolutionsSuperseded(
        ElectionIdString,
        ContestIdString,
        ResolutionIdsString,
        ResolutionIdsString,
    ),
}

// Note: When creating new variants, consider that the length limit STATEMENT_KIND_VARCHAR_LENGTH is 40.
#[derive(BorshSerialize, BorshDeserialize, Display, Deserialize, Serialize, Debug, Clone)]
pub enum StatementType {
    Unknown,
    CastVote,
    CastVoteError,
    ElectionPublish,
    ElectionVotingPeriodOpen,
    ElectionVotingPeriodClose,
    ElectionVotingPeriodPause,
    ElectionEventVotingPeriodOpen,
    ElectionEventVotingPeriodClose,
    ElectionEventVotingPeriodPause,
    KeyGeneration,
    KeyInsertionStart,
    KeyInsertionCeremony,
    TallyOpen,
    TallyClose,
    TallyResumedWithResolution,
    TallyPausedPendingResolution,
    TallyTieResolved,
    TallyTieResolutionUpdated,
    SendTemplate,
    SendCommunications,
    KeycloakUserEvent,
    VoterPublicKey,
    AdminPublicKey,
    CertificateAuthEvent,
    PhoneBlacklistUpdated,
    ResultsPublicationAction,
    ExternalApiRequest,
    ExternalReconciliation,
    BallotPublicationFailure,
    ElectoralLogCheckpoint,
    ElectoralLogContinuation,
    MonitoringConfigChanged,
    SigningRequestCreated,
    SigningCertificateOpenFailed,
    SigningRequestSigned,
    SigningSignatureRefused,
    SigningCertificateRegistered,
    SigningHandover,
    SigningRequestCancelled,
    SigningRequestExpired,
    SigningRequestCompleted,
    SigningActionExecuted,
    SigningRuleChanged,
    SigningPermissionChanged,
    SigningIssuerChanged,
    SigningChecksChanged,
    SigningCertificateRevoked,
    SigningRequestsExported,
    LifecycleWindowChanged,
    ScheduleRecomputeApplied,
    ScheduleImported,
    ScheduledOutcomeChanged,
    ElectionInitialized,
    LockdownChanged,
    ConfigurationPackageImported,
    ReportGenerated,
    ApprovalMatrixUpdated,
    BallotBoxSealed,
    BallotBoxSealFailed,
    TallyBallotBoxVerified,
    TallyBallotBoxRejected,
    TenantLogOpened,
    TenantAdminAction,
    AdminChange,
    KeycloakAdminEvent,
    LogsExported,
    LogWriterStarted,
    LogWriterStopped,
    TransmissionFileDownloaded,
    // Append only: signed historical statements encode this variant index.
    VotersImported,
    ReadinessVerified,
    BallotReceived,
    BallotAudited,
    PseudonymResolved,
    ForensicRead,
    CastVoteSealKeyPublished,
    BallotDatabaseSealed,
    TallyTieResolutionsSuperseded,
}

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Deserialize,
    Serialize,
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
)]
pub enum StatementEventType {
    USER,
    SYSTEM,
}

#[cfg(test)]
#[path = "../../tests/support/statement_statement_compatibility_tests.rs"]
mod statement_compatibility_tests;

#[derive(
    BorshSerialize,
    BorshDeserialize,
    Display,
    Deserialize,
    Serialize,
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
)]
pub enum StatementLogType {
    INFO,
    ERROR,
}

#[cfg(test)]
#[path = "../../tests/support/statement_results_publication_tests.rs"]
mod results_publication_tests;

#[cfg(test)]
#[path = "../../tests/support/statement_monitoring_config_tests.rs"]
mod monitoring_config_tests;

#[cfg(test)]
#[path = "../../tests/support/statement_signing_tests.rs"]
mod signing_tests;

#[cfg(test)]
#[path = "../../tests/support/statement_approval_matrix_tests.rs"]
mod approval_matrix_tests;

#[cfg(test)]
#[path = "../../tests/support/statement_election_initialized_tests.rs"]
mod election_initialized_tests;

#[cfg(test)]
#[path = "../../tests/support/statement_lockdown_tests.rs"]
mod lockdown_tests;

#[path = "../../tests/support/statement_audit_tests.rs"]
mod audit_tests;
#[cfg(test)]
#[path = "../../tests/support/statement_tenant_activity_tests.rs"]
mod tenant_activity_tests;

/// The description of a [`StatementBody::TallyTieResolutionsSuperseded`].
fn tie_resolutions_superseded_description(
    contest: &str,
    superseded: &[String],
    by: &[String],
) -> String {
    let records = superseded.join(", ");
    if by.is_empty() {
        format!(
            "Tie-break resolution(s) {records} of contest {contest} superseded: the tally no \
             longer comes to their ties."
        )
    } else {
        format!(
            "Tie-break resolution(s) {records} of contest {contest} superseded by the revision \
             of resolution {}.",
            by.join(", ")
        )
    }
}

#[cfg(test)]
mod tie_resolutions_superseded_tests {
    use super::*;

    fn superseded(by: Vec<String>) -> StatementBody {
        StatementBody::TallyTieResolutionsSuperseded(
            ElectionIdString(Some("election".to_string())),
            ContestIdString("contest".to_string()),
            ResolutionIdsString(vec!["seat-2".to_string(), "seat-3".to_string()]),
            ResolutionIdsString(by),
        )
    }

    #[test]
    fn a_revision_names_the_records_it_set_aside_and_itself() {
        let head = StatementHead::from_body(
            EventIdString("event".to_string()),
            &superseded(vec!["seat-1".to_string()]),
        );
        assert!(matches!(
            head.kind,
            StatementType::TallyTieResolutionsSuperseded
        ));
        assert!(matches!(head.event_type, StatementEventType::USER));
        assert_eq!(
            head.description,
            "Tie-break resolution(s) seat-2, seat-3 of contest contest superseded by the \
             revision of resolution seat-1."
        );
    }

    #[test]
    fn a_rerun_that_no_longer_comes_to_a_tie_is_the_system_s() {
        let head =
            StatementHead::from_body(EventIdString("event".to_string()), &superseded(vec![]));
        assert!(matches!(head.event_type, StatementEventType::SYSTEM));
        assert_eq!(
            head.description,
            "Tie-break resolution(s) seat-2, seat-3 of contest contest superseded: the tally no \
             longer comes to their ties."
        );
    }

    #[test]
    fn the_statement_is_appended_and_round_trips() {
        let body = superseded(vec!["seat-1".to_string()]);
        let bytes = borsh::to_vec(&body).unwrap();
        // The last variant: every earlier statement keeps its Borsh index.
        let updated = StatementBody::TallyTieResolutionUpdated(
            ElectionIdString(None),
            ContestIdString(String::new()),
            ResolutionIdsString(vec![]),
        );
        assert!(bytes[0] > borsh::to_vec(&updated).unwrap()[0]);
        let decoded: StatementBody = borsh::from_slice(&bytes).unwrap();
        assert!(matches!(
            decoded,
            StatementBody::TallyTieResolutionsSuperseded(_, contest, superseded, by)
                if contest.0 == "contest" && superseded.0 == ["seat-2", "seat-3"] && by.0 == ["seat-1"]
        ));
        let kind = borsh::to_vec(&StatementType::TallyTieResolutionsSuperseded).unwrap();
        assert!(kind[0] > borsh::to_vec(&StatementType::TallyTieResolutionUpdated).unwrap()[0]);
        assert!(
            StatementType::TallyTieResolutionsSuperseded
                .to_string()
                .len()
                <= 40
        );
    }
}
