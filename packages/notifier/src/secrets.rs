// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Signing keys kept in the platform's secrets: rows of
//! `sequent_backend.secret`, encrypted with the master secret that the
//! configured secrets backend (`SECRETS_BACKEND`) holds. The notifier needs
//! the same backend settings as the other services to read them.

use crate::keys::SecretRef;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::Pool;
use windmill::services::vault;

/// Access to the platform's secrets, when the command has a database.
#[derive(Clone)]
pub struct SecretStore {
    pool: Option<Pool>,
}

impl SecretStore {
    pub fn new(pool: Pool) -> Self {
        Self { pool: Some(pool) }
    }

    /// For commands run without a database: keys in files still load.
    pub fn unavailable() -> Self {
        Self { pool: None }
    }

    fn pool(&self) -> Result<&Pool> {
        self.pool
            .as_ref()
            .ok_or_else(|| anyhow!("Reading a key from the secrets needs the database URL"))
    }

    pub async fn read(&self, secret: &SecretRef) -> Result<String> {
        let mut client = self.pool()?.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let event = secret.election_event_id.map(|id| id.to_string());
        vault::read_secret(
            &transaction,
            &secret.tenant_id.to_string(),
            event.as_deref(),
            &secret.key,
        )
        .await?
        .ok_or_else(|| anyhow!("Secret {} does not exist", secret.key))
    }

    /// Stores a new secret. A key that already exists is an error, so a
    /// signing key is never replaced under the same name.
    pub async fn save(&self, secret: &SecretRef, value: &str) -> Result<()> {
        let mut client = self.pool()?.get().await.context("Error getting DB pool")?;
        let transaction = client.transaction().await?;
        let event = secret.election_event_id.map(|id| id.to_string());
        vault::save_secret(
            &transaction,
            &secret.tenant_id.to_string(),
            event.as_deref(),
            &secret.key,
            value,
        )
        .await?;
        transaction
            .commit()
            .await
            .context("Error storing the secret")
    }
}
