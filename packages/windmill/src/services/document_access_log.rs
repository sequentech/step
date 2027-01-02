// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries of who downloaded a document of an election event.
//!
//! What they download cannot be taken back, so the entry is queued before the
//! download link is returned, and no link is returned if it cannot be. The log
//! worker builds the entry and signs it with the election event's system key;
//! the admin is named in its body.

use crate::services::celery_app::get_celery_app;
use crate::tasks::electoral_log::{
    enqueue_electoral_log_event, LogEventBody, LogEventInput, LogMessageType,
};
use anyhow::{Context, Result};
use serde::Serialize;
use tracing::instrument;

const DOWNLOAD_EVENT_TYPE: &str = "DOCUMENT_DOWNLOAD: ADMIN_PORTAL";

#[derive(Serialize)]
struct Initiator<'a> {
    user_id: &'a str,
    username: Option<&'a str>,
}

#[derive(Serialize)]
struct DocumentAccessBody<'a> {
    action: &'a str,
    document_id: &'a str,
    initiated_by: Initiator<'a>,
}

/// The queued event of a download. The entry names the document by id only:
/// its name can carry personal data and the log cannot be erased.
pub fn document_download_event(
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    user_id: &str,
    username: Option<&str>,
) -> Result<LogEventInput> {
    let body = serde_json::to_string(&DocumentAccessBody {
        action: "download",
        document_id,
        initiated_by: Initiator { user_id, username },
    })
    .context("Failed to serialize document-access electoral-log details")?;
    Ok(LogEventInput {
        election_event_id: election_event_id.to_string(),
        message_type: LogMessageType::KeycloakEvent(DOWNLOAD_EVENT_TYPE.to_string()),
        user_id: Some(user_id.to_string()),
        username: username.map(str::to_string),
        tenant_id: tenant_id.to_string(),
        body: LogEventBody::Plain(body),
        attempts: 0,
        retry_at: None,
    })
}

/// Sends a download's entry to the electoral-log queue.
#[instrument(skip_all, err)]
pub async fn record_document_download(
    tenant_id: &str,
    election_event_id: &str,
    document_id: &str,
    user_id: &str,
    username: Option<&str>,
) -> Result<()> {
    let event =
        document_download_event(tenant_id, election_event_id, document_id, user_id, username)?;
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

    #[test]
    fn a_download_entry_names_the_admin_and_the_document() {
        let event =
            document_download_event("tenant", "event", "document", "admin-id", Some("admin"))
                .unwrap();

        assert_eq!(event.user_id.as_deref(), Some("admin-id"));
        assert_eq!(event.election_event_id, "event");
        let body: serde_json::Value = serde_json::from_str(&event.body.as_raw()).unwrap();
        assert_eq!(body["action"], "download");
        assert_eq!(body["document_id"], "document");
        assert_eq!(body["initiated_by"]["username"], "admin");
    }
}
