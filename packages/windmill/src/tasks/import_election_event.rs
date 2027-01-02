// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

use crate::postgres::election_event::get_election_event_by_id_if_exist;
use crate::postgres::maintenance::vacuum_analyze_direct;
use crate::services::audit_log::{stage, AdminAction, AdminChange, AuditObject};
use crate::services::delete_election_event::drop_uncommitted_event_database;
use crate::services::electoral_log::ElectoralLogAdminContext;
use crate::services::import::configuration_package::PackageMember;
use crate::services::import::event_realms;
use crate::services::import::import_users::ImportUsersPrivileges;
use crate::services::import::rejection::problems_of;
use crate::services::providers::transactions_provider::provide_hasura_transaction;
use crate::services::task_audit;
use crate::services::task_password::load_task_password;
use crate::services::tasks_execution::{update_complete, update_fail, update_fail_with_problems};
use crate::tasks::audit_log_outbox::kick_audit_log_outbox;
use crate::tasks::insert_election_event::ELECTION_EVENT;
use crate::{
    services::import::import_election_event::{
        self as import_election_event_service, ImportedElectionEvent,
    },
    types::error::Result,
};
use anyhow::{anyhow, Context};
use celery::error::TaskError;
use deadpool_postgres::Transaction;
use sequent_core::services::translations::Name;
use sequent_core::types::hasura::core::{ElectionEvent, TasksExecution};
use sequent_core::types::secret::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{event, info, instrument, Level};

/// `Debug` is written by hand: it never shows the archive's password.
#[derive(Deserialize, Clone, Serialize)]
pub struct ImportElectionEventBody {
    pub tenant_id: String,
    pub document_id: String,
    /// The import password, as the request sends it. Never serialized, so it
    /// can't reach a task message: harvest stores it in the vault and sends
    /// its secret id as the task's `password_secret_id` instead.
    #[serde(default, skip_serializing)]
    pub password: Option<SecretString>,
    pub check_only: Option<bool>,
    pub sha256: Option<String>,
    #[serde(default)]
    pub may_write_secret_attributes: bool,
    #[serde(default)]
    pub secret_write_initiator: Option<ElectoralLogAdminContext>,
    /// The administrator who started the import, set by the server; the
    /// signing configuration's log entries name them.
    #[serde(default)]
    pub importer: Option<ElectoralLogAdminContext>,
    /// Whether the importer holds `messaging-config-write`, set by the
    /// server: a bundle's messaging configuration is imported only then.
    #[serde(default)]
    pub messaging_config_permission: crate::services::messaging::config::MessagingConfigPermission,
    /// What the importing user may grant through the voters file, derived by
    /// the server from that user's permissions.
    #[serde(default)]
    pub privileges: ImportUsersPrivileges,
}

impl std::fmt::Debug for ImportElectionEventBody {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ImportElectionEventBody")
            .field("tenant_id", &self.tenant_id)
            .field("document_id", &self.document_id)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("check_only", &self.check_only)
            .field("sha256", &self.sha256)
            .finish_non_exhaustive()
    }
}

/// The tenant log's entry of an imported election event: the SHA-256 of the
/// file it read, the checksum the importer declared when there was one to
/// check, and what it imported.
fn imported_entry(
    object: &ImportElectionEventBody,
    tenant_id: &str,
    election_event_id: &str,
    name: Option<&str>,
    imported: &ImportedElectionEvent,
) -> anyhow::Result<AdminChange> {
    let actor = object
        .importer
        .as_ref()
        .map(ElectoralLogAdminContext::audit_actor);
    let mut extra = task_audit::imported_document(
        &object.document_id,
        &imported.file_sha256,
        imported.declared_sha256.as_deref(),
    );
    extra["counts"] = serde_json::to_value(&imported.counts)?;
    Ok(task_audit::change(
        actor,
        task_audit::target(tenant_id, None)?,
        AuditObject::new(ELECTION_EVENT, election_event_id, name),
        AdminAction::Import,
    )
    .with_extra(extra))
}

