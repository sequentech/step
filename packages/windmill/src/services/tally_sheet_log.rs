// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries of tally sheets. The paper counts they add to a tally
//! live in the database, so each entry names the sheets by the hash of their
//! content: creating and reviewing a sheet or an import, and the approved
//! sheets a tally counts.
//!
//! An entry is stored in the electoral-log outbox in the transaction of the
//! change it records. The log worker builds it and signs it with the election
//! event's system key; the admin is named in its body.

use crate::services::ceremonies::tally_ceremony::{
    EXECUTER_USERNAME_ANNOTATION, EXECUTER_USER_ID_ANNOTATION,
};
use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::electoral_log_outbox::{
    dispatch_log_event, store_log_event, Dispatch, PendingLogEvent,
};
use crate::services::tally_sheet_import::hash::hash_area_contest_results;
use crate::tasks::electoral_log::{LogEventBody, LogEventInput, LogMessageType};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use sequent_core::types::hasura::core::TallySheet;
use sequent_core::types::tally_sheet_import::{TallySheetImport, TallySheetImportReviewDecision};
use sequent_core::types::tally_sheets::TallySheetStatus;
use serde::Serialize;
use serde_json::Value;
use tracing::{debug, instrument};
use uuid::Uuid;

/// A tally sheet as an entry names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LoggedTallySheet {
    pub id: String,
    pub election_id: String,
    pub area_id: String,
    pub contest_id: String,
    pub channel: Option<String>,
    pub version: i32,
    pub status: TallySheetStatus,
    /// Hash of the counts, `None` for a sheet without content.
    pub content_sha256: Option<String>,
}

impl LoggedTallySheet {
    pub fn new(sheet: &TallySheet) -> Result<Self> {
        Ok(Self {
            id: sheet.id.clone(),
            election_id: sheet.election_id.clone(),
            area_id: sheet.area_id.clone(),
            contest_id: sheet.contest_id.clone(),
            channel: sheet.channel.clone(),
            version: sheet.version,
            status: sheet.status.clone(),
            content_sha256: sheet
                .content
                .as_ref()
                .map(hash_area_contest_results)
                .transpose()
                .context("Failed to hash the tally sheet content")?,
        })
    }

    pub fn all<'a>(sheets: impl IntoIterator<Item = &'a TallySheet>) -> Result<Vec<Self>> {
        sheets.into_iter().map(Self::new).collect()
    }
}

/// A version of a ballot box that approving another one removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SupersededTallySheet {
    pub id: String,
    pub version: i32,
}

/// What happened to tally sheets, as an entry records it.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TallySheetChange<'a> {
    TallySheetCreated {
        sheet: LoggedTallySheet,
    },
    TallySheetReviewed {
        sheet: LoggedTallySheet,
        superseded: Vec<SupersededTallySheet>,
    },
    TallySheetImportCreated {
        #[serde(flatten)]
        import: LoggedImport<'a>,
        sheets: Vec<LoggedTallySheet>,
    },
    TallySheetImportReviewed {
        #[serde(flatten)]
        import: LoggedImport<'a>,
        decision: TallySheetImportReviewDecision,
        sheets: Vec<LoggedTallySheet>,
        superseded: Vec<SupersededTallySheet>,
    },
    TallySheetsCounted {
        tally_session_id: &'a str,
        sheets: Vec<LoggedTallySheet>,
    },
}

impl TallySheetChange<'_> {
    fn event_type(&self) -> &'static str {
        match self {
            Self::TallySheetCreated { .. } => "TALLY_SHEET_CREATE: ADMIN_PORTAL",
            Self::TallySheetReviewed { .. } => "TALLY_SHEET_REVIEW: ADMIN_PORTAL",
            Self::TallySheetImportCreated { .. } => "TALLY_SHEET_IMPORT_CREATE: ADMIN_PORTAL",
            Self::TallySheetImportReviewed { .. } => "TALLY_SHEET_IMPORT_REVIEW: ADMIN_PORTAL",
            Self::TallySheetsCounted { .. } => "TALLY_SHEETS_COUNTED: TALLY",
        }
    }
}

/// An import as an entry names it: what was uploaded and what it was
/// converted to, by hash.
#[derive(Debug, Serialize)]
pub struct LoggedImport<'a> {
    pub import_id: &'a str,
    pub import_status: String,
    pub source_document_id: &'a str,
    pub source_sha256: Option<&'a str>,
    pub canonical_csv_sha256: Option<&'a str>,
}

impl<'a> From<&'a TallySheetImport> for LoggedImport<'a> {
    fn from(import: &'a TallySheetImport) -> Self {
        Self {
            import_id: &import.id,
            import_status: import.status.to_string(),
            source_document_id: &import.source_document_id,
            source_sha256: import.source_sha256.as_deref(),
            canonical_csv_sha256: import.canonical_csv_sha256.as_deref(),
        }
    }
}

#[derive(Serialize)]
struct Initiator<'a> {
    user_id: &'a str,
    username: Option<&'a str>,
}

#[derive(Serialize)]
struct TallySheetBody<'a> {
    #[serde(flatten)]
    change: &'a TallySheetChange<'a>,
    initiated_by: Option<Initiator<'a>>,
}

