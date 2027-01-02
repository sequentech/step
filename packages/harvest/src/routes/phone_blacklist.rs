// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::audit;
use crate::services::authorization::authorize;
use crate::services::dependencies::HarvestServices;
use crate::types::error_response::{ErrorCode, ErrorResponse};
use anyhow::Context;
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use rocket::State;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::PhoneBlacklistEntry;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::instrument;
use windmill::postgres::phone_blacklist as pg_phone_blacklist;
use windmill::services::audit_log::{
    diff_values, stage, AdminAction, AdminChange,
};
use windmill::tasks::audit_log_outbox::kick_audit_log_outbox;

#[derive(Serialize, Deserialize, Debug)]
pub struct CreatePhoneBlacklistEntryInput {
    election_event_id: String,
    phone_e164: String,
    reason: Option<String>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DeletePhoneBlacklistEntryInput {
    id: String,
    election_event_id: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct DeletePhoneBlacklistEntryOutput {
    id: String,
}

/// Generic rejection message for a non-canonical phone number. It never
/// echoes the submitted value.
const INVALID_PHONE_E164_MESSAGE: &str = "Invalid phone number format: \
     expected canonical E.164 ('+' followed by 2 to 15 digits, the first \
     digit nonzero)";

/// Returns the canonical E.164 form of `input`: surrounding whitespace is
/// trimmed, and the rest must be `+` followed by 2 to 15 ASCII digits with a
/// nonzero first digit. Nothing else is normalized.
fn canonical_phone_e164(input: &str) -> Option<&str> {
    let trimmed = input.trim();
    let digits = trimmed.strip_prefix('+')?;
    let valid = (2..=15).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !digits.starts_with('0');
    valid.then_some(trimmed)
}

/// The election event log's entry of a number added to the blacklist or
/// removed from it. It is queued in the transaction of the change, so the
/// two commit together.
fn audit_entry(
    claims: &JwtClaims,
    entry: &PhoneBlacklistEntry,
    action: AdminAction,
) -> Result<AdminChange, (Status, String)> {
    let target =
        audit::target(&entry.tenant_id, Some(&entry.election_event_id))?;
    let fields =
        json!({"phone_e164": entry.phone_e164, "reason": entry.reason});
    let (old, new) = match action {
        AdminAction::Delete => (Some(&fields), None),
        _ => (None, Some(&fields)),
    };
    Ok(audit::change(
        claims,
        target,
        audit::phone_blacklist(&entry.id, &entry.phone_e164),
        action,
    )
    .with_changes(diff_values("", old, new)))
}

#[instrument(skip(claims, input, services))]
#[post("/create-phone-blacklist-entry", format = "json", data = "<input>")]
pub async fn create_phone_blacklist_entry(
    claims: JwtClaims,
    input: Json<CreatePhoneBlacklistEntryInput>,
    services: &State<HarvestServices>,
) -> Result<Json<PhoneBlacklistEntry>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = &claims.hasura_claims.tenant_id;
    let event_id = &body.election_event_id;
    let user_id = &claims.hasura_claims.user_id;

    authorize(
        &claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::PHONE_BLACKLIST_CREATE],
    )?;

    let phone_e164: String = canonical_phone_e164(&body.phone_e164)
        .ok_or_else(|| {
            (Status::BadRequest, INVALID_PHONE_E164_MESSAGE.to_string())
        })?
        .to_string();

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .context("Failed to get client from the db pool")
        .map_err(|e| {
            tracing::error!("{e:?}");
            (Status::InternalServerError, format!("{e:?}"))
        })?;

    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .context("Failed to start transaction")
        .map_err(|e| {
            tracing::error!("{e:?}");
            (Status::InternalServerError, format!("{e:?}"))
        })?;

    // Insert the entry
    let entry = pg_phone_blacklist::insert_phone_blacklist_entry(
        &hasura_transaction,
        tenant_id,
        event_id,
        &phone_e164,
        body.reason.as_ref(),
        user_id,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to insert the entry: {e:?}"),
        )
    })?;

    stage(
        &hasura_transaction,
        &audit_entry(&claims, &entry, AdminAction::Create)?,
    )
    .await
    .context("Failed to queue the electoral log entry")
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    hasura_transaction.commit().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to commit the transaction: {e:?}"),
        )
    })?;
    kick_audit_log_outbox();

    Ok(Json(entry))
}

#[instrument(skip(claims, input, services))]
#[post("/delete-phone-blacklist-entry", format = "json", data = "<input>")]
pub async fn delete_phone_blacklist_entry(
    claims: JwtClaims,
    input: Json<DeletePhoneBlacklistEntryInput>,
    services: &State<HarvestServices>,
) -> Result<Json<DeletePhoneBlacklistEntryOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = &claims.hasura_claims.tenant_id;
    let event_id = &body.election_event_id;
    let entry_id = &body.id;

    authorize(
        &claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::PHONE_BLACKLIST_DELETE],
    )?;

    let mut hasura_db_client: DbClient = services
        .databases
        .hasura()
        .await
        .get()
        .await
        .context("Failed to get client from the db pool")
        .map_err(|e| {
            tracing::error!("{e:?}");
            (Status::InternalServerError, format!("{e:?}"))
        })?;

    let hasura_transaction = hasura_db_client
        .transaction()
        .await
        .context("Failed to start transaction")
        .map_err(|e| {
            tracing::error!("{e:?}");
            (Status::InternalServerError, format!("{e:?}"))
        })?;

    // Delete the entry
    let deleted = pg_phone_blacklist::delete_phone_blacklist_entry(
        &hasura_transaction,
        tenant_id,
        event_id,
        entry_id,
    )
    .await
    .map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to delete the entry: {e:?}"),
        )
    })?;

    stage(
        &hasura_transaction,
        &audit_entry(&claims, &deleted, AdminAction::Delete)?,
    )
    .await
    .context("Failed to queue the electoral log entry")
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    // Commit the transaction
    hasura_transaction.commit().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to commit the transaction: {e:?}"),
        )
    })?;
    kick_audit_log_outbox();

    Ok(Json(DeletePhoneBlacklistEntryOutput { id: body.id }))
}

#[cfg(test)]
#[path = "../../tests/support/phone_blacklist_routes.rs"]
mod route_tests;

#[cfg(test)]
mod canonical_phone_e164_tests {
    use super::canonical_phone_e164;

    /// `+` followed by `count` copies of `digit` (synthetic shapes only).
    fn shape(digit: char, count: usize) -> String {
        format!("+{}", digit.to_string().repeat(count))
    }

    #[test]
    fn accepts_canonical_lengths() {
        for count in 2..=15 {
            let value = shape('1', count);
            assert_eq!(canonical_phone_e164(&value), Some(value.as_str()));
        }
    }

    #[test]
    fn trims_surrounding_whitespace_only() {
        let value = shape('1', 4);
        let padded = format!(" \t{value}\n ");
        assert_eq!(canonical_phone_e164(&padded), Some(value.as_str()));
    }

    #[test]
    fn rejects_non_canonical_shapes() {
        let rejected = [
            String::new(),
            "   ".to_string(),
            "+".to_string(),
            shape('1', 1),
            shape('1', 16),
            shape('0', 4),
            "1".repeat(4),
            format!("+{}", shape('1', 4)),
            "+11 11".to_string(),
            "+11-11".to_string(),
            "+(11)11".to_string(),
            "+11.11".to_string(),
            "+11a1".to_string(),
            "+\u{FF11}\u{FF11}".to_string(),
        ];
        for value in &rejected {
            assert_eq!(canonical_phone_e164(value), None);
        }
    }
}
