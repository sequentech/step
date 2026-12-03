// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The plugins that handle each election event, with their settings and keys.

use crate::config::NotifierConfig;
use crate::keys::KeyRing;
use crate::plugin::NotifierPlugin;
use crate::secrets::SecretStore;
use anyhow::{anyhow, Result};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// A plugin as it is enabled for some election events.
pub struct Bound {
    pub plugin: Arc<dyn NotifierPlugin>,
    /// The binding's `config`, as JSON.
    pub config: String,
    pub keys: Arc<KeyRing>,
    pub retry_window: Duration,
}

#[derive(Default)]
pub struct Registry {
    by_event: HashMap<Uuid, Vec<Arc<Bound>>>,
}

impl Registry {
    /// Joins the configuration with the loaded plugins. A binding that names
    /// a plugin that is not loaded is an error: its events would be consumed
    /// and produce nothing.
    pub async fn new(
        config: &NotifierConfig,
        plugins: Vec<Arc<dyn NotifierPlugin>>,
        secrets: &SecretStore,
    ) -> Result<Self> {
        let mut registry = Self::default();
        for binding in &config.bindings {
            let plugin = plugins
                .iter()
                .find(|plugin| plugin.name() == binding.plugin)
                .ok_or_else(|| anyhow!("Plugin {} is configured but not loaded", binding.plugin))?;
            registry.bind(
                &binding.election_event_ids,
                Bound {
                    plugin: plugin.clone(),
                    config: binding.config.to_string(),
                    keys: Arc::new(KeyRing::load(&binding.keys, secrets).await?),
                    retry_window: Duration::from_secs(binding.retry_window_secs),
                },
            );
        }
        Ok(registry)
    }

    pub fn bind(&mut self, election_event_ids: &[Uuid], bound: Bound) {
        let bound = Arc::new(bound);
        for election_event_id in election_event_ids {
            self.by_event
                .entry(*election_event_id)
                .or_default()
                .push(bound.clone());
        }
    }

    pub fn bindings_for(&self, election_event_id: &Uuid) -> &[Arc<Bound>] {
        self.by_event
            .get(election_event_id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn binding(&self, plugin: &str, election_event_id: &Uuid) -> Option<&Arc<Bound>> {
        self.bindings_for(election_event_id)
            .iter()
            .find(|bound| bound.plugin.name() == plugin)
    }
}
