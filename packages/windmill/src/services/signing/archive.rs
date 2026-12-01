// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Archiving signing requests (sequentech/meta#15517).
//!
//! A finished request (executed, cancelled, expired or failed) can be put
//! out of the event's default list, and brought back, by someone who may
//! cancel the event's requests and reaches the request's Post. Archiving is
//! list metadata: it changes neither the status, the signatures, the export
//! nor the signing log. Each change is one audit entry, staged in the
//! transaction that makes it; repeating a change already made changes and
//! logs nothing.

use super::requests::{read_request, relock};
use super::{SigningCaller, SigningError, SigningResult};
use crate::postgres::audit_log_outbox::AuditLogTarget;
use crate::postgres::signing::SigningRequestRow;
use crate::services::audit_log::{
    self, AdminAction, AdminChange, AuditActor, AuditObject, AuditOrigin, FieldChange,
};
use anyhow::Context;
use deadpool_postgres::Transaction;
use sequent_core::signing::SigningRequestStatus;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::json;
use strum_macros::{Display, EnumString};
use tracing::instrument;
use uuid::Uuid;

/// What a change does to a request's place in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ArchiveChange {
    /// Out of the default list.
    Archive,
    /// Back in the default list.
    Unarchive,
}

/// Whether a change was made, or the request was already where it asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display, EnumString)]
#[serde(rename_all = "kebab-case")]
#[strum(serialize_all = "kebab-case")]
pub enum ArchiveOutcome {
    Changed,
    Unchanged,
}

/// Whether a request of `status` can no longer move, so it may be archived.
/// A waiting or completed one may still need signatures or dispatch.
pub fn is_archivable(status: SigningRequestStatus) -> bool {
    matches!(
        status,
        SigningRequestStatus::Executed
            | SigningRequestStatus::Cancelled
            | SigningRequestStatus::Expired
            | SigningRequestStatus::Failed
    )
}

/// Archives or restores the event's request `request_id`, with one audit
/// entry by `actor` when it changes.
#[instrument(skip(hasura_transaction, actor), err)]
pub async fn set_archived(
    hasura_transaction: &Transaction<'_>,
    caller: &SigningCaller,
    actor: &AuditActor,
    tenant_id: Uuid,
    election_event_id: Uuid,
    request_id: Uuid,
    change: ArchiveChange,
) -> SigningResult<ArchiveOutcome> {
    let found = read_request(hasura_transaction, tenant_id, request_id).await?;
    if found.election_event_id != election_event_id {
        return Err(SigningError::NotFound(
            "There is no such signing request.".into(),
        ));
    }
    if !(caller.has(Permissions::SIGNING_REQUESTS_CANCEL)
        && caller.reaches(found.permission_label.as_deref()))
    {
        return Err(SigningError::Forbidden(
            "You can't archive this signing request.".into(),
        ));
    }
    let request = relock(hasura_transaction, &found).await?;
    if change == ArchiveChange::Archive && !is_archivable(request.status) {
        return Err(SigningError::Conflict(
            "Only a finished signing request can be archived.".into(),
        ));
    }
    if !update_archived(hasura_transaction, &request, &caller.user_id, change).await? {
        return Ok(ArchiveOutcome::Unchanged);
    }
    let (action, old, new) = match change {
        ArchiveChange::Archive => (AdminAction::Archive, false, true),
        ArchiveChange::Unarchive => (AdminAction::Unarchive, true, false),
    };
    let archived = FieldChange::new("archived", Some(&json!(old)), Some(&json!(new)));
    let entry = AdminChange::new(
        AuditLogTarget {
            tenant_id,
            election_event_id: Some(election_event_id),
        },
        AuditObject::new("signing_request", request.id, Some(&request.code)),
        action,
        actor.clone(),
        AuditOrigin::Harvest,
    )
    .with_changes(vec![archived])
    .with_extra(json!({
        "request_id": request.id,
        "action": request.action.to_string(),
        "status": request.status.to_string(),
    }));
    audit_log::stage(hasura_transaction, &entry).await?;
    Ok(ArchiveOutcome::Changed)
}

/// Sets or clears the request's archive columns, if they are not so
/// already: whether it did. The row is locked by the caller.
async fn update_archived(
    hasura_transaction: &Transaction<'_>,
    request: &SigningRequestRow,
    user_id: &str,
    change: ArchiveChange,
) -> SigningResult<bool> {
    let (tenant_id, event_id, id) = (
        &request.tenant_id,
        &request.election_event_id,
        &request.id,
    );
    let updated = match change {
        ArchiveChange::Archive => {
            hasura_transaction
                .execute(
                    "UPDATE sequent_backend.signing_request
                     SET archived_at = clock_timestamp(), archived_by = $4
                     WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
                         AND archived_at IS NULL",
                    &[tenant_id, event_id, id, &user_id],
                )
                .await
        }
        ArchiveChange::Unarchive => {
            hasura_transaction
                .execute(
                    "UPDATE sequent_backend.signing_request
                     SET archived_at = NULL, archived_by = NULL
                     WHERE tenant_id = $1 AND election_event_id = $2 AND id = $3
                         AND archived_at IS NOT NULL",
                    &[tenant_id, event_id, id],
                )
                .await
        }
    }
    .context("Error archiving the signing request")?;
    Ok(updated == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use strum::IntoEnumIterator;

    #[test]
    fn only_a_finished_request_is_archivable() {
        let archivable: Vec<_> = SigningRequestStatus::iter()
            .filter(|status| is_archivable(*status))
            .collect();
        assert_eq!(
            archivable,
            vec![
                SigningRequestStatus::Executed,
                SigningRequestStatus::Cancelled,
                SigningRequestStatus::Expired,
                SigningRequestStatus::Failed,
            ]
        );
    }

    fn change(value: &str) -> Option<ArchiveChange> {
        serde_json::from_value(json!(value)).ok()
    }

    #[test]
    fn changes_read_as_the_routes_send_them() {
        assert_eq!(change("archive"), Some(ArchiveChange::Archive));
        assert_eq!(change("unarchive"), Some(ArchiveChange::Unarchive));
        assert_eq!(change("delete"), None);
        assert_eq!(ArchiveOutcome::Unchanged.to_string(), "unchanged");
    }
}
