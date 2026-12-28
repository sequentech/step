// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries of who read a document's password or downloaded a
//! document of an election event.
//!
//! What they open cannot be taken back, so an entry is stored in the
//! electoral-log outbox before the password or the download link is returned,
//! and nothing is returned if it cannot be stored. The log worker builds the
//! entry and signs it with the election event's system key; the admin is
//! named in its body.

use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::electoral_log_outbox::{store_log_event, PendingLogEvent};
use crate::tasks::electoral_log::{LogEventBody, LogEventInput, LogMessageType};
use anyhow::{Context, Result};
use deadpool_postgres::Transaction;
use serde::Serialize;
use tracing::instrument;
use uuid::Uuid;

/// How an admin opened a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentAccessAction {
    PasswordRead,
    Download,
}

impl DocumentAccessAction {
    fn event_type(self) -> &'static str {
        match self {
            Self::PasswordRead => "DOCUMENT_PASSWORD_READ: ADMIN_PORTAL",
            Self::Download => "DOCUMENT_DOWNLOAD: ADMIN_PORTAL",
        }
    }
}

#[derive(Serialize)]
struct Initiator<'a> {
    user_id: &'a str,
    username: Option<&'a str>,
}

#[derive(Serialize)]
struct DocumentAccessBody<'a> {
    action: DocumentAccessAction,
    document_id: &'a str,
    initiated_by: Initiator<'a>,
}

/// The queued event of a document access. The entry names the document by id
/// only: its name can carry personal data and the log cannot be erased.
pub fn document_access_event(
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    action: DocumentAccessAction,
    admin: &ElectoralLogAdminContext,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&DocumentAccessBody {
        action,
        document_id,
        initiated_by: Initiator {
            user_id: &admin.user_id,
            username: admin.username.as_deref(),
        },
    })
    .context("Failed to serialize document-access electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(action.event_type().to_string()),
        user_id: Some(admin.user_id.clone()),
        username: admin.username.clone(),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
    })
}

/// Stores a document-access entry in the electoral-log outbox, in the
/// caller's transaction. Dispatch it once that commits, and return what the
/// admin asked for only after that.
#[instrument(skip_all, err)]
pub async fn store_document_access(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    action: DocumentAccessAction,
    admin: &ElectoralLogAdminContext,
) -> Result<PendingLogEvent> {
    let input = document_access_event(tenant_id, election_event_id, document_id, action, admin)?;
    store_log_event(
        transaction,
        &Uuid::parse_str(tenant_id).context("Invalid tenant id")?,
        &Uuid::parse_str(election_event_id).context("Invalid election event id")?,
        input,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_access_entry_names_the_admin_and_the_document() {
        let admin = ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        };

        for (action, event_type, name) in [
            (
                DocumentAccessAction::PasswordRead,
                "DOCUMENT_PASSWORD_READ: ADMIN_PORTAL",
                "password_read",
            ),
            (
                DocumentAccessAction::Download,
                "DOCUMENT_DOWNLOAD: ADMIN_PORTAL",
                "download",
            ),
        ] {
            let event =
                document_access_event("tenant", "event", "document", action, &admin).unwrap();

            assert_eq!(
                event.message_type,
                LogMessageType::KeycloakEvent(event_type.to_string())
            );
            assert_eq!(event.user_id.as_deref(), Some("admin-id"));
            let body: serde_json::Value = serde_json::from_str(&event.body.as_raw()).unwrap();
            assert_eq!(body["action"], name);
            assert_eq!(body["document_id"], "document");
            assert_eq!(body["initiated_by"]["username"], "admin");
        }
    }
}
