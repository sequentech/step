// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! The reconciliation document of an election event, built by its contract
//! from the notifications on record and signed with its active key.

use crate::services::vote_notifications::contract::{contract_for, Signer};
use crate::services::vote_notifications::keys::KeyRing;
use crate::services::vote_notifications::settings;
use crate::services::vote_notifications::store::Store;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Pool;
use std::sync::Arc;
use uuid::Uuid;

pub async fn reconcile(pool: &Pool, tenant_id: &Uuid, election_event_id: &Uuid) -> Result<Vec<u8>> {
    // The connection goes back before the plugins are loaded and the
    // records are read, which takes another one.
    let (settings, keys) = {
        let mut client = pool.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let settings = settings::load(&transaction, tenant_id, election_event_id)
            .await?
            .ok_or_else(|| anyhow!("The election event has no vote notification settings"))?;
        let keys: Arc<dyn Signer> = Arc::new(
            KeyRing::load(&transaction, tenant_id, election_event_id, &settings.keys).await?,
        );
        (settings, keys)
    };
    let contract = contract_for(&settings).await?;
    let records = Store::new(pool.clone())
        .records(contract.name(), tenant_id, election_event_id)
        .await?;
    contract
        .build_reconciliation(tenant_id, election_event_id, &records, &keys)
        .await
}
