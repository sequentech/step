// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! What an administrator does with a tenant's vote notifications: reading
//! and saving its settings, and reading how the notifications of an election
//! event went.

use crate::postgres::cast_vote::count_vote_notification_states;
use crate::postgres::tenant::{get_vote_notification_settings, set_vote_notification_settings};
use crate::services::vote_notifications::keys::{KeyRing, PublicKey};
use crate::services::vote_notifications::settings::{stored_keys, Settings};
use crate::services::vote_notifications::status::Status;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Utc};
use deadpool_postgres::Transaction;
use serde_json::Value;
use std::str::FromStr;
use thiserror::Error;
use tracing::{info, instrument, warn};
use uuid::Uuid;

/// A tenant's stored settings with the public keys of the keys they name.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSettings {
    /// The settings as they are stored: a JSON object.
    pub settings: Value,
    pub keys: Vec<PublicKey>,
}

#[derive(Debug, Error)]
pub enum SaveError {
    /// The settings cannot be read, turn notifications on that could not be
    /// sent with them, or add a key the tenant's secrets do not have.
    #[error("{0:#}")]
    Invalid(anyhow::Error),
    #[error("The tenant does not exist")]
    NoTenant,
    #[error("{0:#}")]
    Internal(anyhow::Error),
}

/// The settings as a JSON object, whether they are one or JSON in a string.
fn as_object(value: &Value) -> Result<Value> {
    let object = match value {
        Value::String(text) => serde_json::from_str(text).context("The settings are not JSON")?,
        other => other.clone(),
    };
    if !object.is_object() {
        return Err(anyhow!("The settings are not a JSON object"));
    }
    Ok(object)
}

/// The tenant's settings, or nothing when it has none, with the public keys
/// that a notification could be signed with: a key that cannot be read is
/// left out. Settings that cannot be read are returned as they are, without
/// keys, so that they can be corrected, and the log says where they are
/// wrong.
#[instrument(skip(transaction), err)]
pub async fn stored_settings(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
) -> Result<Option<StoredSettings>> {
    let Some(value) = get_vote_notification_settings(transaction, tenant_id).await? else {
        return Ok(None);
    };
    let keys = match Settings::parse(&value) {
        Ok(settings) => KeyRing::load(transaction, tenant_id, &settings.keys)
            .await
            .public_keys(),
        // Without the error's causes, which can quote the settings.
        Err(err) => {
            warn!(error = %err, "The stored vote notification settings cannot be read");
            Vec::new()
        }
    };
    Ok(Some(StoredSettings {
        settings: as_object(&value).unwrap_or(value),
        keys,
    }))
}

/// Saves the tenant's settings once they are read as they will be when a
/// notification is sent, could be used to send one if they turn notifications
/// on, and every key they add is in the tenant's secrets.
// No `err`: the error of settings that cannot be read can quote them.
#[instrument(skip(transaction, value))]
pub async fn save_settings(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    value: &Value,
) -> Result<StoredSettings, SaveError> {
    let object = as_object(value).map_err(SaveError::Invalid)?;
    let settings = Settings::parse(&object).map_err(SaveError::Invalid)?;
    settings.check_enabled().map_err(SaveError::Invalid)?;
    let stored = get_vote_notification_settings(transaction, tenant_id)
        .await
        .map_err(SaveError::Internal)?
        .as_ref()
        .map(stored_keys)
        .unwrap_or_default();
    let keys = KeyRing::load_to_save(transaction, tenant_id, &settings.keys, &stored)
        .await
        .map_err(SaveError::Invalid)?
        .public_keys();
    let written = set_vote_notification_settings(transaction, tenant_id, &object)
        .await
        .map_err(SaveError::Internal)?;
    if !written {
        return Err(SaveError::NoTenant);
    }
    // The change is logged without the settings themselves.
    info!(
        tenant_id = %tenant_id,
        policy = %settings.policy,
        retry_window_secs = settings.retry_window_secs,
        keys = settings.keys.len(),
        "Vote notification settings saved"
    );
    Ok(StoredSettings {
        settings: object,
        keys,
    })
}

/// How the notifications of an election event went: its votes by the status
/// of their notification.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub pending: i64,
    pub delivered: i64,
    pub failed: i64,
    pub expired: i64,
    /// Votes that carry no notification: the voter had ballots left to
    /// cast, or another of their votes carries it.
    pub not_due: i64,
    /// Votes that were not notified of because notifications were off.
    pub off: i64,
    /// When the oldest vote whose notification is still pending was cast.
    pub oldest_pending: Option<DateTime<Utc>>,
}

impl Counts {
    fn add(&mut self, status: Option<Status>, votes: i64, oldest: Option<DateTime<Utc>>) {
        match status {
            Some(Status::Pending) => {
                self.pending = votes;
                self.oldest_pending = oldest;
            }
            Some(Status::Delivered) => self.delivered = votes,
            Some(Status::Failed) => self.failed = votes,
            Some(Status::Expired) => self.expired = votes,
            Some(Status::NotDue) => self.not_due = votes,
            None => self.off = votes,
        }
    }
}

#[instrument(skip(transaction), err)]
pub async fn counts(
    transaction: &Transaction<'_>,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Counts> {
    let mut counts = Counts::default();
    for in_status in
        count_vote_notification_states(transaction, tenant_id, election_event_id).await?
    {
        // A status this version does not know is not counted.
        let status = in_status.status.as_deref().map(Status::from_str);
        if let Ok(status) = status.transpose() {
            counts.add(status, in_status.votes, in_status.oldest);
        }
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_are_stored_as_an_object() {
        let object = json!({"policy": "enabled"});
        assert_eq!(as_object(&object).unwrap(), object);
        assert_eq!(as_object(&json!(object.to_string())).unwrap(), object);
        for value in [json!("not json"), json!("[]"), json!(1), json!(null)] {
            assert!(as_object(&value).is_err(), "{value}");
        }
    }

    #[test]
    fn each_status_is_counted_and_only_pending_has_an_oldest_vote() {
        let at = Utc::now();
        let mut counts = Counts::default();
        counts.add(Some(Status::Pending), 2, Some(at));
        counts.add(Some(Status::Delivered), 3, Some(at));
        counts.add(Some(Status::Failed), 4, None);
        counts.add(Some(Status::Expired), 5, None);
        counts.add(Some(Status::NotDue), 6, Some(at));
        counts.add(None, 7, Some(at));
        assert_eq!(
            counts,
            Counts {
                pending: 2,
                delivered: 3,
                failed: 4,
                expired: 5,
                not_due: 6,
                off: 7,
                oldest_pending: Some(at),
            }
        );
    }
}
