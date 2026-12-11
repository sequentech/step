// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The vote notification settings of an election event: the JSON in its
//! `vote_notification` annotation. Annotations are not readable by voters.

use crate::services::vote_notifications::keys::KeyConfig;
use anyhow::{bail, Context, Result};
use deadpool_postgres::GenericClient;
use sequent_core::types::hasura::core::ElectionEvent;
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

/// The annotation of the election event that holds the settings.
pub const ANNOTATION: &str = "vote_notification";

/// Retry window of an election event that sets none.
pub const DEFAULT_RETRY_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Longest retry window the settings can ask for. The window is added to the
/// current time when a notification is stored, and a value the database
/// cannot add would fail on every vote instead of when the settings are read.
pub const MAX_RETRY_WINDOW_SECS: u64 = 10 * 365 * 24 * 60 * 60;

fn default_retry_window_secs() -> u64 {
    DEFAULT_RETRY_WINDOW_SECS
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// How long a notification is retried, counted from when it was stored.
    #[serde(default = "default_retry_window_secs")]
    pub retry_window_secs: u64,
    /// The signing keys. Their private keys are in the platform's secrets.
    #[serde(default)]
    pub keys: Vec<KeyConfig>,
    /// The plugin that holds the contract with the receiver.
    pub plugin: String,
    /// The plugin's own settings, passed to it as they are.
    #[serde(default)]
    pub config: Value,
}

impl Settings {
    /// Reads the settings from the annotation's value: JSON in a string, as
    /// annotations hold it, or the object itself.
    pub fn parse(annotation: &Value) -> Result<Self> {
        let settings: Self = match annotation {
            Value::String(text) => serde_json::from_str(text),
            other => serde_json::from_value(other.clone()),
        }
        .with_context(|| format!("Error reading the {ANNOTATION} annotation"))?;
        if settings.retry_window_secs > MAX_RETRY_WINDOW_SECS {
            bail!(
                "{ANNOTATION}: retry_window_secs is {}, more than the {MAX_RETRY_WINDOW_SECS} allowed",
                settings.retry_window_secs
            );
        }
        Ok(settings)
    }

    pub fn retry_window(&self) -> Duration {
        Duration::from_secs(self.retry_window_secs)
    }
}

fn annotation(annotations: Option<&Value>) -> Option<&Value> {
    annotations?.get(ANNOTATION)
}

/// Whether the election event has vote notifications: its votes store a voter
/// event. Settings that cannot be read still count, so that no vote goes
/// without its event while they are being corrected.
pub fn is_enabled(election_event: &ElectionEvent) -> bool {
    annotation(election_event.annotations.as_ref()).is_some()
}

/// The settings of an election event, or nothing when it has none or does not
/// exist. Settings that cannot be read are an error.
pub async fn load(
    client: &impl GenericClient,
    tenant_id: &Uuid,
    election_event_id: &Uuid,
) -> Result<Option<Settings>> {
    let row = client
        .query_opt(
            "SELECT annotations FROM sequent_backend.election_event \
             WHERE tenant_id = $1 AND id = $2",
            &[tenant_id, election_event_id],
        )
        .await
        .context("Error reading the election event's annotations")?;
    let annotations: Option<Value> = match row {
        Some(row) => row.try_get(0)?,
        None => None,
    };
    annotation(annotations.as_ref())
        .map(Settings::parse)
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PLUGIN: &str =
        r#""plugin": "p", "config": {"endpoint": "https://receiver.invalid/v1", "issuer": "i"}"#;

    fn election_event(annotations: Option<Value>) -> ElectionEvent {
        serde_json::from_value(json!({
            "id": "event",
            "tenant_id": "tenant",
            "encryption_protocol": "protocol",
            "is_archived": false,
            "annotations": annotations,
        }))
        .unwrap()
    }

    #[test]
    fn the_annotation_enables_vote_notifications() {
        assert!(!is_enabled(&election_event(None)));
        assert!(!is_enabled(&election_event(Some(json!({"other": "x"})))));
        assert!(is_enabled(&election_event(Some(
            json!({ ANNOTATION: format!("{{{PLUGIN}}}") })
        ))));
        // Settings that cannot be read must not leave votes without events.
        assert!(is_enabled(&election_event(Some(
            json!({ ANNOTATION: "not json" })
        ))));
    }

    #[test]
    fn settings_are_read_from_a_string_or_an_object_with_a_default_window() {
        let text = format!(
            r#"{{{PLUGIN}, "keys": [{{"kid": "k", "alg": "ES256", "active_from": "2026-01-01T00:00:00Z"}}]}}"#
        );
        let from_string = Settings::parse(&json!(text)).unwrap();
        assert_eq!(from_string.retry_window_secs, DEFAULT_RETRY_WINDOW_SECS);
        assert_eq!(from_string.keys[0].kid, "k");
        let object: Value = serde_json::from_str(&text).unwrap();
        let from_object = Settings::parse(&object).unwrap();
        assert_eq!(from_object.plugin, "p");
        assert_eq!(from_object.config["issuer"], "i");
    }

    #[test]
    fn refuses_unknown_fields_and_a_window_the_store_could_not_keep() {
        let window = |secs: u64| json!(format!(r#"{{{PLUGIN}, "retry_window_secs": {secs}}}"#));
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS)).is_ok());
        assert!(Settings::parse(&window(MAX_RETRY_WINDOW_SECS + 1)).is_err());
        assert!(Settings::parse(&json!(format!(r#"{{{PLUGIN}, "extra": 1}}"#))).is_err());
        assert!(Settings::parse(&json!("{}")).is_err());
    }
}
