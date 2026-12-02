// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of a plugin for an election event, built by
//! the plugin from the notifications on record.

use crate::registry::Registry;
use crate::store::Store;
use anyhow::{anyhow, Context, Result};
use uuid::Uuid;

pub async fn reconcile(
    store: &Store,
    registry: &Registry,
    plugin: &str,
    election_event_id: &Uuid,
) -> Result<Vec<u8>> {
    let bound = registry
        .binding(plugin, election_event_id)
        .ok_or_else(|| anyhow!("Plugin {plugin} is not enabled for {election_event_id}"))?
        .clone();
    let records = serde_json::to_string(&store.records(plugin, election_event_id).await?)?;
    tokio::task::spawn_blocking(move || {
        bound
            .plugin
            .build_reconciliation(&records, &bound.config, bound.keys.clone())
    })
    .await
    .context("The plugin call was interrupted")?
}
