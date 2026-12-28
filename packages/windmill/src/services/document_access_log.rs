// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Electoral-log entries of who read a document's password or downloaded a
//! document of an election event.
//!
//! What they open cannot be taken back, so [`release_recorded`] stores an entry
//! in the electoral-log outbox before the password or the download link is
//! returned, and nothing is returned if it cannot be stored. The log worker builds the
//! entry and signs it with the election event's system key; the admin is
//! named in its body.

use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::electoral_log_outbox::{dispatch_log_event, store_log_event};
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

/// Records an access and hands `secret` back only once its entry is stored and
/// the transaction committed. On any failure the secret is dropped. A document
/// of no election event has no electoral log to write to.
#[instrument(skip_all, err)]
pub async fn release_recorded<T>(
    transaction: Transaction<'_>,
    tenant_id: &str,
    election_event_id: Option<&str>,
    document_id: &str,
    action: DocumentAccessAction,
    admin: &ElectoralLogAdminContext,
    secret: T,
) -> Result<T> {
    let log_event = match election_event_id {
        Some(election_event_id) => {
            let input =
                document_access_event(tenant_id, election_event_id, document_id, action, admin)?;
            Some(
                store_log_event(
                    &transaction,
                    &Uuid::parse_str(tenant_id).context("Invalid tenant id")?,
                    &Uuid::parse_str(election_event_id).context("Invalid election event id")?,
                    input,
                )
                .await?,
            )
        }
        None => None,
    };
    transaction
        .commit()
        .await
        .context("Failed to commit the document-access entry")?;
    if let Some(log_event) = log_event {
        dispatch_log_event(log_event);
    }
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::database::generate_hasura_pool;

    fn admin() -> ElectoralLogAdminContext {
        ElectoralLogAdminContext {
            user_id: "admin-id".to_string(),
            username: Some("admin".to_string()),
            authorized_election_ids: None,
            area_id: None,
        }
    }

    /// Everything runs in a transaction that is rolled back; the transaction
    /// `release_recorded` commits is a savepoint of it.
    #[tokio::test]
    #[ignore = "requires the PostgreSQL server named by HASURA_DB__*"]
    async fn a_secret_is_released_only_once_its_entry_is_stored() -> Result<()> {
        let pool = generate_hasura_pool().await?;
        let mut client = pool.get().await?;
        let mut outer = client.transaction().await?;
        outer
            .batch_execute(
                "CREATE SCHEMA IF NOT EXISTS sequent_backend;
                 CREATE TABLE IF NOT EXISTS sequent_backend.electoral_log_outbox (
                     id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
                     tenant_id UUID NOT NULL,
                     election_event_id UUID NOT NULL,
                     input JSONB NOT NULL,
                     created_at TIMESTAMPTZ NOT NULL DEFAULT now()
                 )",
            )
            .await?;
        let tenant = Uuid::new_v4();
        let tenant_id = tenant.to_string();
        let event_id = Uuid::new_v4().to_string();
        let count = "SELECT count(*) FROM sequent_backend.electoral_log_outbox
                     WHERE tenant_id = $1";

        let released = release_recorded(
            outer.transaction().await?,
            &tenant_id,
            Some(&event_id),
            "document",
            DocumentAccessAction::PasswordRead,
            &admin(),
            "secret",
        )
        .await?;
        assert_eq!(released, "secret");
        assert_eq!(
            outer.query_one(count, &[&tenant]).await?.get::<_, i64>(0),
            1
        );

        outer
            .batch_execute(
                "ALTER TABLE sequent_backend.electoral_log_outbox
                 ADD CONSTRAINT refuse_new_entries CHECK (false) NOT VALID",
            )
            .await?;
        let refused = release_recorded(
            outer.transaction().await?,
            &tenant_id,
            Some(&event_id),
            "document",
            DocumentAccessAction::Download,
            &admin(),
            "secret",
        )
        .await;
        assert!(refused.is_err());
        assert_eq!(
            outer.query_one(count, &[&tenant]).await?.get::<_, i64>(0),
            1
        );

        // No election event, no electoral log: nothing to refuse.
        let released = release_recorded(
            outer.transaction().await?,
            &tenant_id,
            None,
            "document",
            DocumentAccessAction::Download,
            &admin(),
            "secret",
        )
        .await?;
        assert_eq!(released, "secret");

        outer.rollback().await?;
        Ok(())
    }

    #[test]
    fn an_access_entry_names_the_admin_and_the_document() {
        let admin = admin();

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
