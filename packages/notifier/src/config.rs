// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The notifier's configuration file: which plugin handles which election
//! events, with what settings and keys.

use crate::keys::KeyConfig;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

/// Retry window of a binding that sets none.
pub const DEFAULT_RETRY_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Longest retry window a binding can ask for. The window is added to the
/// current time when a notification is stored, and a value the database
/// cannot add would fail on every voter event instead of at start.
pub const MAX_RETRY_WINDOW_SECS: u64 = 10 * 365 * 24 * 60 * 60;

fn default_retry_window_secs() -> u64 {
    DEFAULT_RETRY_WINDOW_SECS
}

/// A plugin enabled for some election events.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// The plugin's name, as the plugin reports it.
    pub plugin: String,
    pub election_event_ids: Vec<Uuid>,
    /// How long a notification is retried, counted from when it was stored.
    #[serde(default = "default_retry_window_secs")]
    pub retry_window_secs: u64,
    /// Passed to the plugin as it is.
    #[serde(default)]
    pub config: serde_json::Value,
    #[serde(default)]
    pub keys: Vec<KeyConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifierConfig {
    pub bindings: Vec<Binding>,
}

impl NotifierConfig {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("Error reading {}", path.display()))?;
        let config: Self = serde_json::from_str(&text)
            .with_context(|| format!("Error parsing {}", path.display()))?;
        config.validate()?;
        Ok(config)
    }

    /// A plugin handles an election event through one binding only, so the
    /// event's configuration and keys are never ambiguous.
    pub fn validate(&self) -> Result<()> {
        let mut seen = HashSet::new();
        for binding in &self.bindings {
            if binding.retry_window_secs > MAX_RETRY_WINDOW_SECS {
                bail!(
                    "Plugin {}: retry_window_secs is {}, more than the {MAX_RETRY_WINDOW_SECS} allowed",
                    binding.plugin,
                    binding.retry_window_secs
                );
            }
            for election_event_id in &binding.election_event_ids {
                if !seen.insert((binding.plugin.as_str(), election_event_id)) {
                    bail!(
                        "Plugin {} is bound twice to election event {election_event_id}",
                        binding.plugin
                    );
                }
            }
        }
        Ok(())
    }

    pub fn bindings_for(&self, election_event_id: &Uuid) -> impl Iterator<Item = &Binding> {
        let election_event_id = *election_event_id;
        self.bindings
            .iter()
            .filter(move |binding| binding.election_event_ids.contains(&election_event_id))
    }

    pub fn binding(&self, plugin: &str, election_event_id: &Uuid) -> Option<&Binding> {
        self.bindings_for(election_event_id)
            .find(|binding| binding.plugin == plugin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Result<NotifierConfig> {
        let config: NotifierConfig = serde_json::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    #[test]
    fn finds_the_binding_of_an_event_and_defaults_the_window() {
        let event = Uuid::new_v4();
        let other = Uuid::new_v4();
        let config = config(&format!(
            r#"{{"bindings": [{{"plugin": "a", "election_event_ids": ["{event}"]}}]}}"#
        ))
        .unwrap();
        let binding = config.binding("a", &event).unwrap();
        assert_eq!(binding.retry_window_secs, DEFAULT_RETRY_WINDOW_SECS);
        assert!(config.binding("b", &event).is_none());
        assert_eq!(config.bindings_for(&other).count(), 0);
    }

    #[test]
    fn refuses_a_plugin_bound_twice_to_an_event_and_unknown_fields() {
        let event = Uuid::new_v4();
        let binding = format!(r#"{{"plugin": "a", "election_event_ids": ["{event}"]}}"#);
        assert!(config(&format!(r#"{{"bindings": [{binding}, {binding}]}}"#)).is_err());
        assert!(config(r#"{"bindings": [], "extra": 1}"#).is_err());
    }

    #[test]
    fn refuses_a_retry_window_the_store_could_not_keep() {
        let binding = |window: u64| {
            format!(
                r#"{{"bindings": [{{"plugin": "a", "election_event_ids": [], "retry_window_secs": {window}}}]}}"#
            )
        };
        assert!(config(&binding(MAX_RETRY_WINDOW_SECS)).is_ok());
        let error = config(&binding(MAX_RETRY_WINDOW_SECS + 1)).unwrap_err();
        assert!(format!("{error:#}").contains("Plugin a: retry_window_secs"));
        assert!(config(&binding(u64::MAX)).is_err());
    }
}
