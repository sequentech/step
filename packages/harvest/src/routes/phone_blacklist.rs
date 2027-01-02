// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only
use crate::services::authorization::{
    authorize, authorize_election_event_permission_label,
};
use crate::types::error_response::{ErrorCode, ErrorResponse};
use anyhow::{anyhow, Context};
use deadpool_postgres::Client as DbClient;
use rocket::http::Status;
use rocket::serde::json::Json;
use sequent_core::services::jwt::JwtClaims;
use sequent_core::types::hasura::core::PhoneBlacklistEntry;
use sequent_core::types::permissions::Permissions;
use serde::{Deserialize, Serialize};
use tracing::instrument;
use windmill::postgres::election_event::get_election_event_by_id;
use windmill::postgres::phone_blacklist as pg_phone_blacklist;
use windmill::services::database::get_hasura_pool;
use windmill::services::election_event_board::get_election_event_board;
use windmill::services::electoral_log::ElectoralLog;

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

#[instrument(skip(claims, input))]
#[post("/create-phone-blacklist-entry", format = "json", data = "<input>")]
pub async fn create_phone_blacklist_entry(
    claims: JwtClaims,
    input: Json<CreatePhoneBlacklistEntryInput>,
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

    let mut hasura_db_client: DbClient = get_hasura_pool()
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
    authorize_election_event_permission_label(
        &hasura_transaction,
        &claims,
        tenant_id,
        event_id,
    )
    .await?;

    let phone_e164: String = canonical_phone_e164(&body.phone_e164)
        .ok_or_else(|| {
            (Status::BadRequest, INVALID_PHONE_E164_MESSAGE.to_string())
        })?
        .to_string();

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

    // Post the electoral log
    async {
        let event = get_election_event_by_id(
            &hasura_transaction,
            &tenant_id,
            &body.election_event_id,
        )
        .await?;
        let electoral_log = ElectoralLog::for_admin_user(
            &hasura_transaction,
            &get_election_event_board(event.bulletin_board_reference)
                .ok_or(anyhow!("missing board"))?,
            &tenant_id,
            &event_id,
            &user_id,
            claims.preferred_username.clone(),
            None,
            None,
        )
        .await?;
        electoral_log
            .post_phone_blacklist_entry_created(
                event_id.clone(),
                phone_e164.clone(),
                Some(user_id.clone()),
                claims.preferred_username,
            )
            .await?;
        anyhow::Ok(())
    }
    .await
    .context("Failed to post the electoral log message")
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    hasura_transaction.commit().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to commit the transaction: {e:?}"),
        )
    })?;

    Ok(Json(entry))
}

#[instrument(skip(claims, input))]
#[post("/delete-phone-blacklist-entry", format = "json", data = "<input>")]
pub async fn delete_phone_blacklist_entry(
    claims: JwtClaims,
    input: Json<DeletePhoneBlacklistEntryInput>,
) -> Result<Json<DeletePhoneBlacklistEntryOutput>, (Status, String)> {
    let body = input.into_inner();
    let tenant_id = &claims.hasura_claims.tenant_id;
    let event_id = &body.election_event_id;
    let entry_id = &body.id;
    let user_id = &claims.hasura_claims.user_id;

    authorize(
        &claims,
        true,
        Some(tenant_id.clone()),
        vec![Permissions::PHONE_BLACKLIST_DELETE],
    )?;

    let mut hasura_db_client: DbClient = get_hasura_pool()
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
    authorize_election_event_permission_label(
        &hasura_transaction,
        &claims,
        tenant_id,
        event_id,
    )
    .await?;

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

    // Post the electoral log
    async {
        let event =
            get_election_event_by_id(&hasura_transaction, &tenant_id, event_id)
                .await?;
        let electoral_log = ElectoralLog::for_admin_user(
            &hasura_transaction,
            &get_election_event_board(event.bulletin_board_reference)
                .ok_or(anyhow!("missing board"))?,
            tenant_id,
            &event_id,
            &user_id,
            claims.preferred_username.clone(),
            None,
            None,
        )
        .await?;
        electoral_log
            .post_phone_blacklist_entry_deleted(
                event_id.clone(),
                deleted.phone_e164,
                Some(user_id.clone()),
                claims.preferred_username,
            )
            .await?;
        anyhow::Ok(())
    }
    .await
    .context("Failed to post the electoral log message")
    .map_err(|e| (Status::InternalServerError, format!("{e:?}")))?;

    // Commit the transaction
    hasura_transaction.commit().await.map_err(|e| {
        (
            Status::InternalServerError,
            format!("Failed to commit the transaction: {e:?}"),
        )
    })?;

    Ok(Json(DeletePhoneBlacklistEntryOutput { id: body.id }))
}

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
