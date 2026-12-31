// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use anyhow::{anyhow, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::value::Value;
use std::str::FromStr;

use crate::{
    ballot::{
        deserialize_lenient_tally_pdf_policy,
        deserialize_lenient_tally_reports_policy, BatchAnonymityPolicy,
        ConsolidatedReportPolicy, ContestEncryptionPolicy,
        DecodedBallotsInclusionPolicy, DelegatedVotingPolicy,
        ElectionEventMaterials, SupportMaterialsPolicy, TallyPdfPolicy,
        TallyReportsPolicy, WeightedVotingPolicy,
    },
    serialization::deserialize_with_path::deserialize_value,
    types::{
        ceremonies::{
            AutomaticRecountPolicy, CeremoniesPolicy,
            KeysCeremonyExecutionStatus, KeysCeremonySettings,
            KeysCeremonyStatus, TallyRunReason,
        },
        participation::VotesByChannel,
        tally_sheets::{AreaContestResults, TallySheetStatus},
    },
};

// Defined in an ungated module so that the protocol-board crate, which builds
// without `default_features`, reads the same rows.
pub use crate::types::protocol_board::ProtocolBoard;

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Preview {
    pub id: String,
    pub tenant_id: String,
    pub document_id: String,
    pub url: String,
    pub requested_by: String,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub annotations: Option<Value>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct BallotPublication {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub created_at: Option<DateTime<Local>>,
    pub deleted_at: Option<DateTime<Local>>,
    pub created_by_user_id: Option<String>,
    pub is_generated: Option<bool>,
    pub election_ids: Option<Vec<String>>,
    pub published_at: Option<DateTime<Local>>,
    pub election_id: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct BallotStyle {
    pub id: String,
    pub tenant_id: String,
    pub election_id: String,
    pub area_id: Option<String>,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub ballot_eml: Option<String>,
    pub ballot_signature: Option<Vec<u8>>,
    pub status: Option<String>,
    pub election_event_id: String,
    pub deleted_at: Option<DateTime<Local>>,
    pub ballot_publication_id: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Area {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub r#type: Option<String>,
    pub parent_id: Option<String>,
    pub presentation: Option<Value>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct ElectionEvent {
    pub id: String,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub tenant_id: String,
    pub description: Option<String>,
    pub presentation: Option<Value>,
    pub bulletin_board_reference: Option<Value>,
    pub is_archived: bool,
    pub voting_channels: Option<Value>,
    pub status: Option<Value>,
    pub user_boards: Option<String>,
    pub encryption_protocol: String,
    pub is_audit: Option<bool>,
    pub audit_election_event_id: Option<String>,
    pub public_key: Option<String>,
    pub statistics: Option<Value>,
    pub external_id: Option<String>,
}

impl ElectionEvent {
    pub fn automatic_recount_policy(&self) -> AutomaticRecountPolicy {
        let presentation = self.presentation.as_ref().unwrap_or(&Value::Null);
        presentation
            .get("automatic_recount_policy")
            .and_then(|value: &Value| value.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| AutomaticRecountPolicy::DISABLED.to_string())
            .parse::<AutomaticRecountPolicy>()
            .unwrap_or(AutomaticRecountPolicy::DISABLED)
    }

    pub fn effective_support_materials_policy(&self) -> SupportMaterialsPolicy {
        let presentation = self.presentation.as_ref().unwrap_or(&Value::Null);
        presentation
            .get("materials")
            .and_then(|value: &Value| {
                serde_json::from_value::<ElectionEventMaterials>(value.clone())
                    .ok()
            })
            .map(|materials| materials.effective_policy())
            .unwrap_or_default()
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Election {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub description: Option<String>,
    pub presentation: Option<Value>,
    pub status: Option<Value>,
    pub eml: Option<String>,
    pub external_id: Option<String>,
    pub num_allowed_revotes: Option<i64>,
    pub is_consolidated_ballot_encoding: Option<bool>,
    pub spoil_ballot_option: Option<bool>,
    pub is_kiosk: Option<bool>,
    pub voting_channels: Option<Value>,
    pub image_document_id: Option<String>,
    pub statistics: Option<Value>,
    pub receipts: Option<Value>,
    pub permission_label: Option<String>,
    pub initialization_report_generated: Option<bool>,
    pub keys_ceremony_id: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Contest {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub is_acclaimed: Option<bool>,
    pub is_active: Option<bool>,
    pub description: Option<String>,
    pub presentation: Option<Value>,
    pub min_votes: Option<i64>,
    pub max_votes: Option<i64>,
    pub winning_candidates_num: Option<i64>,
    pub voting_type: Option<String>,
    pub counting_algorithm: Option<String>,
    pub is_encrypted: Option<bool>,
    pub tally_configuration: Option<Value>,
    pub image_document_id: Option<String>,
    pub conditions: Option<Value>,
    pub external_id: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub contest_id: Option<String>,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub description: Option<String>,
    pub r#type: Option<String>,
    pub presentation: Option<Value>,
    pub is_public: Option<bool>,
    pub image_document_id: Option<String>,
    pub external_id: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentAnnotations {
    /// Election participation included in an export. Downloads recheck this scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub participation_scope: Option<DocumentParticipationScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<DocumentPurpose>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<DocumentAccess>,
    /// For a report generated from a signed configuration: its
    /// `report-manifest.json`, naming the configuration revision, the manifest
    /// and template digests, and every file the generation wrote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_manifest: Option<Value>,
    /// The document that stores that `report-manifest.json` as a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_manifest_file: Option<ReportManifestFile>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct DocumentParticipationScope {
    pub election_event_id: String,
    pub election_ids: Vec<String>,
}

/// Immutable classification for private generated documents.
#[derive(PartialEq, Eq, Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DocumentPurpose {
    BallotReceipt,
    SignedManualVerification,
}

/// A report's `report-manifest.json`, stored as a document of its own.
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct ReportManifestFile {
    pub document_id: String,
    /// The SHA-256 of the file's bytes.
    pub sha256: String,
}

impl DocumentAnnotations {
    pub fn password_protected(password_secret_id: impl Into<String>) -> Self {
        Self {
            access: Some(DocumentAccess {
                password_secret_id: Some(password_secret_id.into()),
                voter_secret_attributes: false,
                integration_secrets: false,
            }),
            ..Default::default()
        }
    }

    pub fn password_secret_id(&self) -> Option<&str> {
        self.access
            .as_ref()
            .and_then(|access| access.password_secret_id.as_deref())
    }

    pub fn voter_secret_export() -> Self {
        Self {
            access: Some(DocumentAccess {
                password_secret_id: None,
                voter_secret_attributes: true,
                integration_secrets: false,
            }),
            ..Default::default()
        }
    }

    pub fn requires_voter_secret_attribute_read(&self) -> bool {
        self.access
            .as_ref()
            .is_some_and(|access| access.voter_secret_attributes)
    }

    /// Marks the document as carrying authenticator integration secrets:
    /// reading it then also requires `integration-secret-read`.
    pub fn with_integration_secrets(mut self) -> Self {
        self.access
            .get_or_insert_with(DocumentAccess::default)
            .integration_secrets = true;
        self
    }

    pub fn requires_integration_secret_read(&self) -> bool {
        self.access
            .as_ref()
            .is_some_and(|access| access.integration_secrets)
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Default, Serialize, Deserialize)]
pub struct DocumentAccess {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_secret_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub voter_secret_attributes: bool,
    /// The document carries authenticator integration secrets.
    #[serde(default, skip_serializing_if = "is_false")]
    pub integration_secrets: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub tenant_id: Option<String>,
    pub election_event_id: Option<String>,
    pub name: Option<String>,
    pub media_type: Option<String>,
    pub size: Option<i64>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub is_public: Option<bool>,
}

impl Document {
    /// The private bearer document issued to one initiating operator.
    pub fn is_signed_manual_verification(&self) -> bool {
        self.annotations
            .as_ref()
            .and_then(|a| a.get("purpose"))
            .and_then(Value::as_str)
            == Some("signed-manual-verification")
    }

    /// Legacy names remain protected; new documents carry an immutable purpose.
    pub fn is_ballot_receipt(&self) -> bool {
        self.name.as_deref().is_some_and(|name| {
            name.to_ascii_lowercase().starts_with("ballot_receipt_")
        }) || self
            .annotations
            .as_ref()
            .and_then(|value| value.get("purpose"))
            .and_then(Value::as_str)
            == Some("ballot-receipt")
    }
}

#[cfg(test)]
mod document_annotations_tests {
    use super::{
        Document, DocumentAnnotations, DocumentPurpose, ReportManifestFile,
    };
    use serde_json::json;

    #[test]
    fn receipt_purpose_and_legacy_name_both_protect_a_document() {
        let annotations = DocumentAnnotations {
            purpose: Some(DocumentPurpose::BallotReceipt),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(&annotations).unwrap(),
            json!({"purpose":"ballot-receipt"})
        );
        let mut document: Document =
            serde_json::from_value(json!({"id":"document"})).unwrap();
        assert!(!document.is_ballot_receipt());
        document.annotations = Some(serde_json::to_value(annotations).unwrap());
        assert!(document.is_ballot_receipt());
        document.annotations = None;
        document.name = Some("Ballot_Receipt_event.pdf".to_owned());
        assert!(document.is_ballot_receipt());
        document.name = Some("ordinary.pdf".to_owned());
        assert!(!document.is_ballot_receipt());
    }

    #[test]
    fn serializes_password_access_with_the_document() {
        let annotations = DocumentAnnotations::password_protected("secret-id");

        assert_eq!(
            serde_json::to_value(&annotations).unwrap(),
            json!({
                "access": {
                    "password_secret_id": "secret-id",
                },
            })
        );
        assert_eq!(Some("secret-id"), annotations.password_secret_id());
    }

    #[test]
    fn marks_decrypted_voter_exports_as_restricted() {
        let annotations = DocumentAnnotations::voter_secret_export();

        assert!(annotations.requires_voter_secret_attribute_read());
        assert_eq!(
            serde_json::to_value(&annotations).unwrap(),
            json!({"access": {"voter_secret_attributes": true}})
        );
    }

    #[test]
    fn marks_integration_secret_exports_as_restricted() {
        let ordinary = DocumentAnnotations::default();
        assert!(!ordinary.requires_integration_secret_read());
        let voter = DocumentAnnotations::voter_secret_export();
        assert!(!voter.requires_integration_secret_read());

        for (annotations, expected) in [
            (
                DocumentAnnotations::default().with_integration_secrets(),
                json!({"access": {"integration_secrets": true}}),
            ),
            (
                DocumentAnnotations::voter_secret_export()
                    .with_integration_secrets(),
                json!({"access": {"voter_secret_attributes": true,
                                  "integration_secrets": true}}),
            ),
        ] {
            assert!(annotations.requires_integration_secret_read());
            assert_eq!(serde_json::to_value(&annotations).unwrap(), expected);
            let read: DocumentAnnotations =
                serde_json::from_value(expected).unwrap();
            assert!(read.requires_integration_secret_read());
        }
    }

    #[test]
    fn links_a_report_to_its_stored_hash_manifest() {
        let annotations = DocumentAnnotations {
            report_manifest_file: Some(ReportManifestFile {
                document_id: "manifest-document".to_string(),
                sha256: "ab".repeat(32),
            }),
            ..Default::default()
        };
        let written = serde_json::to_value(&annotations).unwrap();
        assert_eq!(
            written,
            json!({"report_manifest_file": {
                "document_id": "manifest-document",
                "sha256": "ab".repeat(32),
            }})
        );
        assert_eq!(
            serde_json::from_value::<DocumentAnnotations>(written).unwrap(),
            annotations
        );
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct SupportMaterial {
    pub id: String,
    pub created_at: DateTime<Local>,
    pub last_updated_at: DateTime<Local>,
    pub kind: String,
    pub data: Value,
    pub tenant_id: String,
    pub election_event_id: String,
    pub labels: Value,
    pub annotations: Value,
    pub document_id: Option<String>,
    pub is_hidden: Option<bool>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug, Clone)]
pub struct VotingChannels {
    pub online: Option<bool>,
    pub kiosk: Option<bool>,
    pub telephone: Option<bool>,
    pub paper: Option<bool>,
    pub early_voting: Option<bool>,
}

impl Default for VotingChannels {
    fn default() -> Self {
        Self {
            online: Some(true),
            kiosk: None,
            telephone: None,
            paper: None,
            early_voting: None,
        }
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct ElectionType {
    pub id: String,
    pub tenant_id: Option<String>,
    pub name: Option<String>,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
}
/*
#[derive(PartialEq, Eq, Debug, Clone)]
pub struct CastVote {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub election_id: Uuid,
    pub area_id: Uuid,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub content: Option<String>,
    pub cast_ballot_signature: Vec<u8>,
    pub voter_id_string: Option<String>,
    pub election_event_id: String,
    pub ballot_id: Option<String>,
}
*/

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub alias: String,
    pub tenant_id: String,
    pub template: Value,
    pub created_by: String,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub communication_method: String,
    pub r#type: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Application {
    pub id: String,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub tenant_id: String,
    pub election_event_id: String,
    pub area_id: Option<String>,
    pub applicant_id: String,
    pub applicant_data: Value,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub verification_type: String,
    pub status: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, Eq, PartialEq, Hash)]
pub struct AreaContest {
    pub id: String,
    pub area_id: String,
    pub contest_id: String,
}

#[derive(Debug, Serialize, Deserialize, Clone, Eq, PartialEq, Hash)]
pub struct PhoneBlacklistEntry {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub phone_e164: String,
    pub reason: Option<String>,
    pub created_at: DateTime<Local>,
    pub created_by: String,
    pub updated_at: DateTime<Local>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TallySheet {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub election_id: String,
    pub contest_id: String,
    pub area_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub reviewed_at: Option<DateTime<Local>>,
    pub reviewed_by_user_id: Option<String>,
    pub content: Option<AreaContestResults>,
    pub channel: Option<String>,
    pub deleted_at: Option<DateTime<Local>>, /* Mark as deleted when a new
                                              * version is created. */
    pub created_by_user_id: String,
    pub status: TallySheetStatus,
    pub version: i32,
    pub import_id: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct KeysCeremony {
    pub id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub tenant_id: String,
    pub election_event_id: String,
    pub trustee_ids: Vec<String>,
    pub status: Option<Value>, // KeysCeremonyStatus
    pub execution_status: Option<String>, // KeysCeremonyExecutionStatus
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub threshold: i64,
    pub name: Option<String>,
    pub settings: Option<Value>,
    pub is_default: Option<bool>,
    pub permission_label: Option<Vec<String>>,
}

impl KeysCeremony {
    pub fn is_default(&self) -> bool {
        self.is_default.clone().unwrap_or(true)
    }

    pub fn execution_status(&self) -> Result<KeysCeremonyExecutionStatus> {
        let execution_status_str =
            self.execution_status.clone().unwrap_or_default();
        KeysCeremonyExecutionStatus::from_str(&execution_status_str)
            .map_err(|err| anyhow!("{:?}", err))
    }

    pub fn status(&self) -> Result<KeysCeremonyStatus> {
        deserialize_value(self.status.clone().unwrap_or_default())
            .map_err(|err| anyhow!("{:?}", err))
    }

    /// The ceremony's settings document. Settings that cannot be read fall
    /// back to the defaults.
    pub fn settings(&self) -> KeysCeremonySettings {
        self.settings
            .clone()
            .and_then(|value| deserialize_value(value).ok())
            .unwrap_or_default()
    }

    pub fn policy(&self) -> CeremoniesPolicy {
        self.settings().policy
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize, Default)]
pub struct TallySessionConfiguration {
    pub report_content_template_id: Option<String>,
    pub contest_encryption_policy: Option<ContestEncryptionPolicy>,
    pub decoded_ballots_inclusion_policy: Option<DecodedBallotsInclusionPolicy>,
    pub delegated_voting_policy: Option<DelegatedVotingPolicy>,
    pub consolidated_report_policy: Option<ConsolidatedReportPolicy>,
    pub weighted_voting_policy: Option<WeightedVotingPolicy>,
    pub batch_anonymity_policy: Option<BatchAnonymityPolicy>,
    /// Recorded when the session is created, so that changing the event's
    /// policy later doesn't change a tally already under way. Absent on
    /// sessions created before it existed, which convert their reports.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_tally_pdf_policy"
    )]
    pub tally_pdf_policy: Option<TallyPdfPolicy>,
    /// Recorded when the session is created, so that changing the event's
    /// policy later doesn't change a tally already under way. Absent on
    /// sessions created before it existed, which render every report.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lenient_tally_reports_policy"
    )]
    pub tally_reports_policy: Option<TallyReportsPolicy>,
}

impl TallySessionConfiguration {
    pub fn get_contest_encryption_policy(&self) -> ContestEncryptionPolicy {
        self.contest_encryption_policy.clone().unwrap_or_default()
    }
    pub fn get_delegated_voting_policy(&self) -> DelegatedVotingPolicy {
        self.delegated_voting_policy.clone().unwrap_or_default()
    }
    pub fn get_weighted_voting_policy(&self) -> WeightedVotingPolicy {
        self.weighted_voting_policy.clone().unwrap_or_default()
    }
    pub fn get_decoded_ballots_policy(&self) -> DecodedBallotsInclusionPolicy {
        self.decoded_ballots_inclusion_policy
            .clone()
            .unwrap_or_default()
    }
    pub fn get_consolidated_report_policy(&self) -> ConsolidatedReportPolicy {
        self.consolidated_report_policy.clone().unwrap_or_default()
    }
    pub fn get_batch_anonymity_policy(&self) -> BatchAnonymityPolicy {
        self.batch_anonymity_policy.clone().unwrap_or_default()
    }
    pub fn get_tally_pdf_policy(&self) -> TallyPdfPolicy {
        self.tally_pdf_policy.clone().unwrap_or_default()
    }
    pub fn get_tally_reports_policy(&self) -> TallyReportsPolicy {
        self.tally_reports_policy.clone().unwrap_or_default()
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TallySession {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub election_ids: Option<Vec<String>>,
    pub area_ids: Option<Vec<String>>,
    pub is_execution_completed: bool,
    pub keys_ceremony_id: String,
    pub execution_status: Option<String>,
    pub threshold: i64,
    pub configuration: Option<TallySessionConfiguration>,
    pub tally_type: Option<String>,
    pub permission_label: Option<Vec<String>>,
}
#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TallySessionContestAnnotations {
    pub elegible_voters: u64,
    pub ballots_without_voter: u64,
    pub casted_ballots: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub votes_by_channel: Option<VotesByChannel>,
    /// Which of the contest area's `VOTE_WEIGHT_BATCHES` batches were actually
    /// posted, as a bitmask over the offset from `session_id`. Only
    /// `VOTERS_WEIGHTED_VOTING` sets more than bit 0. Recorded by the ballot
    /// dump because it is the only place that knows which weights occur, and
    /// read back to decide which batches the tally must wait for -- an unset
    /// bit means "no such batch", which is otherwise indistinguishable from
    /// "that batch has not been mixed yet" and would hang the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_bit_mask: Option<u32>,
    /// Hex SHA-512 seal hash of the ballot box the tally checked and counted
    /// (VOTE-FREEZE). Absent when the event doesn't seal ballot boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ballot_box_seal_hash: Option<String>,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TallySessionContest {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub area_id: String,
    pub contest_id: Option<String>,
    pub session_id: i32,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub tally_session_id: String,
    pub election_id: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TallySessionExecution {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: String,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub current_message_id: i32,
    pub tally_session_id: String,
    pub session_ids: Option<Vec<i32>>,
    pub status: Option<Value>,
    pub results_event_id: Option<String>,
    pub documents: Option<Value>,
    pub run_reason: Option<String>,
}

impl TallySessionExecution {
    /// The reason this execution was created. Rows written before the column
    /// existed hold `NULL`, and an unrecognised value means a newer writer this
    /// build doesn't know about; both read as `NORMAL`, which only advances the
    /// tally with unprocessed board messages and so is the safe reading.
    pub fn run_reason(&self) -> TallyRunReason {
        self.run_reason
            .as_deref()
            .and_then(|value| value.parse::<TallyRunReason>().ok())
            .unwrap_or_default()
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct TasksExecution {
    pub id: String,
    pub tenant_id: String,
    pub election_event_id: Option<String>,
    pub name: String,
    pub task_type: String,
    pub execution_status: String,
    pub created_at: DateTime<Local>,
    pub start_at: Option<DateTime<Local>>,
    pub end_at: Option<DateTime<Local>>,
    pub annotations: Option<Value>,
    pub labels: Option<Value>,
    pub logs: Option<Value>,
    pub executed_by_user: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Trustee {
    pub id: String,
    /// Ed25519 verifying key the trustee signs board messages with, base64 of
    /// the raw 32 key bytes.
    pub public_key: Option<String>,
    /// ElGamal public key the other trustees encrypt this trustee's DKG shares
    /// to, base64 of the canonical group element bytes.
    pub share_encryption_public_key: Option<String>,
    pub name: Option<String>,
    pub created_at: Option<DateTime<Local>>,
    pub last_updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub tenant_id: String,
}

#[derive(PartialEq, Eq, Debug, Clone, Serialize, Deserialize)]
pub struct Tenant {
    pub id: String,
    pub slug: String,
    pub created_at: Option<DateTime<Local>>,
    pub updated_at: Option<DateTime<Local>>,
    pub labels: Option<Value>,
    pub annotations: Option<Value>,
    pub is_active: bool,
    pub voting_channels: Option<Value>,
    pub settings: Option<Value>,
    pub test: Option<i32>,
}

#[cfg(test)]
mod tally_session_configuration_tests {
    use super::*;

    #[test]
    fn batch_anonymity_policy_defaults_to_warn_for_sessions_without_it() {
        let configuration: TallySessionConfiguration =
            serde_json::from_value(serde_json::json!({
                "contest_encryption_policy": "single-contest"
            }))
            .unwrap();
        assert_eq!(configuration.batch_anonymity_policy, None);
        assert_eq!(
            configuration.get_batch_anonymity_policy(),
            BatchAnonymityPolicy::WARN
        );

        let configuration: TallySessionConfiguration =
            serde_json::from_value(serde_json::json!({
                "batch_anonymity_policy": "refuse"
            }))
            .unwrap();
        assert_eq!(
            configuration.get_batch_anonymity_policy(),
            BatchAnonymityPolicy::REFUSE
        );
    }

    #[test]
    fn sessions_without_a_known_tally_policy_render_and_convert_every_report() {
        for configuration in [
            serde_json::json!({"contest_encryption_policy": "single-contest"}),
            serde_json::json!({
                "tally_pdf_policy": "a-newer-policy",
                "tally_reports_policy": "a-newer-policy"
            }),
        ] {
            let configuration: TallySessionConfiguration =
                serde_json::from_value(configuration).unwrap();
            assert_eq!(
                configuration.get_tally_pdf_policy(),
                TallyPdfPolicy::ENABLED
            );
            assert_eq!(
                configuration.get_tally_reports_policy(),
                TallyReportsPolicy::ALL
            );
        }
        let unset =
            serde_json::to_value(TallySessionConfiguration::default()).unwrap();
        assert!(unset.get("tally_pdf_policy").is_none());
        assert!(unset.get("tally_reports_policy").is_none());
    }

    #[test]
    fn a_session_keeps_its_tally_policies() {
        let value = serde_json::to_value(TallySessionConfiguration {
            tally_pdf_policy: Some(TallyPdfPolicy::DISABLED),
            tally_reports_policy: Some(TallyReportsPolicy::NO_AREA_REPORTS),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(value["tally_pdf_policy"], "disabled");
        assert_eq!(value["tally_reports_policy"], "no-area-reports");
        let configuration: TallySessionConfiguration =
            serde_json::from_value(value).unwrap();
        assert_eq!(
            configuration.get_tally_pdf_policy(),
            TallyPdfPolicy::DISABLED
        );
        assert_eq!(
            configuration.get_tally_reports_policy(),
            TallyReportsPolicy::NO_AREA_REPORTS
        );
    }
}

#[cfg(test)]
mod tally_session_contest_annotations_tests {
    use super::*;

    #[test]
    fn distinguishes_legacy_missing_channels_from_a_current_empty_breakdown() {
        let legacy: TallySessionContestAnnotations =
            serde_json::from_value(serde_json::json!({
                "elegible_voters": 0,
                "ballots_without_voter": 0,
                "casted_ballots": 0
            }))
            .unwrap();
        assert_eq!(legacy.votes_by_channel, None);
        assert_eq!(legacy.ballot_box_seal_hash, None);

        let current = TallySessionContestAnnotations {
            elegible_voters: 0,
            ballots_without_voter: 0,
            casted_ballots: 0,
            votes_by_channel: Some(VotesByChannel::new()),
            weight_bit_mask: None,
            ballot_box_seal_hash: None,
        };
        let serialized = serde_json::to_value(current).unwrap();
        assert_eq!(serialized["votes_by_channel"], serde_json::json!({}));
        assert!(serialized.get("ballot_box_seal_hash").is_none());
    }
}

#[cfg(test)]
mod tally_session_execution_run_reason_tests {
    use super::*;

    fn execution_with_run_reason(
        run_reason: Option<&str>,
    ) -> TallySessionExecution {
        TallySessionExecution {
            id: "id".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            current_message_id: 0,
            tally_session_id: "session".to_string(),
            session_ids: None,
            status: None,
            results_event_id: None,
            documents: None,
            run_reason: run_reason.map(|value| value.to_string()),
        }
    }

    #[test]
    fn reads_each_known_reason() {
        assert_eq!(
            execution_with_run_reason(Some("NORMAL")).run_reason(),
            TallyRunReason::NORMAL
        );
        assert_eq!(
            execution_with_run_reason(Some("RECOUNT")).run_reason(),
            TallyRunReason::RECOUNT
        );
        assert_eq!(
            execution_with_run_reason(Some("TIE_BREAK_RERUN")).run_reason(),
            TallyRunReason::TIE_BREAK_RERUN
        );
    }

    // Rows written before the column existed must not be mistaken for a
    // recount: replaying the last board message on every tick would rebuild
    // results for every historical session on the first tally after upgrade.
    #[test]
    fn treats_a_missing_reason_as_normal() {
        assert_eq!(
            execution_with_run_reason(None).run_reason(),
            TallyRunReason::NORMAL
        );
    }

    #[test]
    fn treats_an_unrecognised_reason_as_normal() {
        assert_eq!(
            execution_with_run_reason(Some("SOMETHING_NEWER")).run_reason(),
            TallyRunReason::NORMAL
        );
        assert_eq!(
            execution_with_run_reason(Some("")).run_reason(),
            TallyRunReason::NORMAL
        );
        // Casing is significant: the column stores the enum's own Display form.
        assert_eq!(
            execution_with_run_reason(Some("recount")).run_reason(),
            TallyRunReason::NORMAL
        );
    }

    #[test]
    fn round_trips_through_the_stored_string_form() {
        for reason in [
            TallyRunReason::NORMAL,
            TallyRunReason::RECOUNT,
            TallyRunReason::TIE_BREAK_RERUN,
        ] {
            let stored = reason.to_string();
            assert_eq!(
                execution_with_run_reason(Some(&stored)).run_reason(),
                reason
            );
        }
    }
}
