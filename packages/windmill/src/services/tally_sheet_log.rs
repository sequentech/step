// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries of tally sheets. The paper counts they add to a tally
//! live in the database, so each entry names the sheets by the hash of their
//! content: publishing and unpublishing a sheet, and the published sheets a
//! tally counts. Sheets are created and deleted straight through Hasura and
//! have no entry then; the tally entry still records what was counted.
//!
//! An entry is queued once its change is committed. The log worker builds it
//! and signs it with the election event's system key; whoever made the change
//! is named in its body.

use crate::services::celery_app::get_celery_app;
use crate::tasks::electoral_log::{
    enqueue_electoral_log_event, LogEventBody, LogEventInput, LogMessageType,
};
use anyhow::{Context, Result};
use sequent_core::types::hasura::core::TallySheet;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// A tally sheet as an entry names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LoggedTallySheet {
    pub id: String,
    pub election_id: String,
    pub area_id: String,
    pub contest_id: String,
    pub channel: Option<String>,
    /// Hash of the counts, `None` for a sheet without content.
    pub content_sha256: Option<String>,
}

/// The same counts always serialize the same way: object keys are sorted.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> = map
                .into_iter()
                .map(|(key, value)| (key, sorted(value)))
                .collect();
            Value::Object(ordered.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

impl LoggedTallySheet {
    pub fn new(sheet: &TallySheet) -> Result<Self> {
        let content_sha256 = sheet
            .content
            .as_ref()
            .map(|content| -> Result<String> {
                let bytes = serde_json::to_vec(&sorted(serde_json::to_value(content)?))?;
                Ok(hex::encode(Sha256::digest(bytes)))
            })
            .transpose()
            .context("Failed to hash the tally sheet content")?;
        Ok(Self {
            id: sheet.id.clone(),
            election_id: sheet.election_id.clone(),
            area_id: sheet.area_id.clone(),
            contest_id: sheet.contest_id.clone(),
            channel: sheet.channel.clone(),
            content_sha256,
        })
    }

    pub fn all<'a>(sheets: impl IntoIterator<Item = &'a TallySheet>) -> Result<Vec<Self>> {
        sheets.into_iter().map(Self::new).collect()
    }
}

/// What happened to tally sheets, as an entry records it.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TallySheetChange<'a> {
    TallySheetPublished {
        sheet: LoggedTallySheet,
    },
    TallySheetUnpublished {
        sheet: LoggedTallySheet,
    },
    TallySheetsCounted {
        tally_session_id: &'a str,
        sheets: Vec<LoggedTallySheet>,
    },
}

impl TallySheetChange<'_> {
    fn event_type(&self) -> &'static str {
        match self {
            Self::TallySheetPublished { .. } => "TALLY_SHEET_PUBLISH: ADMIN_PORTAL",
            Self::TallySheetUnpublished { .. } => "TALLY_SHEET_UNPUBLISH: ADMIN_PORTAL",
            Self::TallySheetsCounted { .. } => "TALLY_SHEETS_COUNTED: TALLY",
        }
    }
}

/// Who made the change. A tally session records only the username of whoever
/// started it.
#[derive(Debug, Serialize)]
pub struct Initiator {
    pub user_id: Option<String>,
    pub username: Option<String>,
}

#[derive(Serialize)]
struct TallySheetBody<'a> {
    #[serde(flatten)]
    change: &'a TallySheetChange<'a>,
    initiated_by: &'a Initiator,
}

/// The queued event of a tally-sheet entry.
pub fn tally_sheet_event(
    tenant_id: &str,
    election_event_id: &str,
    initiator: &Initiator,
    change: &TallySheetChange<'_>,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&TallySheetBody {
        change,
        initiated_by: initiator,
    })
    .context("Failed to serialize tally-sheet electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(change.event_type().to_string()),
        user_id: initiator.user_id.clone(),
        username: initiator.username.clone(),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
        attempts: 0,
        retry_at: None,
    })
}

/// Sends a committed change's entry to the electoral-log queue.
pub async fn enqueue_tally_sheet_event(event: LogEventInput) -> Result<()> {
    get_celery_app()
        .await
        .send_task(enqueue_electoral_log_event::new(event))
        .await
        .context("Failed to queue the electoral-log event")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn counts_are_hashed_independently_of_key_order() {
        assert_eq!(
            sorted(json!({"b": {"d": 1, "c": 2}, "a": [3]})).to_string(),
            r#"{"a":[3],"b":{"c":2,"d":1}}"#
        );
    }

    #[test]
    fn an_entry_names_who_counted_which_sheets() {
        let initiator = Initiator {
            user_id: None,
            username: Some("admin".to_string()),
        };
        let event = tally_sheet_event(
            "tenant",
            "event",
            &initiator,
            &TallySheetChange::TallySheetsCounted {
                tally_session_id: "session",
                sheets: vec![],
            },
        )
        .unwrap();

        let body: Value = serde_json::from_str(&event.body.as_raw()).unwrap();
        assert_eq!(body["action"], "tally_sheets_counted");
        assert_eq!(body["tally_session_id"], "session");
        assert_eq!(body["initiated_by"]["username"], "admin");
    }
}
