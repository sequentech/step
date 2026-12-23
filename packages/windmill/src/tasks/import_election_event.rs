// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::maintenance::vacuum_analyze_direct;
use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::import::import_users::ImportUsersPrivileges;
use crate::services::providers::transactions_provider::provide_hasura_transaction;
use crate::services::task_password::read_task_password;
use crate::services::tasks_execution::{update_complete, update_fail};
use crate::{
    services::import::import_election_event::{self as import_election_event_service},
    types::error::Result,
};
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use sequent_core::types::hasura::core::TasksExecution;
use sequent_core::types::secret::SecretString;
use serde::{Deserialize, Serialize};
use tracing::{event, info, instrument, Level};

#[derive(Deserialize, Debug, Clone, Serialize)]
pub struct ImportElectionEventBody {
    pub tenant_id: String,
    pub document_id: String,
    /// The import password, as the request sends it. Never serialized, so it
    /// can't reach the task message: harvest stores it in the vault and sends
    /// its secret id as the task's `password_secret_id` instead.
    #[serde(default, skip_serializing)]
    pub password: Option<SecretString>,
    pub check_only: Option<bool>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub may_write_secret_attributes: bool,
    #[serde(default)]
    pub secret_write_initiator: Option<ElectoralLogAdminContext>,
    /// What the importing user may grant through the voters file, derived by
    /// the server from that user's permissions.
    #[serde(default)]
    pub privileges: ImportUsersPrivileges,
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task]
pub async fn import_election_event(
    object: ImportElectionEventBody,
    election_event_id: String,
    tenant_id: String,
    task_execution: TasksExecution,
    password_secret_id: Option<String>,
) -> Result<()> {
    let result = provide_hasura_transaction(|hasura_transaction| {
        let mut object = object.clone();
        let tenant_id = tenant_id.clone();
        let election_event_id = election_event_id.clone();
        let task_execution_id = task_execution.id.clone();
        let password_secret_id = password_secret_id.clone();

        Box::pin(async move {
            if let Some(secret_id) = password_secret_id {
                object.password = Some(
                    read_task_password(
                        hasura_transaction,
                        &tenant_id,
                        &task_execution_id,
                        &secret_id,
                    )
                    .await?,
                );
            }
            import_election_event_service::process_document(
                hasura_transaction,
                object,
                election_event_id,
                tenant_id,
            )
            .await
        })
    })
    .await;

    match &result {
        Ok(_) => {
            // Execute database maintenance
            info!("Performing mainteinance after election event import.");
            vacuum_analyze_direct().await?;
            let _ = update_complete(&task_execution, Some(object.document_id.clone())).await;
            Ok(())
        }
        Err(error) => {
            let err_str = format!("Error processing election event document: {error:#}");
            let _ = update_fail(&task_execution, &err_str).await;
            Err(err_str.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ImportElectionEventBody;

    #[test]
    fn the_request_password_never_reaches_the_task_message() {
        let body: ImportElectionEventBody = serde_json::from_value(serde_json::json!({
            "tenant_id": "tenant-id",
            "document_id": "document-id",
            "password": "the-password",
        }))
        .expect("the request body parses");
        assert_eq!(
            Some("the-password"),
            body.password
                .as_ref()
                .map(|password| password.expose_secret())
        );

        let message = serde_json::to_string(&body).expect("the body serializes");
        assert!(!message.contains("the-password"), "{message}");
        assert!(!message.contains("\"password\""), "{message}");
        let parsed: ImportElectionEventBody =
            serde_json::from_str(&message).expect("the task parses its message");
        assert!(parsed.password.is_none());
    }
}
