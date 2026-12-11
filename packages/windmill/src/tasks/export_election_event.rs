// SPDX-FileCopyrightText: 2024 Felix Robles <felix@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::database::get_hasura_pool;
use crate::services::export::export_election_event::process_export_zip;
use crate::services::tasks_execution::*;
use crate::types::error::{Error, Result};
use anyhow::Context;
use celery::error::TaskError;
use deadpool_postgres::Client as DbClient;
use sequent_core::types::hasura::core::TasksExecution;
use serde::{Deserialize, Serialize};
use tracing::{event, instrument, Level};

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ExportOptions {
    pub password: Option<String>,
    pub is_encrypted: bool,
    pub include_voters: bool,
    pub activity_logs: bool,
    pub bulletin_board: bool,
    pub publications: bool,
    pub s3_files: bool,
    pub scheduled_events: bool,
    pub reports: bool,
    pub applications: bool,
    pub tally: bool,
}

impl ExportOptions {
    /// The export holds the protocol manager signing keys of the event's boards.
    pub fn includes_protocol_manager_keys(&self) -> bool {
        self.bulletin_board || self.activity_logs || self.publications
    }

    /// The export holds data that must not leave the platform unencrypted,
    /// whether or not the admin asked for a password.
    pub fn requires_encryption(&self) -> bool {
        self.includes_protocol_manager_keys() || self.reports || self.applications
    }
}

#[instrument(err)]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task(max_retries = 0)]
pub async fn export_election_event(
    tenant_id: String,
    election_event_id: String,
    export_config: ExportOptions,
    document_id: String,
    task_execution: TasksExecution,
) -> Result<()> {
    let mut hasura_db_client: DbClient = match get_hasura_pool().await.get().await {
        Ok(client) => client,
        Err(err) => {
            let err_str = format!("Failed to get Hasura DB pool: {err:?}");
            if let Err(err) = update_fail(&task_execution, &err_str).await {
                event!(
                    Level::ERROR,
                    "Failed to update task execution status to FAILED: {:?}",
                    err
                );
            }
            return Err(Error::String(err_str));
        }
    };

    let hasura_transaction = match hasura_db_client.transaction().await {
        Ok(transaction) => transaction,
        Err(err) => {
            let err_str = format!("Failed to start Hasura transaction: {err:?}");
            if let Err(err) = update_fail(&task_execution, &err_str).await {
                event!(
                    Level::ERROR,
                    "Failed to update task execution status to FAILED: {:?}",
                    err
                );
            }
            return Err(Error::String(err_str));
        }
    };

    // Process the export
    match process_export_zip(&tenant_id, &election_event_id, &document_id, export_config).await {
        Ok(_) => (),
        Err(err) => {
            let err_str = format!("Failed to export election event data: {err:?}");
            if let Err(update_err) = update_fail(&task_execution, &err_str).await {
                event!(
                    Level::ERROR,
                    "Failed to update task execution status to FAILED: {:?}",
                    update_err
                );
            }
            return Err(Error::String(err_str));
        }
    }

    match hasura_transaction.commit().await {
        Ok(_) => (),
        Err(err) => {
            let err_str = format!("Commit failed: {err:?}");
            if let Err(err) = update_fail(&task_execution, &err_str).await {
                event!(
                    Level::ERROR,
                    "Failed to update task execution status to FAILED: {:?}",
                    err
                );
            }
            return Err(Error::String(err_str));
        }
    };

    update_complete(&task_execution, Some(document_id.to_string()))
        .await
        .context("Failed to update task execution status to COMPLETED")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_export_with_protocol_manager_keys_requires_encryption() {
        let options = [
            ExportOptions {
                bulletin_board: true,
                ..ExportOptions::default()
            },
            ExportOptions {
                activity_logs: true,
                ..ExportOptions::default()
            },
            ExportOptions {
                publications: true,
                ..ExportOptions::default()
            },
        ];
        for config in options {
            assert!(config.includes_protocol_manager_keys(), "{config:?}");
            assert!(config.requires_encryption(), "{config:?}");
        }
    }

    #[test]
    fn reports_and_applications_require_encryption_without_keys() {
        for config in [
            ExportOptions {
                reports: true,
                ..ExportOptions::default()
            },
            ExportOptions {
                applications: true,
                ..ExportOptions::default()
            },
        ] {
            assert!(!config.includes_protocol_manager_keys(), "{config:?}");
            assert!(config.requires_encryption(), "{config:?}");
        }
    }

    #[test]
    fn plain_exports_do_not_require_encryption() {
        let config = ExportOptions {
            scheduled_events: true,
            tally: true,
            ..ExportOptions::default()
        };
        assert!(!config.includes_protocol_manager_keys());
        assert!(!config.requires_encryption());
    }
}
