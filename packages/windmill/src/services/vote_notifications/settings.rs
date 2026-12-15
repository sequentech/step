// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The vote notification settings of a tenant: the JSON under
//! `vote_notification` in its `settings`. They apply to every election event
//! of the tenant. Voters cannot read a tenant's settings; the annotations of
//! an election event are not used because they are copied into the ballot
//! styles it publishes.

use crate::services::vote_notifications::keys::KeyConfig;
use crate::services::vote_notifications::webhook::WebhookConfig;
use anyhow::{bail, Context, Result};
use deadpool_postgres::GenericClient;
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

/// The key of the tenant's settings that holds the vote notification settings.
pub const SETTINGS_KEY: &str = "vote_notification";

/// Retry window of settings that set none.
pub const DEFAULT_RETRY_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Longest retry window the settings can ask for: one that can still be
/// added to a vote's time.
pub const MAX_RETRY_WINDOW_SECS: u64 = 10 * 365 * 24 * 60 * 60;

fn default_retry_window_secs() -> u64 {
    DEFAULT_RETRY_WINDOW_SECS
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// How long a notification is retried, counted from its vote.
    #[serde(default = "default_retry_window_secs")]
    pub retry_window_secs: u64,
    /// The signing keys. Their private keys are in the platform's secrets.
    #[serde(default)]
    pub keys: Vec<KeyConfig>,
    /// The settings of the webhook, the contract with the receiver.
    pub webhook: WebhookConfig,
}

impl Settings {
    /// Reads the settings from their value: the object itself or JSON in a
    /// string.
    pub fn parse(value: &Value) -> Result<Self> {
        let settings: Self = match value {
            Value::String(text) => serde_json::from_str(text),
            other => serde_json::from_value(other.clone()),
        }
        .with_context(|| format!("Error reading the tenant's {SETTINGS_KEY} settings"))?;
        if settings.retry_window_secs > MAX_RETRY_WINDOW_SECS {
            bail!(
                "{SETTINGS_KEY}: retry_window_secs is {}, more than the {MAX_RETRY_WINDOW_SECS} allowed",
                settings.retry_window_secs
            );
        }
        Ok(settings)
    }

    pub fn retry_window(&self) -> Duration {
        Duration::from_secs(self.retry_window_secs)
    }
}

/// The tenant's vote notification settings as they are stored, unread.
async fn stored(client: &impl GenericClient, tenant_id: &Uuid) -> Result<Option<Value>> {
    let row = client
        .query_opt(
            &format!("SELECT settings->'{SETTINGS_KEY}' FROM sequent_backend.tenant WHERE id = $1"),
            &[tenant_id],
        )
        .await
        .context("Error reading the tenant's settings")?;
    match row {
        Some(row) => Ok(row.try_get(0)?),
        None => Ok(None),
    }
}

/// Whether the tenant has vote notifications: the votes of its election
/// events send the notification task. Settings that cannot be read still
/// count, so that no vote goes without its task while they are being
/// corrected.
pub async fn is_enabled(client: &impl GenericClient, tenant_id: &Uuid) -> Result<bool> {
    Ok(stored(client, tenant_id).await?.is_some())
}

/// The settings of a tenant, or nothing when it has none or does not exist.
/// Settings that cannot be read are an error.
pub async fn load(client: &impl GenericClient, tenant_id: &Uuid) -> Result<Option<Settings>> {
    stored(client, tenant_id)
        .await?
        .as_ref()
        .map(Settings::parse)
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WEBHOOK: &str =
        r#""webhook": {"endpoint": "https://receiver.invalid/v1", "issuer": "i", "audience": "a"}"#;

    #[test]
    fn settings_are_read_from_a_string_or_an_object_with_a_default_window() {
        let text = format!(
            r#"{{{WEBHOOK}, "keys": [{{"kid": "k", "alg": "RS256", "active_from": "2026-01-01T00:00:00Z"}}]}}"#
        );
        let from_string = Settings::parse(&json!(text)).unwrap();
        assert_eq!(from_string.retry_window_secs, DEFAULT_RETRY_WINDOW_SECS);
        assert_eq!(from_string.keys[0].kid, "k");
        let object: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(Settings::parse(&object).unwrap().webhook.issuer, "i");
    }

    #[test]
    fn refuses_unknown_fields_and_a_window_the_store_could_not_keep() {
        let window = |secs: u64| json!(format!(r#"{{{WEBHOOK}, "retry_window_secs": {secs}}}"#));
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS)).is_ok());
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS + 1)).is_err());
        assert!(Settings::parse(&json!(format!(r#"{{{WEBHOOK}, "extra": 1}}"#))).is_err());
        assert!(Settings::parse(&json!("{}")).is_err());
    }
}
