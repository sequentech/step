// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

//! Passwords a Celery task needs, such as the trustee export and the
//! election-event import passwords. Harvest stores the password in the vault
//! and sends only the secret id in the task message, so neither RabbitMQ nor
//! the Celery worker's DEBUG log of each message holds the password.
use crate::services::database::get_hasura_pool;
use crate::services::vault;
use anyhow::{anyhow, Context, Result};
use deadpool_postgres::{Client as DbClient, Transaction};
use sequent_core::types::secret::SecretString;
use tracing::instrument;

const SECRET_KEY_PREFIX: &str = "task-password";

/// Vault key of the password of one task execution: each run has its own
/// secret, so a retried import of the same document doesn't collide.
fn secret_key(task_execution_id: &str) -> String {
    format!("{SECRET_KEY_PREFIX}-{task_execution_id}")
}

/// Returns the stored password if the secret belongs to this task execution.
fn password_for_task(
    stored_key: &str,
    value: String,
    task_execution_id: &str,
) -> Result<SecretString> {
    if stored_key != secret_key(task_execution_id) {
        return Err(anyhow!(
            "The password secret does not belong to task execution {task_execution_id}"
        ));
    }
    Ok(SecretString::new(value))
}

/// Stores the password of a task execution in the vault and returns the
/// secret id to send in the task message instead of the password.
#[instrument(skip_all, err)]
pub async fn save_task_password(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    task_execution_id: &str,
    password: &SecretString,
) -> Result<String> {
    let secret = vault::save_secret_and_return(
        transaction,
        tenant_id,
        None,
        &secret_key(task_execution_id),
        password.expose_secret(),
    )
    .await
    .context("Failed to store the task password")?;
    Ok(secret.id)
}

/// [`save_task_password`] in its own committed transaction, for harvest
/// routes that send the task right after.
#[instrument(skip_all, err)]
pub async fn store_task_password(
    tenant_id: &str,
    task_execution_id: &str,
    password: &SecretString,
) -> Result<String> {
    let mut client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get database client")?;
    let transaction = client
        .transaction()
        .await
        .context("Failed to start the task password transaction")?;
    let secret_id =
        save_task_password(&transaction, tenant_id, task_execution_id, password).await?;
    transaction
        .commit()
        .await
        .context("Failed to commit the task password")?;
    Ok(secret_id)
}

/// Reads the password that harvest stored for this task execution. Fails if
/// the secret is missing, is another tenant's, or belongs to another task
/// execution.
#[instrument(skip_all, err)]
pub async fn read_task_password(
    transaction: &Transaction<'_>,
    tenant_id: &str,
    task_execution_id: &str,
    secret_id: &str,
) -> Result<SecretString> {
    let (secret, value) = vault::read_secret_by_id(transaction, tenant_id, None, secret_id)
        .await
        .context("Failed to read the task password")?
        .ok_or_else(|| anyhow!("The task password secret was not found"))?;
    password_for_task(&secret.key, value, task_execution_id)
}

/// [`read_task_password`] in its own transaction, for a task that reads the
/// password before the transaction that does its work.
#[instrument(skip_all, err)]
pub async fn load_task_password(
    tenant_id: &str,
    task_execution_id: &str,
    secret_id: &str,
) -> Result<SecretString> {
    let mut client: DbClient = get_hasura_pool()
        .await
        .get()
        .await
        .context("Failed to get database client")?;
    let transaction = client
        .transaction()
        .await
        .context("Failed to start the task password transaction")?;
    read_task_password(&transaction, tenant_id, task_execution_id, secret_id).await
}

#[cfg(test)]
mod tests {
    use super::{password_for_task, secret_key};

    #[test]
    fn scopes_the_secret_key_to_the_task_execution() {
        assert_eq!("task-password-execution-id", secret_key("execution-id"));
    }

    #[test]
    fn returns_the_password_of_its_own_task_execution() {
        let password = password_for_task(
            &secret_key("execution-id"),
            "the-password".to_string(),
            "execution-id",
        )
        .expect("the secret belongs to the task execution");
        assert_eq!("the-password", password.expose_secret());
    }

    #[test]
    fn rejects_the_secret_of_another_task_execution() {
        let error = password_for_task(
            &secret_key("other-execution-id"),
            "the-password".to_string(),
            "execution-id",
        )
        .expect_err("the secret belongs to another task execution");
        assert!(!format!("{error:#}").contains("the-password"), "{error:#}");
    }

    #[test]
    fn rejects_a_secret_stored_under_another_key() {
        assert!(password_for_task(
            "document-password-execution-id",
            "the-password".to_string(),
            "execution-id",
        )
        .is_err());
    }
}