/// The queued event of a tally-sheet entry. `admin` is `None` only for a tally
/// that no admin is recorded to have started.
pub fn tally_sheet_event(
    tenant_id: &str,
    election_event_id: &str,
    admin: Option<&ElectoralLogAdminContext>,
    change: &TallySheetChange<'_>,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&TallySheetBody {
        change,
        initiated_by: admin.map(|admin| Initiator {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        }),
    })
    .context("Failed to serialize tally-sheet electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(change.event_type().to_string()),
        user_id: admin.map(|admin| admin.user_id.clone()),
        username: admin.and_then(|admin| admin.username.clone()),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
    })
}

/// Stores a tally-sheet entry in the electoral-log outbox, in the change's
/// transaction. Publish it with [`dispatch_tally_sheet_event`] once that
/// commits.
#[instrument(skip_all, err)]
pub async fn store_tally_sheet_event(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    admin: Option<&ElectoralLogAdminContext>,
    change: &TallySheetChange<'_>,
) -> Result<PendingLogEvent> {
    let input = tally_sheet_event(tenant_id, election_event_id, admin, change)?;
    store_log_event(
        transaction,
        &Uuid::parse_str(tenant_id).context("Invalid tenant id")?,
        &Uuid::parse_str(election_event_id).context("Invalid election event id")?,
        input,
    )
    .await
}

/// Publishes a committed entry in the background; the relay publishes it
/// later if that is not possible now.
pub fn dispatch_tally_sheet_event(event: PendingLogEvent) {
    let outbox_id = event.id;
    if let Dispatch::LeftForRelay(reason) = dispatch_log_event(event) {
        debug!(%outbox_id, ?reason, "Electoral log event left in the outbox for the relay");
    }
}

/// The admin a tally session's annotations name as the one who ran it.
pub fn tally_executer(annotations: Option<&Value>) -> Option<ElectoralLogAdminContext> {
    let text = |key: &str| {
        annotations
            .and_then(|annotations| annotations.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    Some(ElectoralLogAdminContext {
        user_id: text(EXECUTER_USER_ID_ANNOTATION)?,
        username: text(EXECUTER_USERNAME_ANNOTATION),
        authorized_election_ids: None,
        area_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sequent_core::types::tally_sheets::AreaContestResults;

    fn sheet(total_votes: u64) -> TallySheet {
        let content: AreaContestResults = serde_json::from_value(serde_json::json!({
            "area_id": "area",
            "contest_id": "contest",
            "total_votes": total_votes,
            "candidate_results": {},
        }))
        .unwrap();
        TallySheet {
            id: "sheet".to_string(),
            tenant_id: "tenant".to_string(),
            election_event_id: "event".to_string(),
            election_id: "election".to_string(),
            contest_id: "contest".to_string(),
            area_id: "area".to_string(),
            created_at: None,
            last_updated_at: None,
            labels: None,
            annotations: None,
            reviewed_at: None,
            reviewed_by_user_id: None,
            content: Some(content),
            channel: Some("PAPER".to_string()),
            deleted_at: None,
            created_by_user_id: "creator".to_string(),
            status: TallySheetStatus::APPROVED,
            version: 2,
            import_id: None,
        }
    }

    fn body(event: &LogEventInput) -> Value {
        serde_json::from_str(&event.body.as_raw()).unwrap()
    }

    #[test]
    fn a_review_entry_names_the_admin_the_hash_and_the_superseded_versions() {
        let admin = tally_executer(Some(&serde_json::json!({
            "executer_user_id": "admin-id",
            "executer_username": "admin",
        })));
        let sheet = sheet(10);
        let event = tally_sheet_event(
            "tenant",
            "event",
            admin.as_ref(),
            &TallySheetChange::TallySheetReviewed {
                sheet: LoggedTallySheet::new(&sheet).unwrap(),
                superseded: vec![SupersededTallySheet {
                    id: "old".to_string(),
                    version: 1,
                }],
            },
        )
        .unwrap();

        assert_eq!(
            event.message_type,
            LogMessageType::KeycloakEvent("TALLY_SHEET_REVIEW: ADMIN_PORTAL".to_string())
        );
        assert_eq!(event.user_id.as_deref(), Some("admin-id"));
        let body = body(&event);
        assert_eq!(body["action"], "tally_sheet_reviewed");
        assert_eq!(body["initiated_by"]["username"], "admin");
        assert_eq!(body["superseded"][0]["version"], 1);
        assert_eq!(
            body["sheet"]["content_sha256"],
            hash_area_contest_results(sheet.content.as_ref().unwrap()).unwrap()
        );
    }

    #[test]
    fn different_counts_are_logged_with_different_hashes() {
        assert_ne!(
            LoggedTallySheet::new(&sheet(10)).unwrap().content_sha256,
            LoggedTallySheet::new(&sheet(11)).unwrap().content_sha256
        );
    }

    #[test]
    fn a_tally_without_a_recorded_admin_names_none() {
        assert!(tally_executer(None).is_none());
        let event = tally_sheet_event(
            "tenant",
            "event",
            None,
            &TallySheetChange::TallySheetsCounted {
                tally_session_id: "session",
                sheets: LoggedTallySheet::all(&[sheet(10)]).unwrap(),
            },
        )
        .unwrap();

        assert_eq!(event.user_id, None);
        assert_eq!(body(&event)["initiated_by"], Value::Null);
        assert_eq!(body(&event)["sheets"][0]["id"], "sheet");
    }
}