/// The name the import gave the event, in its default language. The name is
/// in the event's presentation, not in a column of its own.
async fn imported_name(
    hasura_transaction: &Transaction<'_>,
    tenant_id: &str,
    election_event_id: &str,
) -> anyhow::Result<Option<String>> {
    let event = get_election_event_by_id_if_exist(hasura_transaction, tenant_id, election_event_id)
        .await
        .context("Error reading the imported election event")?;
    Ok(event.and_then(|event| imported_event_name(&event)))
}

/// An event's name for its audit entry, if its translations give one.
fn imported_event_name(event: &ElectionEvent) -> Option<String> {
    Some(event.get_name(&event.get_default_language()))
        .filter(|name| !name.is_empty() && name != "-")
}

#[instrument(err, skip(object, task_execution))]
#[wrap_map_err::wrap_map_err(TaskError)]
#[celery::task]
pub async fn import_election_event(
    object: ImportElectionEventBody,
    election_event_id: String,
    tenant_id: String,
    task_execution: TasksExecution,
    password_secret_id: Option<String>,
) -> Result<()> {
    let mut object = object;
    if let Some(secret_id) = password_secret_id {
        match load_task_password(&tenant_id, &task_execution.id, &secret_id).await {
            Ok(password) => object.password = Some(password),
            Err(error) => {
                let err_str = format!("Error reading the import password: {error:#}");
                let _ = update_fail(&task_execution, &err_str).await;
                return Err(err_str.into());
            }
        }
    }
    execute(object, election_event_id, tenant_id, task_execution).await
}

/// The task's work, also run in-process by the package application, which
/// must not wait on another task in its own queue.
pub async fn execute(
    object: ImportElectionEventBody,
    election_event_id: String,
    tenant_id: String,
    task_execution: TasksExecution,
) -> Result<()> {
    execute_with_package_snapshot(
        object,
        vec![(election_event_id, PackageMember::Standalone)],
        tenant_id,
        task_execution,
        None,
        None,
    )
    .await
}

/// Only full-package Apply may pass its already-admitted original snapshot.
/// It is not present on either of the serialized import task bodies.
///
/// Each of `events` is imported from the same document into its own event,
/// in one transaction: a package's official event and the companions it
/// declares exist together or not at all.
pub(crate) async fn execute_with_package_snapshot(
    object: ImportElectionEventBody,
    events: Vec<(String, PackageMember)>,
    tenant_id: String,
    task_execution: TasksExecution,
    package_snapshot: Option<std::sync::Arc<[u8]>>,
    package_messaging: Option<
        std::sync::Arc<crate::services::import::configuration_package_messaging::PackageMessaging>,
    >,
) -> Result<()> {
    if events.is_empty() {
        return Err("an import needs at least one event".into());
    }
    // Which events have a realm before the import, so that a failed import
    // deletes only the realms it created (sequentech/meta#15549).
    let realms_before = {
        let event_ids: Vec<String> = events.iter().map(|(id, _)| id.clone()).collect();
        let read = async {
            let client = sequent_core::services::keycloak::KeycloakAdminClient::pub_new().await?;
            event_realms::RealmsBefore::read(&client, &tenant_id, &event_ids).await
        }
        .await;
        match read {
            Ok(before) => before,
            Err(error) => {
                let err_str =
                    format!("Error reading the event realms before the import: {error:#}");
                let _ = update_fail(&task_execution, &err_str).await;
                return Err(err_str.into());
            }
        }
    };
    // What the import left out, with its reason, for the task's log.
    let notes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let result = provide_hasura_transaction(|hasura_transaction| {
        let object = object.clone();
        let tenant_id = tenant_id.clone();
        let events = events.clone();
        let notes = notes.clone();
        let package_snapshot = package_snapshot.clone();
        let package_messaging = package_messaging.clone();

        Box::pin(async move {
            let mut collected = Vec::new();
            for (election_event_id, member) in &events {
                let imported = import_election_event_service::process_document(
                    hasura_transaction,
                    object.clone(),
                    election_event_id.clone(),
                    tenant_id.clone(),
                    package_snapshot.as_deref(),
                    package_messaging.as_deref(),
                    *member,
                )
                .await?;
                let name = imported_name(hasura_transaction, &tenant_id, election_event_id).await?;
                stage(
                    hasura_transaction,
                    &imported_entry(
                        &object,
                        &tenant_id,
                        election_event_id,
                        name.as_deref(),
                        &imported,
                    )?,
                )
                .await?;
                collected.extend(imported.notes);
            }
            *notes.lock().unwrap_or_else(|e| e.into_inner()) = collected;
            Ok(())
        })
    })
    .await;

    match &result {
        Ok(_) => {
            kick_audit_log_outbox();
            // Execute database maintenance
            info!("Performing mainteinance after election event import.");
            vacuum_analyze_direct().await?;
            let mut task_execution = task_execution.clone();
            for note in notes.lock().unwrap_or_else(|e| e.into_inner()).iter() {
                task_execution.logs = serde_json::to_value(
                    crate::services::serialize_tasks_logs::append_general_log(
                        &task_execution.logs,
                        note,
                    ),
                )
                .ok();
            }
            let _ = update_complete(&task_execution, Some(object.document_id.clone())).await;
            Ok(())
        }
        Err(error) => {
            let err_str = format!("Error processing election event document: {error:#}");
            for (election_event_id, _) in &events {
                drop_uncommitted_event_database(&tenant_id, election_event_id).await;
            }
            // The rolled-back transaction did not take the realms with it.
            if let Err(cleanup) = event_realms::discard_created_realms(&realms_before).await {
                tracing::error!(
                    "Could not delete the event realms of the failed import: {cleanup:?}"
                );
            }
            let _ = match problems_of(error) {
                Some(problems) => {
                    update_fail_with_problems(&task_execution, &err_str, &problems).await
                }
                None => update_fail(&task_execution, &err_str).await,
            };
            Err(err_str.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::audit_log::AuditActor;
    use crate::services::import::import_election_event::ImportedCounts;

    const TENANT_ID: &str = "4f1c6b38-9f5e-4a59-8d3b-2a7f0c1e5d61";
    const EVENT_ID: &str = "b7e2d915-3c4a-4e8f-9a61-5d0f2c8b7e43";

    fn body(json: serde_json::Value) -> ImportElectionEventBody {
        serde_json::from_value(json).unwrap()
    }

    fn imported_event(presentation: serde_json::Value) -> ElectionEvent {
        serde_json::from_value(json!({
            "id": EVENT_ID,
            "tenant_id": TENANT_ID,
            "presentation": presentation,
            "is_archived": false,
            "encryption_protocol": "RSA256",
        }))
        .unwrap()
    }

    #[test]
    fn debug_never_shows_the_archive_password() {
        let synthetic = "synthetic-archive-password-91c2";
        let object = body(json!({
            "tenant_id": TENANT_ID,
            "document_id": "document",
            "password": synthetic,
        }));
        let formatted = format!("{object:?}");
        assert!(!formatted.contains(synthetic), "{formatted}");
        assert!(formatted.contains("<redacted>"));
    }

    #[test]
    fn the_request_password_never_reaches_a_task_message() {
        let synthetic = "synthetic-archive-password-91c2";
        let object = body(json!({
            "tenant_id": TENANT_ID,
            "document_id": "document",
            "password": synthetic,
        }));
        assert_eq!(
            Some(synthetic),
            object
                .password
                .as_ref()
                .map(|password| password.expose_secret())
        );

        let message = serde_json::to_string(&object).expect("the body serializes");
        assert!(!message.contains(synthetic), "{message}");
        assert!(!message.contains("\"password\""), "{message}");
        let parsed: ImportElectionEventBody =
            serde_json::from_str(&message).expect("the task parses its message");
        assert!(parsed.password.is_none());
    }

    /// The name is read from the presentation, in the default language: the
    /// table has had no name column since the names moved there.
    #[test]
    fn an_imported_events_name_is_its_default_languages_name() {
        let named = imported_event(json!({
            "language_conf": {"default_language_code": "es"},
            "i18n": {"en": {"name": "Barangay 2026"}, "es": {"name": "Barangay 2026 (es)"}},
        }));
        assert_eq!(
            imported_event_name(&named).as_deref(),
            Some("Barangay 2026 (es)")
        );
        assert_eq!(imported_event_name(&imported_event(json!({}))), None);
        assert_eq!(
            imported_event_name(&imported_event(serde_json::Value::Null)),
            None
        );
    }

    fn imported(declared_sha256: Option<&str>) -> ImportedElectionEvent {
        ImportedElectionEvent {
            notes: vec![],
            file_sha256: "ABCDEF".into(),
            declared_sha256: declared_sha256.map(str::to_string),
            counts: ImportedCounts {
                elections: 2,
                contests: 3,
                candidates: 7,
                areas: 4,
                area_contests: 5,
            },
        }
    }

    #[test]
    fn an_imported_event_is_an_entry_of_the_tenant_log_with_its_source() {
        let object = body(json!({
            "tenant_id": TENANT_ID, "document_id": "document-1", "password": null,
            "check_only": false, "sha256": "ABCDEF",
            "importer": {"user_id": "admin-id", "username": "ada",
                "authorized_election_ids": null, "area_id": null},
        }));
        let entry = imported_entry(
            &object,
            TENANT_ID,
            EVENT_ID,
            Some("Barangay 2026"),
            &imported(Some("ABCDEF")),
        )
        .unwrap();

        assert_eq!(entry.target.election_event_id, None);
        assert_eq!(
            entry.object,
            AuditObject::new(ELECTION_EVENT, EVENT_ID, Some("Barangay 2026"))
        );
        assert_eq!(entry.action, AdminAction::Import);
        assert_eq!(
            entry.actor,
            AuditActor {
                user_id: Some("admin-id".into()),
                username: Some("ada".into()),
                role: None,
            }
        );
        assert_eq!(
            entry.extra,
            json!({
                "document_id": "document-1",
                "file_sha256": "abcdef",
                "declared_sha256": "abcdef",
                "declared_checksum": "matches",
                "counts": {"elections": 2, "contests": 3, "candidates": 7, "areas": 4,
                    "area_contests": 5},
            })
        );
    }

    /// The checksum compared is the one the import still had to check: none
    /// for a signed configuration package.
    #[test]
    fn a_declared_checksum_that_differs_from_the_file_is_flagged() {
        let object = body(json!({
            "tenant_id": TENANT_ID, "document_id": "document-1", "password": null,
            "check_only": false, "sha256": "012345",
        }));
        let entry = imported_entry(
            &object,
            TENANT_ID,
            EVENT_ID,
            None,
            &imported(Some("012345")),
        )
        .unwrap();
        assert_eq!(entry.extra["declared_sha256"], "012345");
        assert_eq!(entry.extra["declared_checksum"], "mismatch");
        assert_eq!(entry.extra["file_sha256"], "abcdef");
    }

    #[test]
    fn an_import_without_importer_or_checksum_logs_neither() {
        let object = body(json!({
            "tenant_id": TENANT_ID, "document_id": "document-1", "password": null,
            "check_only": null, "sha256": "",
        }));
        let entry = imported_entry(&object, TENANT_ID, EVENT_ID, None, &imported(None)).unwrap();

        assert_eq!(entry.actor, AuditActor::default());
        assert_eq!(entry.object.name, None);
        assert_eq!(entry.extra["declared_checksum"], "undeclared");
        assert!(entry.extra.get("declared_sha256").is_none());
        assert_eq!(entry.extra["counts"]["candidates"], 7);
        assert!(imported_entry(&object, "tenant", EVENT_ID, None, &imported(None)).is_err());
    }
}
